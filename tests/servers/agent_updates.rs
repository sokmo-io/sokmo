use crate::support;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use app::actions::agent_updates::keep_current;
use app::models::{Server, Site};
use app::services::remote::Remote;
use app::services::ssh_keys;
use laravel::model::update;
use laravel::testing::prelude::*;
use sokmo_engine::{FakeResponse, FakeRunner};

async fn agent_server() -> laravel::Result<Server> {
    let site = Site::factory().create().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    let keys = ssh_keys::generate("sokmo@test")?;
    update!(server {
        ssh_user: "sokmo",
        ssh_private_key: None::<String>,
        ssh_public_key: None::<String>,
        agent_private_key: &keys.private_key,
    })
    .await?;
    Ok(server)
}

/// The server reports `before` until `sokmo-agent update` runs, then `after` (or `before` again
/// when the update fails).
fn helper(runner: &FakeRunner, before: &str, after: &str, update_works: bool) {
    let updated = Arc::new(AtomicBool::new(false));
    let seen = updated.clone();
    runner.on(
        move |command| {
            let update = command.key == "agent.update";
            if update && update_works {
                seen.store(true, Ordering::SeqCst);
            }
            update
        },
        if update_works {
            FakeResponse::ok().stdout(format!("sokmo-agent {after}"))
        } else {
            FakeResponse::exit(100).stderr("E: Unable to locate package sokmo-agent")
        },
    );
    let old = updated.clone();
    runner.on(
        move |command| command.key == "agent.version" && !old.load(Ordering::SeqCst),
        FakeResponse::ok().stdout(format!("sokmo-agent {before} protocol 1 configured")),
    );
    runner.on(
        |command| command.key == "agent.version",
        FakeResponse::ok().stdout(format!("sokmo-agent {after} protocol 1 configured")),
    );
}

#[laravel::test]
async fn an_old_helper_is_updated_and_the_diary_says_so(app: Application) -> laravel::Result<()> {
    let remote = support::FakeRemote::new();
    let runner = remote.runner();
    helper(&runner, "0.7.0", "0.7.1", true);
    let mut server = agent_server().await?;
    let connection = remote.connect(&server).await?;

    assert_eq!(keep_current(&connection, &mut server).await?, Some((0, 7, 1)));
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.agent_version.as_deref(), Some("0.7.1"));
    assert_eq!(saved.agent_update_error, None);
    assert_eq!(runner.keys(), ["agent.version", "agent.update", "agent.version"]);
    app.assert_database_has(
        "audit_logs",
        serde_json::json!({ "action": "agent.update", "result": "succeeded" }),
    )
    .await;

    Ok(())
}

#[laravel::test]
async fn a_current_helper_is_left_alone(_app: Application) -> laravel::Result<()> {
    let remote = support::FakeRemote::new();
    let runner = remote.runner();
    helper(&runner, "0.7.1", "0.7.1", true);
    let mut server = agent_server().await?;
    let connection = remote.connect(&server).await?;

    assert_eq!(keep_current(&connection, &mut server).await?, Some((0, 7, 1)));
    assert_eq!(runner.keys(), ["agent.version"]);

    Ok(())
}

#[laravel::test]
async fn a_failed_update_is_reported_and_retried_hourly(app: Application) -> laravel::Result<()> {
    let remote = support::FakeRemote::new();
    let runner = remote.runner();
    helper(&runner, "0.2.0", "0.2.0", false);
    let mut server = agent_server().await?;
    let connection = remote.connect(&server).await?;

    assert_eq!(keep_current(&connection, &mut server).await?, Some((0, 2, 0)));
    let saved = Server::find_or_fail(server.id).await?;
    let error = saved.agent_update_error.clone().unwrap_or_default();
    assert!(error.contains("older than the 0.7.1"), "{error}");
    assert!(error.contains("Unable to locate package"), "{error}");
    app.assert_database_has(
        "audit_logs",
        serde_json::json!({ "action": "agent.update", "result": "failed" }),
    )
    .await;

    // Five minutes later: no second attempt yet.
    let mut server = saved;
    app.travel_to(laravel::now().plus(5.minutes()));
    keep_current(&connection, &mut server).await?;
    assert_eq!(runner.keys().iter().filter(|key| *key == "agent.update").count(), 1);

    // After an hour it tries again.
    app.travel_to(laravel::now().plus(61.minutes()));
    let mut server = Server::find_or_fail(server.id).await?;
    keep_current(&connection, &mut server).await?;
    assert_eq!(runner.keys().iter().filter(|key| *key == "agent.update").count(), 2);

    Ok(())
}

