//! The Logs page of a server: who may open it, which logs it offers, which one opens first, and what a
//! read of one asks of the server. The live streams are in `site_log_streams.rs`.

use crate::support;

use app::models::{
    Daemon, DaemonKind, DaemonStatus, ProgramState, Server, ServerDatabase, ServerRole, ServerStatus, Site, Team,
    TeamRole, User,
};
use app::notifications::Outage;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;
use sokmo_engine::FakeResponse;
use sokmo_engine::agent::HELPER;

/// A server that is set up, with this agent.
async fn server(team: &Team, agent: &str) -> laravel::Result<Server> {
    let mut server = Server::factory().recycle(team).create().await?;
    update!(server {
        host_key: "ssh-ed25519 AAAAexample",
        ssh_user: "sokmo",
        agent_private_key: "agent-key",
        agent_version: Some(agent),
    })
    .await?;
    Ok(server)
}

async fn site(team: &Team, server: &Server) -> laravel::Result<Site> {
    Site::factory().recycle(team).for_(Site::server, server).create().await
}

fn page(server: &Server) -> String {
    format!("/servers/{}/logs", server.public_id)
}

fn read(server: &Server, source: &str) -> String {
    format!("{}/lines?source={source}", page(server))
}

async fn logs(app: &Application, user: &User, server: &Server) -> Value {
    app.get(page(server))
        .acting_as(user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("tab", "logs")
        .prop("logs")
        .cloned()
        .unwrap_or_default()
}

fn ago(minutes: i64) -> Timestamp {
    laravel::now().minus(minutes.minutes()).timestamp()
}

fn entry(message: &str) -> String {
    json!({
        "__CURSOR": "s=a;i=1", "__REALTIME_TIMESTAMP": "1704067200000000", "PRIORITY": "3",
        "SYSLOG_IDENTIFIER": "systemd", "MESSAGE": message,
    })
    .to_string()
}

#[laravel::test]
async fn only_who_manages_the_server_reads_its_logs(app: Application) -> laravel::Result<()> {
    support::FakeRemote::new().install(&app);
    let (stranger, _) = support::owner().await?;
    for role in [TeamRole::Owner, TeamRole::Admin, TeamRole::Deployer, TeamRole::Viewer] {
        let (user, team) = support::member(role).await?;
        let server = server(&team, "0.15.0").await?;
        let stream = format!("{}/stream?source=system&probe=1", page(&server));
        let manages = matches!(role, TeamRole::Owner | TeamRole::Admin);
        for (address, open) in [(page(&server), 200), (read(&server, "system"), 200), (stream, 204)] {
            let expected = if manages { open } else { 403 };
            app.get(&address).acting_as(&user).await.assert_status(expected);
            app.get(&address).acting_as(&stranger).await.assert_not_found();
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_request_can_only_choose_a_log_that_the_server_has(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let both = server(&team, "0.15.0").await?;
    let mut apps = server(&team, "0.15.0").await?;
    update!(apps { role: ServerRole::App }).await?;
    let mut databases = server(&team, "0.15.0").await?;
    update!(databases {
        role: ServerRole::Database
    })
    .await?;
    for (server, sources) in [
        (&both, &["web-server", "postgresql", "system", "agent"][..]),
        (&apps, &["web-server", "system", "agent"]),
        (&databases, &["postgresql", "system", "agent"]),
    ] {
        let logs = logs(&app, &owner, server).await;
        assert_eq!(logs["sources"], json!(sources));
        assert_eq!(logs["sites_live"], true);
        assert!(logs["agent_needed"].is_null() && logs["problem"].is_null());
    }
    // Also when it failed or is on its way: then there is no log yet.
    let mut mysql = create!(ServerDatabase {
        server_id: both.id,
        kind: "mysql",
        version: "9.7",
        actor: "Alex",
    })
    .await?;
    app.get(read(&both, "mysql")).acting_as(&owner).await.assert_status(422);
    update!(mysql {
        state: ProgramState::Ready
    })
    .await?;
    let sources = json!(["web-server", "postgresql", "mysql", "system", "agent"]);
    assert_eq!(logs(&app, &owner, &both).await["sources"], sources);
    for (server, source) in [
        (&apps, "mysql"),
        (&apps, "postgresql"),
        (&databases, "web-server"),
        (&both, "ssh.service"),
        (&both, "..%2Fsystem"),
        (&both, "system%20--file%3D%2Fetc%2Fshadow"),
        (&both, ""),
    ] {
        for address in [read(server, source), read(server, source).replace("lines", "stream")] {
            app.get(address).acting_as(&owner).await.assert_status(422);
        }
    }
    assert!(runner.history().is_empty(), "no command ran");

    let mut waiting = server(&team, "0.15.0").await?;
    update!(waiting {
        status: ServerStatus::Waiting
    })
    .await?;
    app.get(read(&waiting, "system"))
        .acting_as(&owner)
        .await
        .assert_not_found();
    Ok(())
}

#[laravel::test]
async fn a_read_hides_the_secrets_of_every_site_that_uses_the_server(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "server.log",
        FakeResponse::ok().stdout(entry("first-secret second-secret third-secret other-secret")),
    );
    let (owner, team) = support::owner().await?;
    let here = server(&team, "0.15.0").await?;
    let elsewhere = server(&team, "0.15.0").await?;
    for (on, database, secret) in [
        (&here, None, "first-secret"),
        (&here, None, "second-secret"),
        (&elsewhere, Some(here.id), "third-secret"),
        (&elsewhere, None, "other-secret"),
    ] {
        let mut site = site(&team, on).await?;
        update!(site {
            environment: format!("TOKEN={secret}"),
            database_server_id: database,
        })
        .await?;
    }
    let response = app
        .get(format!("{}&lines=99999", read(&here, "system")))
        .acting_as(&owner)
        .await;
    response.assert_ok().assert_header("cache-control", "no-store");
    let body: Value = response.json();
    assert_eq!(
        body["lines"],
        json!([{
            "t": "2024-01-01T00:00:00Z", "level": "err",
            "msg": "systemd: [redacted] [redacted] [redacted] other-secret",
        }])
    );
    let history = runner.history();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].script, format!("{HELPER} log system 2000 json"));
    Ok(())
}

#[laravel::test]
async fn an_older_agent_is_not_asked_and_the_page_says_what_it_needs(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let mut server = server(&team, "0.12.0").await?;
    update!(server {
        agent_update_error: "apt failed",
        agent_update_tried_at: ago(1),
    })
    .await?;
    let logs = logs(&app, &owner, &server).await;
    assert_eq!(logs["agent_needed"], "0.15.0");
    assert_eq!(logs["sites_live"], false);
    assert!(logs["problem"].is_null(), "its own log cannot be read");
    app.get(read(&server, "system"))
        .acting_as(&owner)
        .await
        .assert_status(409);
    assert!(runner.history().is_empty());
    Ok(())
}

#[laravel::test]
async fn a_server_that_does_not_answer_or_has_no_such_program_is_told_apart(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = server(&team, "0.15.0").await?;
    let address = read(&server, "postgresql");
    support::FakeRemote::new().refusing("timed out").install(&app);
    app.get(&address).acting_as(&owner).await.assert_status(502);

    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("server.log", FakeResponse::ok().stdout("not-found"));
    let body: Value = app.get(&address).acting_as(&owner).await.json();
    assert_eq!(body["missing"], true);
    assert_eq!(body["lines"], json!([]));
    Ok(())
}

#[laravel::test]
async fn the_page_opens_the_log_of_the_newest_problem(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let mut server = server(&team, "0.15.0").await?;
    let mut shop = site(&team, &server).await?;
    update!(shop { workers: 2 }).await?;
    let blog = site(&team, &server).await?;
    // A site of another server, which is down since a moment ago.
    let (other, _) = support::site_with_releases(&team, 1).await?;
    for (site, since) in [(&shop, 90), (&other, 1)] {
        create!(Outage {
            team_id: team.id,
            site_id: Some(site.id),
            started_at: ago(since),
            last_failed_at: ago(0),
        })
        .await?;
    }
    let problem = logs(&app, &owner, &server).await["problem"].clone();
    assert_eq!(problem["kind"], "site_down");
    assert_eq!(problem["site_id"], json!(shop.public_id));

    create!(Daemon {
        site: &blog,
        kind: DaemonKind::Scheduler,
        unit_name: "blog-scheduler.timer",
        status: DaemonStatus::Active,
        stopped_at: Some(ago(30)),
    })
    .await?;
    let problem = logs(&app, &owner, &server).await["problem"].clone();
    assert_eq!(problem["kind"], "scheduler_stopped");
    assert_eq!(problem["site_id"], json!(blog.public_id));

    update!(server {
        agent_update_error: "apt failed",
        agent_update_tried_at: ago(5),
    })
    .await?;
    let problem = logs(&app, &owner, &server).await["problem"].clone();
    assert_eq!(problem["kind"], "agent_update_failed");
    assert!(problem["site_id"].is_null());

    create!(Daemon {
        site: &shop,
        kind: DaemonKind::Worker,
        unit_name: "shop-worker@.service",
        status: DaemonStatus::Failed,
    })
    .await?;
    let problem = logs(&app, &owner, &server).await["problem"].clone();
    assert_eq!(problem["kind"], "worker_failed");
    assert_eq!(problem["site_id"], json!(shop.public_id));
    Ok(())
}
