//! What the server page and the lists say about updates, from the agent's answer.

use crate::support;

use app::jobs::ServerUpkeep;
use app::models::{ProgramState, Server, ServerDatabase, ServerUpdate, Site, Team, TeamRole, User};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use sokmo_engine::{FakeResponse, FakeRunner};

const HOUR: i64 = 3600;

/// The server was looked at an hour ago and has nothing waiting. Its clock is a year behind, which
/// must not matter.
fn fine() -> Value {
    let now = laravel::now().timestamp().as_second() - 365 * 24 * HOUR;
    json!({
        "now": now,
        "sources": [
            {"kind": "ubuntu", "name": "security.ubuntu.com", "read_at": now - HOUR, "problem": null},
            {"kind": "php", "name": "packages.sury.org", "read_at": now - 2 * HOUR, "problem": null},
        ],
        "waiting": [],
        "old_files": [],
    })
}

fn with(changes: Value) -> Value {
    let mut report = fine();
    for (key, value) in changes.as_object().unwrap() {
        report[key] = value.clone();
    }
    report
}

async fn server(team: &Team, version: Option<&str>) -> laravel::Result<Server> {
    let mut server = Server::factory().recycle(team).create().await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: "fake key",
        agent_version: version.map(String::from),
    })
    .await?;
    Ok(server)
}

async fn store(server: &Server, report: Value, hours_ago: i64) -> laravel::Result<()> {
    ServerUpdate::query()
        .filter(ServerUpdate::server_id.eq(server.id))
        .delete()
        .await?;
    create!(ServerUpdate {
        server_id: server.id,
        report: laravel::db::Json(report),
        answered_at: laravel::now().minus(hours_ago.hours()).timestamp(),
    })
    .await?;
    Ok(())
}

fn prop(response: &TestResponse, path: &str) -> Value {
    response.assert_inertia().prop(path).cloned().unwrap_or(Value::Null)
}

/// The page's state and reason, and the note in the list.
async fn says(app: &Application, user: &User, server: &Server) -> (Value, Value, Value) {
    let page = app.get(format!("/servers/{}", server.public_id)).acting_as(user).await;
    let list = app.get("/servers").acting_as(user).await;
    let note = prop(&list, "servers")
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["id"] == json!(server.public_id))
        .unwrap()["updates"]
        .clone();
    (prop(&page, "updates.state"), prop(&page, "updates.reason"), note)
}

fn agent(runner: &FakeRunner, version: &str) {
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout(format!("tuning_errors=0\nsokmo-agent {version} protocol 1 configured")),
    );
}

#[laravel::test]
async fn silence_and_old_looks_are_never_up_to_date(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let mut server = server(&team, Some("0.12.0")).await?;
    let unknown = |reason: &str| (json!("unknown"), json!(reason), json!("unknown"));

    // An old agent cannot say, whatever a newer one said before.
    store(&server, fine(), 0).await?;
    assert_eq!(says(&app, &owner, &server).await, unknown("agent"));

    update!(server {
        agent_version: Some("0.13.0")
    })
    .await?;
    ServerUpdate::query().delete().await?;
    // A new server is about to answer, so the list stays quiet.
    let new = (json!("unknown"), json!("no_answer"), Value::Null);
    assert_eq!(says(&app, &owner, &server).await, new);
    update!(server {
        created_at: laravel::now().minus(3.hours()).timestamp()
    })
    .await?;
    assert_eq!(says(&app, &owner, &server).await, unknown("no_answer"));

    store(&server, fine(), 0).await?;
    let up_to_date = (json!("up_to_date"), Value::Null, Value::Null);
    assert_eq!(says(&app, &owner, &server).await, up_to_date);
    store(&server, fine(), 45).await?;
    assert_eq!(says(&app, &owner, &server).await, up_to_date);
    // Its look at one source was 2 hours before the answer.
    store(&server, fine(), 47).await?;
    assert_eq!(says(&app, &owner, &server).await, unknown("source"));

    store(&server, with(json!({"waiting": null})), 0).await?;
    assert_eq!(says(&app, &owner, &server).await, unknown("plan"));
    // Right after setup the first look is still running, so apt was not asked yet.
    store(&server, with(json!({"waiting": null, "sources": []})), 0).await?;
    assert_eq!(says(&app, &owner, &server).await, unknown("no_answer"));
    // A source this panel cannot read is no empty answer, and an agent that never gets further has a fault.
    store(
        &server,
        with(json!({"waiting": null, "sources": [{"kind": "ubuntu"}]})),
        0,
    )
    .await?;
    assert_eq!(says(&app, &owner, &server).await, unknown("plan"));
    store(&server, with(json!({"waiting": null, "sources": []})), 0).await?;
    update!(ServerUpdate::query().filter(ServerUpdate::server_id.eq(server.id)) {
        created_at: laravel::now().minus(2.hours()).timestamp(),
    })
    .await?;
    assert_eq!(says(&app, &owner, &server).await, unknown("plan"));

    store(&server, fine(), 0).await?;
    update!(server {
        metrics_failures: 2,
        metrics_failed_at: Some(laravel::now().timestamp()),
    })
    .await?;
    // The card already says that the server does not answer.
    assert_eq!(
        says(&app, &owner, &server).await,
        (json!("unknown"), json!("silent"), Value::Null)
    );
    Ok(())
}