#[laravel::test]
async fn servers_on_root_are_not_touched(_app: Application) -> laravel::Result<()> {
    let remote = support::FakeRemote::new();
    let runner = remote.runner();
    let site = Site::factory().create().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    let connection = remote.connect(&server).await?;

    assert_eq!(keep_current(&connection, &mut server).await?, None);
    assert!(runner.keys().is_empty());

    Ok(())
}

#[laravel::test]
async fn settings_a_failed_postinst_left_out_are_applied_again(app: Application) -> laravel::Result<()> {
    let remote = support::FakeRemote::new();
    let runner = remote.runner();
    let configured = Arc::new(AtomicBool::new(false));
    let done = configured.clone();
    runner.on(
        move |command| {
            let configure = command.key == "agent.configure";
            if configure {
                done.store(true, Ordering::SeqCst);
            }
            configure
        },
        FakeResponse::ok().stdout("sokmo-agent 0.7.1 is configured"),
    );
    let state = configured.clone();
    runner.on(
        move |command| command.key == "agent.version" && !state.load(Ordering::SeqCst),
        FakeResponse::ok().stdout("sokmo-agent 0.7.1 protocol 1 unconfigured"),
    );
    runner.on(
        |command| command.key == "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.7.1 protocol 1 configured"),
    );
    let mut server = agent_server().await?;
    let connection = remote.connect(&server).await?;

    keep_current(&connection, &mut server).await?;
    assert_eq!(runner.keys(), ["agent.version", "agent.configure", "agent.version"]);
    assert_eq!(Server::find_or_fail(server.id).await?.agent_update_error, None);
    app.assert_database_has(
        "audit_logs",
        serde_json::json!({ "action": "agent.configure", "result": "succeeded" }),
    )
    .await;

    Ok(())
}

#[laravel::test]
async fn metrics_report_maintenance_without_restarting_postgres(_app: Application) -> laravel::Result<()> {
    let remote = support::FakeRemote::new();
    let runner = remote.runner();
    runner.on_key(
        "agent.version",
        FakeResponse::ok()
            .stdout("postgres_restart_pending=true\nreboot_window=true\nsokmo-agent 0.7.1 protocol 1 configured"),
    );
    let mut server = agent_server().await?;
    let connection = remote.connect(&server).await?;
    keep_current(&connection, &mut server).await?;
    let saved = Server::find_or_fail(server.id).await?;
    assert!(saved.reboot_window && saved.postgres_restart_pending);
    assert_eq!(runner.keys(), ["agent.version"]);
    Ok(())
}

#[laravel::test]
async fn tuning_warnings_are_retried_hourly_and_cleared_on_success(app: Application) -> laravel::Result<()> {
    let remote = support::FakeRemote::new();
    let runner = remote.runner();
    let repaired = Arc::new(AtomicBool::new(false));
    let done = repaired.clone();
    runner.on(
        move |command| command.key == "agent.version" && done.load(Ordering::SeqCst),
        FakeResponse::ok().stdout("tuning_errors=0\nsokmo-agent 0.7.1 protocol 1 configured"),
    );
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("tuning_errors=2\nsokmo-agent 0.7.1 protocol 1 configured"),
    );
    let warnings = "site 2: edited unit\nswap: insufficient space";
    runner.on_key("agent.tuning_status", FakeResponse::ok().stdout(warnings));
    let mut server = agent_server().await?;
    let connection = remote.connect(&server).await?;
    keep_current(&connection, &mut server).await?;
    let mut server = Server::find_or_fail(server.id).await?;
    assert_eq!(server.tuning_error.as_deref(), Some(warnings));
    assert!(server.agent_update_error.is_none());
    assert_eq!(
        runner.keys(),
        [
            "agent.version",
            "agent.configure",
            "agent.version",
            "agent.tuning_status"
        ]
    );

    app.travel_to(laravel::now().plus(5.minutes()));
    keep_current(&connection, &mut server).await?;
    assert_eq!(runner.keys().iter().filter(|key| *key == "agent.configure").count(), 1);
    app.travel_to(laravel::now().plus(61.minutes()));
    keep_current(&connection, &mut server).await?;
    assert_eq!(runner.keys().iter().filter(|key| *key == "agent.configure").count(), 2);
    repaired.store(true, Ordering::SeqCst);
    keep_current(&connection, &mut server).await?;
    assert!(Server::find_or_fail(server.id).await?.tuning_error.is_none());
    Ok(())
}
