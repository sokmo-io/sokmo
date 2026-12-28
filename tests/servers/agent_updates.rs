use crate::support;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use app::actions::agent_updates::keep_current;
use app::jobs::{ServerUpkeep, SyncSiteKeys};
use app::models::{AuditLog, Server, Site};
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
    let entry = AuditLog::first_where(AuditLog::action.eq("agent.update"))
        .await?
        .or_abort(404)?;
    assert_eq!(entry.meta.unwrap()["server_id"], server.id);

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

/// Its number changes when an answer means something else than before, so nothing it says can be trusted.
#[laravel::test]
async fn an_agent_with_a_newer_protocol_waits_for_an_update_of_the_panel(_app: Application) -> laravel::Result<()> {
    let remote = support::FakeRemote::new();
    let runner = remote.runner();
    let says = |protocol: u32| FakeResponse::ok().stdout(format!("sokmo-agent 2.0.0 protocol {protocol} configured"));
    runner.on(|command| command.key == "agent.version", says(2));
    let mut server = agent_server().await?;
    let connection = remote.connect(&server).await?;

    assert_eq!(keep_current(&connection, &mut server).await?, None);
    let error = Server::find_or_fail(server.id)
        .await?
        .agent_update_error
        .unwrap_or_default();
    assert!(error.contains("is newer than this Sokmo"), "{error}");
    assert!(error.contains("Update Sokmo"), "{error}");
    // An update of the agent would not help.
    assert_eq!(runner.keys(), ["agent.version"]);

    let remote = support::FakeRemote::new();
    remote.runner().on(|command| command.key == "agent.version", says(1));
    let connection = remote.connect(&server).await?;
    assert_eq!(keep_current(&connection, &mut server).await?, Some((2, 0, 0)));
    assert_eq!(Server::find_or_fail(server.id).await?.agent_update_error, None);

    Ok(())
}

#[laravel::test]
async fn upkeep_only_asks_an_agent_with_a_newer_protocol_for_its_version(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    support::speaks(&runner, 2);
    let server = agent_server().await?;
    let upkeep = || ServerUpkeep { server_id: server.id };

    app.job(upkeep()).await.assert_succeeded();
    assert_eq!(runner.keys(), ["agent.version"]);
    app.job(upkeep()).await.assert_succeeded();
    assert_eq!(runner.keys(), ["agent.version"; 2]);

    // It ends with the version check, and in the same run.
    support::speaks(&runner, 1);
    app.job(upkeep()).await.assert_succeeded();
    assert!(
        runner.keys().contains(&"updates.status".to_owned()),
        "{:?}",
        runner.keys()
    );
    assert_eq!(Server::find_or_fail(server.id).await?.agent_update_error, None);
    Ok(())
}

/// The update brings an agent that this panel does not understand, and its settings are not applied yet.
#[laravel::test]
async fn an_update_to_a_newer_protocol_is_not_configured(_app: Application) -> laravel::Result<()> {
    let remote = support::FakeRemote::new();
    let runner = remote.runner();
    let updated = Arc::new(AtomicBool::new(false));
    let (seen, old) = (updated.clone(), updated.clone());
    runner.on(
        move |command| {
            let update = command.key == "agent.update";
            seen.fetch_or(update, Ordering::SeqCst);
            update
        },
        FakeResponse::ok(),
    );
    runner.on(
        move |command| command.key == "agent.version" && !old.load(Ordering::SeqCst),
        FakeResponse::ok().stdout("sokmo-agent 0.2.0 protocol 1 configured"),
    );
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("tuning_errors=2\nsokmo-agent 2.0.0 protocol 2 unconfigured"),
    );
    let mut server = agent_server().await?;
    let connection = remote.connect(&server).await?;

    assert_eq!(keep_current(&connection, &mut server).await?, None);
    assert_eq!(runner.keys(), ["agent.version", "agent.update", "agent.version"]);
    let error = Server::find_or_fail(server.id).await?.agent_update_error;
    assert!(error.is_some_and(|error| error.contains("Update Sokmo")));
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