#[laravel::test]
async fn a_dead_source_has_a_name_a_time_and_a_reason(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = server(&team, Some("0.13.0")).await?;
    let mut report = fine();
    let now = report["now"].as_i64().unwrap();
    report["sources"][1] =
        json!({"kind": "php", "name": "packages.sury.org", "read_at": now - 72 * HOUR, "problem": "signature"});
    store(&server, report, 0).await?;
    let page = app
        .get(format!("/servers/{}", server.public_id))
        .acting_as(&owner)
        .await;
    assert_eq!(prop(&page, "updates.reason"), "source");
    let sources = prop(&page, "updates.sources");
    assert_eq!(sources.as_array().unwrap().len(), 1, "a good source is not listed");
    assert_eq!(sources[0]["name"], "packages.sury.org");
    assert_eq!(sources[0]["problem"], "signature");
    // By the panel's clock, although the server's is a year behind.
    let read_at: laravel::time::Timestamp = serde_json::from_value(sources[0]["read_at"].clone())?;
    let age = read_at.diff_in_seconds(&laravel::now().timestamp());
    assert!((72 * HOUR..72 * HOUR + 60).contains(&age), "{age}");
    Ok(())
}

#[laravel::test]
async fn what_waits_and_what_is_old_is_named(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: "fake key",
        agent_version: Some("0.13.0"),
    })
    .await?;
    let (_, other_team) = support::owner().await?;
    let (foreign, _) = support::site_with_releases(&other_team, 1).await?;

    let waiting = json!([
        {"kind": "php", "program": "8.4", "release": "8.4.29", "packages": 14},
        {"kind": "other", "packages": 3},
    ]);
    store(&server, with(json!({"waiting": waiting})), 0).await?;
    // An agent from before 0.17.0 does not say whether it installs by itself.
    assert_eq!(
        says(&app, &owner, &server).await,
        (json!("behind"), Value::Null, json!("waiting"))
    );
    let address = format!("/servers/{}", server.public_id);
    let installer = async || {
        let page = app.get(&address).acting_as(&owner).await;
        prop(&page, "updates.waiting.0.installer")
    };
    assert!(installer().await.is_null());
    update!(server {
        agent_version: Some("0.17.0")
    })
    .await?;
    store(&server, with(json!({"waiting": waiting})), 0).await?;
    assert_eq!(installer().await, "server");
    update!(server {
        agent_version: Some("0.13.0")
    })
    .await?;
    // The server leaves ordinary updates to a person, so they are named but are no alarm.
    store(&server, with(json!({"waiting": [waiting[1]]})), 0).await?;
    assert_eq!(says(&app, &owner, &server).await.0, "up_to_date");

    let old = json!([
        {"kind": "site", "site": site.id},
        {"kind": "site", "site": foreign.id},
        {"kind": "service", "unit": "caddy.service"},
    ]);
    store(&server, with(json!({"old_files": old})), 0).await?;
    assert_eq!(
        says(&app, &owner, &server).await,
        (json!("behind"), Value::Null, json!("old_files"))
    );
    let page = app
        .get(format!("/servers/{}", server.public_id))
        .acting_as(&owner)
        .await;
    let rows = prop(&page, "updates.old_files");
    assert_eq!(
        rows.as_array().unwrap().len(),
        2,
        "another team's site has no name here: {rows}"
    );
    assert_eq!(rows[0]["name"], json!(site.name));
    assert_eq!(rows[0]["site_id"], json!(site.public_id));
    assert_eq!(rows[1]["name"], "caddy.service");
    Ok(())
}

