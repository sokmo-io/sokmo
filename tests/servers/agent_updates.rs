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

/// What the server says about its agent before and after the update.
fn turns(runner: &FakeRunner, update: FakeResponse, before: FakeResponse, after: FakeResponse) {
    let ran = Arc::new(AtomicBool::new(false));
    let runs = ran.clone();
    runner.on(
        move |command| {
            let update = command.key == "agent.update";
            runs.fetch_or(update, Ordering::SeqCst);
            update
        },
        update,
    );
    runner.on(
        move |command| command.key == "agent.version" && !ran.load(Ordering::SeqCst),
        before,
    );
    runner.on_key("agent.version", after);
}

/// The security settings do not wait an hour for Ubuntu.
#[laravel::test]
async fn an_unfinished_update_gets_its_settings_at_once(_app: Application) -> laravel::Result<()> {
    let mut server = agent_server().await?;
    let remote = support::FakeRemote::new();
    let runner = remote.runner();
    let connection = remote.connect(&server).await?;
    let after = "package_unfinished=true\nsokmo-agent 0.7.1 protocol 1 unconfigured";
    turns(
        &runner,
        FakeResponse::exit(100).stderr("E: Sub-process /usr/bin/dpkg returned an error code (1)"),
        FakeResponse::ok().stdout("sokmo-agent 0.7.0 protocol 1 configured"),
        FakeResponse::ok().stdout(after),
    );
    keep_current(&connection, &mut server).await?;
    assert_eq!(runner.keys().iter().filter(|key| *key == "agent.configure").count(), 1);
    Ok(())
}

/// The first problem was another one, so it says nothing about the package.
#[laravel::test]
async fn a_server_that_cannot_tell_about_the_package_is_not_called_unfinished(app: Application) -> laravel::Result<()> {
    let id = agent_server().await?.id;
    let silent = || FakeResponse::exit(255);
    let unknown =
        || FakeResponse::ok().stdout("package_unfinished=unknown\nsokmo-agent 0.7.1 protocol 1 configured".to_owned());
    for (answer, warned) in [
        (silent(), true),
        (unknown(), false),
        (silent(), true),
        (unknown(), false),
    ] {
        app.travel_to(laravel::now().plus(61.minutes()));
        let remote = support::FakeRemote::new();
        let runner = remote.runner();
        runner.on_key("agent.version", answer);
        let mut server = Server::find_or_fail(id).await?;
        let connection = remote.connect(&server).await?;
        keep_current(&connection, &mut server).await?;
        assert!(!runner.keys().iter().any(|key| key == "agent.update"));
        let error = Server::find_or_fail(id).await?.agent_update_error;
        assert_eq!(error.is_some(), warned, "{error:?}");
        assert!(!error.unwrap_or_default().contains("did not finish"));
    }
    Ok(())
}

#[laravel::test]
async fn a_server_that_was_silent_for_a_while_keeps_its_unfinished_package(app: Application) -> laravel::Result<()> {
    let id = agent_server().await?.id;
    let says = |is: &str| {
        FakeResponse::ok().stdout(format!(
            "package_unfinished={is}\nsokmo-agent 0.7.1 protocol 1 configured"
        ))
    };
    for (answer, tries, unfinished) in [
        (says("true"), 1, true),
        (FakeResponse::exit(255), 0, true),
        (says("unknown"), 1, true),
        (FakeResponse::exit(255), 0, true),
        (says("false"), 0, false),
    ] {
        app.travel_to(laravel::now().plus(61.minutes()));
        let remote = support::FakeRemote::new();
        let runner = remote.runner();
        runner.on_key("agent.version", answer);
        runner.on_key("agent.update", FakeResponse::exit(100).stderr("E: It failed"));
        let mut server = Server::find_or_fail(id).await?;
        let connection = remote.connect(&server).await?;
        keep_current(&connection, &mut server).await?;
        let keys = runner.keys();
        assert_eq!(keys.iter().filter(|key| *key == "agent.update").count(), tries);
        let error = Server::find_or_fail(id).await?.agent_update_error.unwrap_or_default();
        assert_eq!(error.contains("did not finish"), unfinished, "{error}");
    }
    Ok(())
}

#[laravel::test]
async fn an_update_that_ubuntu_did_not_finish_is_a_failure_until_it_is(app: Application) -> laravel::Result<()> {
    let says = |version: &str, unfinished: Option<&str>| {
        let line = unfinished
            .map(|is| format!("package_unfinished={is}\n"))
            .unwrap_or_default();
        FakeResponse::ok().stdout(format!("{line}sokmo-agent {version} protocol 1 configured"))
    };
    let mut server = agent_server().await?;
    let id = server.id;
    // The new agent is there, but its setup failed. PostgreSQL was just restarting.
    let remote = support::FakeRemote::new();
    let runner = remote.runner();
    let connection = remote.connect(&server).await?;
    let broken = FakeResponse::exit(100).stderr("E: Sub-process /usr/bin/dpkg returned an error code (1)");
    turns(&runner, broken, says("0.7.0", None), says("0.7.1", Some("true")));
    keep_current(&connection, &mut server).await?;
    let error = Server::find_or_fail(id).await?.agent_update_error.unwrap_or_default();
    assert!(
        error.contains("did not finish") && error.contains("returned an error code"),
        "{error}"
    );
    let failed = serde_json::json!({ "action": "agent.update", "result": "failed" });
    app.assert_database_has("audit_logs", failed).await;

    // `configure` alone would leave the note of Ubuntu, so the next try is an update again.
    // A server that cannot tell takes nothing back.
    for (minutes, now, tries) in [
        (5, "true", 0),
        (5, "unknown", 0),
        (61, "unknown", 1),
        (5, "true", 0),
        (61, "true", 1),
        (61, "unknown", 0),
    ] {
        app.travel_to(laravel::now().plus(minutes.minutes()));
        let remote = support::FakeRemote::new();
        let runner = remote.runner();
        let connection = remote.connect(&server).await?;
        // The first of the two tries fails again, and the server cannot tell after it either.
        let (update, after) = match now {
            "unknown" => (
                FakeResponse::exit(100).stderr("E: The package lists cannot be read"),
                "unknown",
            ),
            _ => (FakeResponse::ok().stdout("sokmo-agent 0.7.1"), "false"),
        };
        turns(&runner, update, says("0.7.1", Some(now)), says("0.7.1", Some(after)));
        let mut server = Server::find_or_fail(id).await?;
        let warned = server.agent_update_error.is_some();
        keep_current(&connection, &mut server).await?;
        let keys = runner.keys();
        assert_eq!(keys.iter().filter(|key| *key == "agent.update").count(), tries);
        assert!(!keys.iter().any(|key| key == "agent.configure"));
        let error = Server::find_or_fail(id).await?.agent_update_error;
        let finished = tries == 1 && after == "false";
        assert_eq!(error.is_some(), warned && !finished, "{now}: {error:?}");
    }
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
