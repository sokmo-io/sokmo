//! The list of what a server installed, on its page and over MCP.

use crate::support;

use app::actions::{retention, server_changes};
use app::models::{AccessToken, Server, ServerChange, Site, TokenScope};
use laravel::db::Json;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::{Dates, Timestamp};
use serde_json::{Value, json};
use sokmo_engine::updates::changes::ProgramChange;

async fn note(server: &Server, record: u64, at: Timestamp, stopped: &[&Site]) -> laravel::Result<ServerChange> {
    create!(ServerChange {
        server_id: server.id,
        record,
        happened_at: at,
        checked_at: at,
        checked_by_server: 1u64,
        restarted: false,
        automatic: true,
        programs: Json(vec![ProgramChange {
            source: "php8.4".into(),
            from: "8.4.28-1+deb".into(),
            to: "8.4.29-1+deb".into(),
            packages: 14,
        }]),
        more_programs: 2,
        sites: 3,
        stopped: Json(
            stopped
                .iter()
                .map(|site| app::models::StoppedSite {
                    id: site.id,
                    name: site.name.clone(),
                })
                .collect()
        ),
        more_stopped: 0,
        services: Json(Vec::new()),
        told_services: Some(Json(Vec::new())),
        told_sites: Json(Vec::new()),
    })
    .await
}

#[laravel::test]
async fn the_page_lists_the_newest_and_counts_the_rest(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let (elsewhere, _) = support::site_with_releases(&team, 1).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        host_key: Some("ssh-ed25519 AAAA"),
        host_key_trusted_at: Some(laravel::now().timestamp()),
    })
    .await?;
    app.get(format!("/servers/{}/updates", server.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("installs", json!({"agent_needed": "0.15.0", "list": [], "more": 0}));

    let now = laravel::now().timestamp();
    for record in 0..32 {
        note(&server, record, now.minus((40 - record as i64).days()), &[]).await?;
    }
    // A site that is not on this server has no link, whatever the row says.
    note(&server, 99, now, &[&site, &elsewhere]).await?;
    update!(server {
        ssh_user: "sokmo",
        agent_version: Some("0.15.0"),
    })
    .await?;
    let page = app
        .get(format!("/servers/{}/updates", server.public_id))
        .acting_as(&owner)
        .await;
    page.assert_inertia()
        .missing("installs.agent_needed")
        .has_count("installs.list", 30)
        .equals("installs.more", 3)
        .equals("installs.list.0.at", now.to_string())
        .equals(
            "installs.list.0.programs",
            json!([{"name": "PHP 8.4", "from": "8.4.28", "to": "8.4.29", "packages": 14}]),
        )
        .equals("installs.list.0.more_programs", 2)
        .equals("installs.list.0.sites", 3);
    let stopped = page.assert_inertia().prop("installs.list.0.stopped").cloned().unwrap();
    let stopped = stopped.as_array().unwrap();
    assert_eq!(stopped.len(), 2);
    let find = |site: &Site| stopped.iter().find(|one| one["name"] == json!(site.name)).unwrap();
    assert_eq!(find(&site)["id"], json!(site.public_id));
    assert_eq!(find(&elsewhere).get("id"), None);

    // It stops counting, so a long history costs no more than a short one.
    for record in 100..220 {
        note(&server, record, now.minus((record as i64).days()), &[]).await?;
    }
    app.get(format!("/servers/{}/updates", server.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .has_count("installs.list", 30)
        .equals("installs.more", 101);

    // Other tabs do not ask for it.
    app.get(format!("/servers/{}/access", server.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .missing("installs");
    Ok(())
}

#[laravel::test]
async fn an_ai_client_reads_the_same_and_a_limited_one_only_its_sites(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let (mut hidden, _) = support::site_with_releases(&team, 1).await?;
    update!(hidden {
        server_id: site.server_id
    })
    .await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let now = laravel::now().timestamp();
    let mut change = note(&server, 1, now, &[&site, &hidden]).await?;
    update!(change { unchecked: 2 }).await?;
    let everything = AccessToken::issue(&owner, "all", TokenScope::Read).await?;
    let mut limited = AccessToken::issue(&owner, "one", TokenScope::Read).await?;
    limited.token.limit_to_sites(&[site.id]).await?;

    let ask = async |token: &str| -> Value {
        let body = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "server_metrics", "arguments": {"server_id": server.id}},
        });
        let answer = app
            .post("/mcp")
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", "2025-06-18")
            .token(token)
            .body(body.to_string())
            .await
            .json();
        answer["result"]["structuredContent"]["installed"][0].clone()
    };
    let all = ask(&everything.plain_text).await;
    assert_eq!(all["programs"][0]["name"], "PHP 8.4");
    assert_eq!(all["sites"], 3);
    assert_eq!(all["unchecked"], 2);
    assert_eq!(all["stopped_sites"].as_array().unwrap().len(), 2);
    let one = ask(&limited.plain_text).await;
    assert_eq!(one["sites"], Value::Null);
    assert_eq!(one["unchecked"], Value::Null);
    assert_eq!(one["stopped_sites"], json!([site.name]));
    assert!(!one.to_string().contains(&hidden.name));
    Ok(())
}

#[laravel::test]
async fn entries_are_kept_for_a_year(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (_, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let year_ago = laravel::now().minus(server_changes::KEPT_YEARS.years()).timestamp();
    note(&server, 1, year_ago.minus(1.second()), &[]).await?;
    note(&server, 2, year_ago, &[]).await?;
    for _ in 0..2 {
        retention::delete_old_history().await?;
        assert_eq!(ServerChange::query().pluck(ServerChange::record).await?, [2]);
    }
    Ok(())
}