#[laravel::test]
async fn a_hold_names_the_package_on_the_page_and_marks_the_server_in_the_list(
    app: Application,
) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let automatic = json!({"kind":"nginx", "packages":1});
    let held = json!({"kind":"nginx", "packages":1, "held":"nginx", "by_hand":true});
    let older = server(&team, Some("0.19.0")).await?;
    store(&older, with(json!({"waiting":[automatic]})), 0).await?;
    assert!(says(&app, &owner, &older).await.2.is_null());
    app.get(format!("/servers/{}", older.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("updates.waiting.0.installer", "server")
        .missing("updates.waiting.0.held");

    let server = server(&team, Some("0.20.0")).await?;
    store(&server, with(json!({"waiting":[held, automatic]})), 0).await?;
    assert_eq!(says(&app, &owner, &server).await.2, "by_hand");
    let page = app
        .get(format!("/servers/{}", server.public_id))
        .acting_as(&owner)
        .await;
    page.assert_inertia()
        .equals("updates.waiting.0.installer", "person")
        .equals("updates.waiting.0.held", "nginx")
        .equals("updates.waiting.1.installer", "server")
        .missing("updates.waiting.1.held");
    Ok(())
}

#[laravel::test]
async fn an_unnamed_hold_and_an_agent_hold_reach_the_page_without_an_agent_update(
    app: Application,
) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = server(&team, Some("0.20.0")).await?;
    let mut report = fine();
    report["sources"][1]["key_ends"] = json!(report["now"].as_i64().unwrap() + 24 * HOUR);
    report["sources"][1]["agent_renews_key"] = json!(true);
    report["agent_held"] = json!(true);
    report["waiting"] = json!([{"kind":"ubuntu_security","packages":2,"by_hand":true,"blocked_by_hold":true}]);
    store(&server, report, 0).await?;
    app.get(format!("/servers/{}", server.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("updates.agent_held", true)
        .equals("updates.sources.0.agent_renews_key", true)
        .equals("updates.waiting.0.blocked_by_hold", true)
        .equals("updates.waiting.0.installer", "person")
        .missing("updates.waiting.0.held")
        .missing("updates.waiting.1");
    Ok(())
}

#[laravel::test]
async fn a_web_server_that_waits_for_a_person_is_named(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = server(&team, Some("0.17.0")).await?;
    let nginx = json!({"kind": "nginx", "release": "1.30.9", "packages": 2});
    let caddy = json!({"kind": "caddy", "release": "2.11.9", "packages": 1, "by_hand": true});
    let agent = json!({"kind": "sokmo", "packages": 1});
    // An older agent does not say whether a database is kept out.
    let unsaid = json!({"kind": "ubuntu_security", "packages": 1});
    for (waiting, state, note) in [
        (json!([agent]), "up_to_date", Value::Null),
        (json!([nginx, agent]), "behind", Value::Null),
        (json!([nginx, unsaid]), "behind", json!("waiting")),
        (json!([nginx, caddy]), "behind", json!("by_hand")),
    ] {
        store(&server, with(json!({"waiting": waiting})), 0).await?;
        assert_eq!(says(&app, &owner, &server).await, (json!(state), Value::Null, note));
    }
    // What installs by itself does not hide a program that needs a restart.
    let old = json!([{"kind": "service", "unit": "caddy.service"}]);
    store(&server, with(json!({"waiting": [nginx], "old_files": old})), 0).await?;
    assert_eq!(says(&app, &owner, &server).await.2, "old_files");
    // One of Ubuntu's own waits for the next restart of the server, and the page asks for nothing.
    let old = json!([{"kind": "server", "unit": "dbus.service"}]);
    store(&server, with(json!({"waiting": [nginx], "old_files": old})), 0).await?;
    assert!(says(&app, &owner, &server).await.2.is_null());
    // The pages do not decide it again.
    let other = json!({"kind": "other", "packages": 4});
    let later = json!({"kind": "from_a_newer_agent", "packages": 1});
    store(
        &server,
        with(json!({"waiting": [nginx, caddy, agent, other, later]})),
        0,
    )
    .await?;
    let page = app
        .get(format!("/servers/{}", server.public_id))
        .acting_as(&owner)
        .await;
    for (at, fix, installer) in [
        (0, true, json!("server")),
        (1, true, json!("person")),
        (2, false, json!("server")),
        (3, false, json!("person")),
        (4, true, Value::Null),
    ] {
        assert_eq!(prop(&page, &format!("updates.waiting.{at}.fix")), fix, "{at}");
        assert_eq!(
            prop(&page, &format!("updates.waiting.{at}.installer")),
            installer,
            "{at}"
        );
    }
    Ok(())
}

#[laravel::test]
async fn a_source_that_fails_now_or_loses_its_key_soon_is_shown(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = server(&team, Some("0.17.0")).await?;
    // It was read 2 hours before, so only the problem says that it cannot be read now.
    let mut report = fine();
    report["sources"][1]["problem"] = json!("unreachable");
    store(&server, report, 0).await?;
    assert_eq!(
        says(&app, &owner, &server).await,
        (json!("unknown"), json!("source"), json!("unknown"))
    );

    let ends = |days: i64| {
        let mut report = fine();
        report["sources"][1]["key_ends"] = json!(report["now"].as_i64().unwrap() + days * 24 * HOUR);
        report["sources"][1]["agent_renews_key"] = json!(true);
        report
    };
    for (days, shown) in [(70, 0), (40, 1)] {
        store(&server, ends(days), 0).await?;
        assert_eq!(says(&app, &owner, &server).await.0, "up_to_date", "{days}");
        let page = app
            .get(format!("/servers/{}", server.public_id))
            .acting_as(&owner)
            .await;
        let sources = prop(&page, "updates.sources");
        assert_eq!(sources.as_array().unwrap().len(), shown, "{sources}");
        if shown == 1 {
            assert_eq!(sources[0]["name"], "packages.sury.org");
            assert!(sources[0]["key_ends_at"].is_string(), "{sources}");
            assert_eq!(sources[0]["agent_renews_key"], true);
        }
    }
    Ok(())
}

#[laravel::test]
async fn an_answer_from_the_future_is_kept_and_counted(app: Application) -> laravel::Result<()> {
    let remote = support::FakeRemote::new();
    let runner = remote.runner();
    agent(&runner, "0.14.0");
    let report = with(json!({
        "waiting": [
            {"kind": "php", "program": "8.7", "release": "8.7.1", "packages": 12},
            {"kind": "firmware", "packages": 1},
            {"kind": "php", "packages": "twelve"},
        ],
        "old_files": [{"kind": "container", "unit": "shop"}],
        "forecast": "sunny",
    }));
    runner.on_key("updates.status", FakeResponse::ok().stdout(report.to_string()));
    remote.install(&app);
    let (owner, team) = support::owner().await?;
    let server = server(&team, None).await?;
    app.job(ServerUpkeep { server_id: server.id }).await.assert_succeeded();

    assert_eq!(
        says(&app, &owner, &server).await,
        (json!("unknown"), json!("newer"), json!("unknown"))
    );
    let page = app
        .get(format!("/servers/{}", server.public_id))
        .acting_as(&owner)
        .await;
    assert_eq!(prop(&page, "updates.skipped"), 1);
    assert_eq!(prop(&page, "updates.waiting.0.release"), "8.7.1");
    assert_eq!(prop(&page, "updates.waiting.1.kind"), "unknown");
    // A newer panel will understand the parts that this one skips.
    let row = ServerUpdate::query().first().await?.unwrap();
    assert_eq!(row.report.0["forecast"], "sunny");
    assert_eq!(row.report.0["waiting"][2]["packages"], "twelve");
    Ok(())
}

#[laravel::test]
async fn upkeep_asks_only_an_agent_that_can_answer(app: Application) -> laravel::Result<()> {
    for (version, asked) in [("0.12.0", false), ("0.13.0", true)] {
        let remote = support::FakeRemote::new();
        let runner = remote.runner();
        agent(&runner, version);
        runner.on_key("updates.status", FakeResponse::ok().stdout(fine().to_string()));
        remote.install(&app);
        let (_, team) = support::owner().await?;
        let server = server(&team, None).await?;
        // Twice: the second answer replaces the first.
        app.job(ServerUpkeep { server_id: server.id }).await.assert_succeeded();
        app.job(ServerUpkeep { server_id: server.id }).await.assert_succeeded();
        assert_eq!(
            runner.keys().iter().any(|key| key == "updates.status"),
            asked,
            "{version}"
        );
        let rows = ServerUpdate::query()
            .filter(ServerUpdate::server_id.eq(server.id))
            .get()
            .await?;
        assert_eq!(rows.len(), usize::from(asked), "{version}");
    }
    Ok(())
}

#[laravel::test]
async fn a_failed_or_unreadable_answer_keeps_the_last_good_one(app: Application) -> laravel::Result<()> {
    for bad in [
        FakeResponse::exit(1).stderr("Error: no"),
        FakeResponse::ok().stdout("not json"),
        FakeResponse::ok().stdout("{}"),
    ] {
        let remote = support::FakeRemote::new();
        let runner = remote.runner();
        agent(&runner, "0.13.0");
        runner.on_key("updates.status", bad);
        remote.install(&app);
        let (_, team) = support::owner().await?;
        let server = server(&team, None).await?;
        store(&server, fine(), 5).await?;
        app.job(ServerUpkeep { server_id: server.id }).await.assert_succeeded();
        let row = ServerUpdate::query()
            .filter(ServerUpdate::server_id.eq(server.id))
            .first()
            .await?
            .unwrap();
        assert!(row.answered_at < laravel::now().minus(4.hours()).timestamp());
    }
    Ok(())
}

#[laravel::test]
async fn a_mariadb_that_sokmo_does_not_manage_is_no_reason_to_restart_mysql(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let server = server(&team, Some("0.15.0")).await?;
    create!(ServerDatabase {
        server_id: server.id,
        kind: "mysql",
        version: "9.7",
        state: ProgramState::Ready,
        actor: "Alex",
    })
    .await?;
    for (unit, restarts) in [("mariadb.service", 0), ("mysql.service", 1)] {
        let old = json!([{ "kind": "mysql", "unit": unit }]);
        store(&server, with(json!({ "old_files": old })), 0).await?;
        let answer = app
            .post(format!("/servers/{}/maintenance", server.public_id))
            .acting_as(&owner)
            .form([("operation", "restart_database")])
            .await;
        match restarts {
            0 => answer.assert_invalid(&["operation"]),
            _ => answer.assert_redirect(),
        };
        let sent = runner
            .history()
            .iter()
            .filter(|one| one.script.ends_with("database restart mysql"))
            .count();
        assert_eq!(sent, restarts, "{unit}");
    }
    Ok(())
}

#[laravel::test]
async fn restart_services_runs_on_the_server_and_says_what_is_left(app: Application) -> laravel::Result<()> {
    let remote = support::FakeRemote::new();
    let runner = remote.runner();
    let left = with(json!({"old_files": [{"kind": "postgresql", "unit": "postgresql@18-main.service"}]}));
    runner.on_key("updates.restart", FakeResponse::ok().stdout(left.to_string()));
    remote.install(&app);
    let (owner, team) = support::owner().await?;
    let mut server = server(&team, Some("0.12.0")).await?;
    let url = format!("/servers/{}/maintenance", server.public_id);
    let restart = [("operation", "restart_services")];
    let postgres = [("operation", "restart_postgres")];

    let post = async |user: &User, form| app.post(url.clone()).acting_as(user).form(form).await;
    post(&owner, restart).await.assert_invalid(&["operation"]);
    assert!(runner.keys().is_empty());

    update!(server {
        agent_version: Some("0.13.0")
    })
    .await?;
    for role in [TeamRole::Viewer, TeamRole::Deployer] {
        let (member, own_team) = support::member(role).await?;
        post(&member, restart).await.assert_not_found();
        let own = self::server(&own_team, Some("0.13.0")).await?;
        app.post(format!("/servers/{}/maintenance", own.public_id))
            .acting_as(&member)
            .form(restart)
            .await
            .assert_forbidden();
    }
    assert!(runner.keys().is_empty());
    post(&owner, postgres).await.assert_invalid(&["operation"]);

    post(&owner, restart).await.assert_redirect();
    assert!(runner.history()[0].script.ends_with("sokmo-agent updates restart"));
    app.assert_database_has(
        "audit_logs",
        json!({"action": "server.restart_services", "result": "succeeded", "target": server.name}),
    )
    .await;
    assert_eq!(says(&app, &owner, &server).await.2, "old_files");
    // Now a restart of PostgreSQL has a purpose, without new settings.
    runner.on_key("updates.status", FakeResponse::ok().stdout(fine().to_string()));
    post(&owner, postgres).await.assert_redirect();
    assert!(runner.history()[1].script.ends_with("postgres restart"));
    assert_eq!(says(&app, &owner, &server).await.0, "up_to_date");
    Ok(())
}

#[laravel::test]
async fn the_answer_goes_with_the_server(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let server = server(&team, Some("0.13.0")).await?;
    store(&server, fine(), 0).await?;
    Site::query().filter(Site::server_id.eq(server.id)).delete().await?;
    server.delete().await?;
    assert_eq!(ServerUpdate::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn only_an_agent_of_0_16_reloads_sites_that_started_during_an_installation(
    app: Application,
) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    for (version, reloads) in [("0.15.0", false), ("0.16.0", true)] {
        let server = server(&team, Some(version)).await?;
        store(&server, fine(), 0).await?;
        let page = app
            .get(format!("/servers/{}", server.public_id))
            .acting_as(&owner)
            .await;
        assert_eq!(prop(&page, "updates.reloads_started"), json!(reloads), "{version}");
    }
    Ok(())
}

#[laravel::test]
async fn a_restart_that_fails_keeps_the_last_answer(app: Application) -> laravel::Result<()> {
    let remote = support::FakeRemote::new();
    let runner = remote.runner();
    runner.on_key(
        "updates.restart",
        FakeResponse::exit(1).stderr("Could not restart: caddy.service"),
    );
    remote.install(&app);
    let (owner, team) = support::owner().await?;
    let server = server(&team, Some("0.13.0")).await?;
    let old = json!([{"kind": "service", "unit": "caddy.service"}]);
    store(&server, with(json!({"old_files": old})), 0).await?;
    app.post(format!("/servers/{}/maintenance", server.public_id))
        .acting_as(&owner)
        .form([("operation", "restart_services")])
        .await
        .assert_invalid(&["operation"]);
    app.assert_database_has(
        "audit_logs",
        json!({"action": "server.restart_services", "result": "failed"}),
    )
    .await;
    assert_eq!(says(&app, &owner, &server).await.2, "old_files");
    Ok(())
}

#[laravel::test]
async fn a_restart_during_an_installation_says_when_to_try_again(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = server(&team, Some("0.16.0")).await?;
    for said in [
        "The server is installing packages. Try again in a few minutes.",
        "Another restart is still going on. Try again in a minute.",
    ] {
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(
            "updates.restart",
            FakeResponse::exit(1).stderr(format!("Error: {said}")),
        );
        app.post(format!("/servers/{}/maintenance", server.public_id))
            .acting_as(&owner)
            .form([("operation", "restart_services")])
            .await
            .assert_invalid_messages(&[("operation", &format!("Could not apply this change. {said}"))]);
    }
    Ok(())
}

#[laravel::test]
async fn a_database_excluded_from_nightly_updates_is_named_beside_an_automatic_fix(
    app: Application,
) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = server(&team, Some("0.18.0")).await?;
    let report = with(json!({"waiting": [
        {"kind":"ubuntu_security", "packages":1, "kept_database":["mariadb-server"], "by_hand":true},
        {"kind":"ubuntu_security", "packages":1, "kept_database":[]},
    ]}));
    store(&server, report, 0).await?;
    assert_eq!(
        says(&app, &owner, &server).await,
        (json!("behind"), Value::Null, json!("by_hand"))
    );
    let page = app
        .get(format!("/servers/{}", server.public_id))
        .acting_as(&owner)
        .await;
    page.assert_inertia()
        .equals("updates.waiting.0.fix", true)
        .equals("updates.waiting.0.installer", "person")
        .equals("updates.waiting.0.kept_database.0", "mariadb-server")
        .equals("updates.waiting.1.fix", true)
        .equals("updates.waiting.1.installer", "server");
    Ok(())
}

#[laravel::test]
async fn reboot_plan_is_refreshed_when_the_setting_changes(app: Application) -> laravel::Result<()> {
    let remote = support::FakeRemote::new();
    let runner = remote.runner();
    remote.install(&app);
    let (owner, team) = support::owner().await?;
    let server = server(&team, Some("0.21.0")).await?;
    let url = format!("/servers/{}", server.public_id);
    let page = async || app.get(url.clone()).acting_as(&owner).await;
    store(&server, fine(), 0).await?;
    page().await.assert_inertia().missing("updates.reboot_at");

    let mut report = fine();
    let now = report["now"].as_i64().unwrap();
    report["reboot_plan"] = json!({ "at": now + HOUR });
    store(&server, report.clone(), 2).await?;
    page().await.assert_inertia().missing("updates.reboot_at");
    store(&server, report, 0).await?;
    let planned = prop(&page().await, "updates.reboot_at");
    assert!(planned.as_str().unwrap().ends_with(":00Z"), "{planned}");

    runner.on_key("agent.reboot_window", FakeResponse::ok());
    for operation in ["enable_reboots", "disable_reboots"] {
        runner.on_key(
            "updates.status",
            FakeResponse::ok().stdout(with(json!({"reboot_plan":"none"})).to_string()),
        );
        app.post(format!("{url}/maintenance"))
            .acting_as(&owner)
            .form([("operation", operation)])
            .await
            .assert_redirect();
        page().await.assert_inertia().equals("updates.reboot_at", Value::Null);
    }
    assert_eq!(runner.keys().iter().filter(|key| *key == "updates.status").count(), 2);

    // An older agent leaves the planned restart, and says nothing about it.
    let mut server = server;
    update!(server {
        agent_version: Some("0.20.0")
    })
    .await?;
    let back = app
        .post(format!("{url}/maintenance"))
        .acting_as(&owner)
        .form([("operation", "disable_reboots")])
        .await;
    let page = app.get(url.clone()).acting_as(&owner).with_cookies_from(&back).await;
    page.assert_inertia().flash(
        "success",
        "Automatic restarts are off. If the server has already planned one for tonight, it stays.",
    );
    assert_eq!(runner.keys().iter().filter(|key| *key == "updates.status").count(), 2);
    Ok(())
}

#[laravel::test]
async fn restart_tells_the_owner_one_php_site_will_reload_later(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = server(&team, Some("0.22.0")).await?;
    let runner = support::FakeRemote::new().install(&app);
    let report = with(json!({"php_sites_starting": 1}));
    runner.on_key("updates.restart", FakeResponse::ok().stdout(report.to_string()));
    let url = format!("/servers/{}", server.public_id);
    let back = app
        .post(format!("{url}/maintenance"))
        .acting_as(&owner)
        .form([("operation", "restart_services")])
        .await;
    back.assert_redirect();
    let page = app.get(url).acting_as(&owner).with_cookies_from(&back).await;
    page.assert_inertia().flash(
        "success",
        "One PHP site was still starting. Sokmo will try to reload it at the next check.",
    );
    Ok(())
}