/// A change of SSH keys that waits does not take the pause away.
#[laravel::test]
async fn keys_that_wait_start_no_second_update(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    helper(&runner, "0.2.0", "0.2.0", false);
    let server = agent_server().await?;
    let mut site = Site::first_where(Site::server_id.eq(server.id)).await?.unwrap();
    update!(site { ssh_keys_version: 2 }).await?;
    let updates = || runner.keys().iter().filter(|key| *key == "agent.update").count();

    for (minutes, tried) in [(0, 1), (5, 1), (61, 2)] {
        app.travel(minutes.minutes());
        app.job(ServerUpkeep { server_id: server.id }).await.assert_succeeded();
        assert_eq!(updates(), tried, "after {minutes} more minutes");
        let site = Site::find_or_fail(site.id).await?;
        assert!(site.ssh_keys_synced_version < site.ssh_keys_version);
        assert!(site.ssh_keys_error.unwrap_or_default().contains("older than the 0.7.1"));
    }
    assert!(!runner.keys().contains(&"site.keys".to_owned()));

    // The agent is new now, and the first upkeep after it brings the keys.
    let runner = support::FakeRemote::new().install(&app);
    helper(&runner, "0.7.1", "0.7.1", true);
    app.travel(5.minutes());
    app.job(ServerUpkeep { server_id: server.id }).await.assert_succeeded();
    assert_eq!(runner.keys().iter().filter(|key| *key == "site.keys").count(), 1);
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.ssh_keys_synced_version, site.ssh_keys_version);
    assert_eq!(site.ssh_keys_error, None);
    Ok(())
}

/// Taking off one key can start this job for many sites of a server, and each has three tries.
#[laravel::test]
async fn the_jobs_of_a_change_of_keys_start_one_update_in_two_minutes(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    helper(&runner, "0.2.0", "0.2.0", false);
    let server = agent_server().await?;
    let mut site = Site::first_where(Site::server_id.eq(server.id)).await?.unwrap();
    update!(site { ssh_keys_version: 2 }).await?;
    let mut other = Site::factory().create().server_id(server.id).port(9100).await?;
    update!(other { ssh_keys_version: 2 }).await?;
    // The upkeep tried just before.
    app.job(ServerUpkeep { server_id: server.id }).await.assert_succeeded();
    for (minutes, updates) in [(0, 1), (3, 2), (1, 2), (2, 3)] {
        app.travel(minutes.minutes());
        for site_id in [site.id, other.id] {
            app.job(SyncSiteKeys { site_id }).await.assert_failed();
        }
        let ran = runner.keys().iter().filter(|key| *key == "agent.update").count();
        assert_eq!(ran, updates, "after {minutes} more minutes");
    }
    let site = Site::find_or_fail(site.id).await?;
    assert!(site.ssh_keys_error.unwrap_or_default().contains("older than the 0.7.1"));
    Ok(())
}

/// The update is as slow as the server.
#[laravel::test]
async fn a_change_of_keys_beside_an_update_waits_for_it(app: Application) -> laravel::Result<()> {
    let mut remote = support::FakeRemote::new();
    let paused = remote.pause("agent.update");
    let runner = remote.install(&app);
    helper(&runner, "0.2.0", "0.7.1", true);
    let server = agent_server().await?;
    let mut site = Site::first_where(Site::server_id.eq(server.id)).await?.unwrap();
    update!(site { ssh_keys_version: 2 }).await?;
    let sent = || runner.keys().iter().filter(|key| *key == "site.keys").count();
    let other = async {
        paused.started.notified().await;
        // The first try began long ago, and still runs.
        Server::query()
            .filter(Server::id.eq(server.id))
            .update()
            .agent_update_tried_at(Some(laravel::now().minus(5.minutes())))
            .await?;
        app.job(SyncSiteKeys { site_id: site.id }).await.assert_failed();
        assert_eq!(sent(), 0);
        let site = Site::find_or_fail(site.id).await?;
        assert!(site.ssh_keys_error.unwrap_or_default().contains("right now"));
        assert_eq!(Server::find_or_fail(server.id).await?.agent_update_error, None);
        paused.resume.notify_one();
        Ok::<_, laravel::Error>(())
    };
    let both = async { tokio::join!(app.job(ServerUpkeep { server_id: server.id }), other) };
    let both = tokio::time::timeout(std::time::Duration::from_secs(60), both);
    let (upkeep, other) = both.await.expect("a second update started");
    upkeep.assert_succeeded();
    other?;
    assert_eq!(runner.keys().iter().filter(|key| *key == "agent.update").count(), 1);
    // The upkeep brings the keys itself once the agent is new.
    assert_eq!(sent(), 1);
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(
        (saved.agent_version.as_deref(), saved.agent_update_error),
        (Some("0.7.1"), None)
    );
    Ok(())
}

