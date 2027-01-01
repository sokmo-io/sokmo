use app::actions::schedulers;
use app::models::{AccessToken, Daemon, DaemonKind, DaemonStatus, Server, Site, TokenScope};
use app::services::commands;
use app::services::remote::Remote;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::{db, queue};
use sokmo_engine::FakeResponse;
use sokmo_mcp::ToolName;

use crate::support;

#[test]
fn saved_kind() {
    let kind: DaemonKind = serde_json::from_value(json!("future")).unwrap();
    assert_eq!(json!(kind), "unknown");
    assert!(!DaemonKind::ALL.contains(&kind));
}

#[test]
fn saved_status() {
    let status: DaemonStatus = serde_json::from_value(json!("future")).unwrap();
    assert_eq!(json!(status), "unknown");
}

#[test]
fn mcp_only_lists_an_unknown_kind() {
    for tool in [ToolName::AppLog, ToolName::RestartDaemon] {
        let schema = tool.definition().input_schema;
        assert!(!schema["$defs"]["DaemonKind"].to_string().contains("\"unknown\""));
    }
    assert!(serde_json::from_value::<sokmo_mcp::DaemonKind>(json!("unknown")).is_err());
    let schema = ToolName::SiteStatus.definition().output_schema.unwrap();
    assert!(schema["$defs"]["DaemonKind"].to_string().contains("\"unknown\""));
}

async fn process(site: &Site, kind: DaemonKind) -> laravel::Result<Daemon> {
    create!(site.daemons() { kind, unit_name: kind.unit_name(&site.slug) }).await
}

#[laravel::test]
async fn the_page_and_mcp_list_both_rows_and_the_worker_can_restart(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let future = process(&site, DaemonKind::Web).await?;
    let worker = process(&site, DaemonKind::Worker).await?;
    let id = future.id.cast_signed();
    db::query!("UPDATE daemons SET kind = 'future' WHERE id = {id}")
        .update()
        .await?;
    let id = worker.id.cast_signed();
    db::query!("UPDATE daemons SET status = 'future' WHERE id = {id}")
        .update()
        .await?;

    let path = format!("/sites/{}", site.public_id);
    app.get(&path)
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("daemons.0.kind", "unknown")
        .equals("daemons.0.status", "inactive")
        .equals("daemons.1.kind", "worker")
        .equals("daemons.1.status", "unknown")
        .equals("site.to_look_at.worker", false);

    let token = AccessToken::issue(&owner, "status", TokenScope::Read).await?;
    let response = app
        .post("/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .token(&token.plain_text)
        .body(
            json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": "site_status", "arguments": { "site_id": site.id } },
            })
            .to_string(),
        )
        .await;
    response.assert_ok();
    let rows = &response.json()["result"]["structuredContent"]["daemons"];
    assert_eq!(rows[0]["kind"], "unknown");
    assert_eq!(rows[0]["status"], "inactive");
    assert_eq!(rows[1]["kind"], "worker");
    assert_eq!(rows[1]["status"], "unknown");

    let runner = support::FakeRemote::new().install(&app);
    let restart = async |kind: &str| {
        app.post(format!("{path}/restart"))
            .acting_as(&owner)
            .json(json!({ "daemon": kind }))
            .await
    };
    for kind in ["unknown", "future"] {
        restart(kind).await.assert_status(422);
    }
    assert!(runner.history().is_empty());
    let kind = Daemon::find_or_fail(future.id).await?.kind;
    for agent in [true, false] {
        assert!(commands::restart_unit(&site.target()?, kind, agent).is_err());
    }
    runner.on_key("site.restart", FakeResponse::ok().stdout("active"));
    restart("worker").await.assert_redirect();
    assert_eq!(Daemon::find_or_fail(worker.id).await?.status, DaemonStatus::Active);
    app.assert_database_has(
        "daemons",
        json!({"id": future.id, "kind": "future", "status": "inactive"}),
    )
    .await;
    Ok(())
}

#[laravel::test]
async fn a_new_timer_status_does_not_stop_either_heartbeat(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (first, _) = support::site_with_releases(&team, 1).await?;
    let (mut other, _) = support::site_with_releases(&team, 1).await?;
    update!(other {
        server_id: first.server_id
    })
    .await?;
    let timer = process(&first, DaemonKind::Scheduler).await?;
    let next = process(&other, DaemonKind::Scheduler).await?;
    let id = timer.id.cast_signed();
    db::query!("UPDATE daemons SET status = 'future' WHERE id = {id}")
        .update()
        .await?;

    let remote = support::FakeRemote::new();
    let connection = remote.connect(&Server::find_or_fail(first.server_id).await?).await?;
    let sites = [first, other];
    let reports = sites.each_ref().map(|site| {
        let slug = &site.slug;
        format!("Id={slug}-scheduler.service\nLoadState=not-found\n\nId={slug}-scheduler.timer\nLoadState=not-found")
    });
    remote.runner.on_key(
        "site.schedulers",
        FakeResponse::ok().stdout("10000").stdout(reports.join("\n\n")),
    );
    schedulers::check(&connection, &sites).await?;
    for row in [timer, next] {
        assert!(Daemon::find_or_fail(row.id).await?.checked_at.is_some());
    }
    app.assert_database_has("daemons", json!({"id": id, "status": "future"}))
        .await;
    Ok(())
}