/// The answer of the server can be older than what another job saved.
#[laravel::test]
async fn an_update_that_just_ended_is_not_done_again(app: Application) -> laravel::Result<()> {
    let mut remote = support::FakeRemote::new();
    let paused = remote.pause("site.keys");
    let runner = remote.install(&app);
    let looks = std::sync::atomic::AtomicUsize::new(0);
    let asked = Arc::new(looks);
    let count = asked.clone();
    let old = move |command: &sokmo_engine::RemoteCommand| {
        command.key == "agent.version" && count.fetch_add(1, Ordering::SeqCst) == 0
    };
    runner.on(
        old,
        FakeResponse::ok().stdout("sokmo-agent 0.2.0 protocol 1 configured"),
    );
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.7.1 protocol 1 configured"),
    );
    let mut server = agent_server().await?;
    let mut site = Site::first_where(Site::server_id.eq(server.id)).await?.unwrap();
    update!(site { ssh_keys_version: 2 }).await?;
    // Another job has the lock when the server answers, and gives it back a moment later.
    let lock = laravel::cache::lock(&format!("server:{}:agent-update", server.id), 15.minutes())?;
    assert!(lock.acquire().await?);
    let other = async {
        while asked.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        update!(server {
            agent_version: Some("0.7.1")
        })
        .await?;
        lock.release().await?;
        paused.resume.notify_one();
        Ok::<_, laravel::Error>(())
    };
    let (run, other) = tokio::join!(app.job(SyncSiteKeys { site_id: site.id }), other);
    run.assert_succeeded();
    other?;
    assert!(!runner.keys().iter().any(|key| key == "agent.update"));
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(
        (saved.agent_version.as_deref(), saved.agent_update_error),
        (Some("0.7.1"), None)
    );
    Ok(())
}

/// A server that is only slower than it could be still hears at once who may no longer sign in.
#[laravel::test]
async fn keys_do_not_wait_for_the_tuning(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let slow = "tuning_errors=1\nsokmo-agent 0.7.1 protocol 1 configured";
    runner.on_key("agent.version", FakeResponse::ok().stdout(slow));
    let server = agent_server().await?;
    let mut site = Site::first_where(Site::server_id.eq(server.id)).await?.unwrap();
    update!(site { ssh_keys_version: 2 }).await?;
    let lock = laravel::cache::lock(&format!("server:{}:agent-update", server.id), 15.minutes())?;
    assert!(lock.acquire().await?);
    app.job(SyncSiteKeys { site_id: site.id }).await.assert_succeeded();
    assert!(runner.keys().contains(&"site.keys".to_owned()));
    assert!(!runner.keys().contains(&"agent.configure".to_owned()));
    Ok(())
}

/// The installation goes on when the connection breaks, also when what comes after it gets an answer.
#[laravel::test]
async fn an_update_without_an_answer_keeps_the_next_one_away(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("agent.update", FakeResponse::exit(255));
    let half = "package_unfinished=true\nsokmo-agent 0.7.1 protocol 1 unconfigured";
    runner.on_key("agent.version", FakeResponse::ok().stdout(half));
    let server = agent_server().await?;
    let mut site = Site::first_where(Site::server_id.eq(server.id)).await?.unwrap();
    update!(site { ssh_keys_version: 2 }).await?;
    app.job(ServerUpkeep { server_id: server.id }).await.assert_succeeded();
    for (minutes, updates) in [(5, 1), (11, 2)] {
        app.travel(minutes.minutes());
        app.job(SyncSiteKeys { site_id: site.id }).await.assert_failed();
        let ran = runner.keys().iter().filter(|key| *key == "agent.update").count();
        assert_eq!(ran, updates, "after {minutes} more minutes");
    }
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
