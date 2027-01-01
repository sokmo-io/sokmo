use crate::support::{FakeRemote, SignsIn as _, owner};
use app::actions::deployments::{Actor, SiteBusy, deploy, rollback};
use app::actions::{after_restore, connect, database_answers, database_programs, health::Unchecked, metrics, recovery};
use app::jobs::{CollectServerMetrics, InstallDatabase, ProvisionServer, RunDeployment, SetUpSite, SwitchServerAgent};
use app::models::{
    AccessToken, DatabaseMonitor, DeploymentStatus, HealthCheck, Project, Provider, ProvisionStep, Server,
    ServerDatabase, ServerRole, ServerStatus, SetupStatus, Site, SiteStatus, Team, TokenScope, Trigger, WebServer,
};
use app::notifications::Outage;
use app::services::remote::Remote;
use laravel::model::{create, update};
use laravel::{db, queue};

use laravel::testing::prelude::*;

#[test]
fn a_new_status_is_unknown() {
    let status: ServerStatus = serde_json::from_value(json!("hibernating")).unwrap();
    assert_eq!(json!(status), "unknown");
}

#[test]
fn a_new_role_is_unknown() {
    let role: ServerRole = serde_json::from_value(json!("relay")).unwrap();
    assert_eq!(json!(role), "unknown");
    assert!(!role.can_create_site());
    assert!(role.provisioning().is_err());
    assert!(role.required_agent().is_err());
}

#[test]
fn a_new_web_server_is_unknown() {
    let web: WebServer = serde_json::from_value(json!("future_web")).unwrap();
    assert_eq!(json!(web), "unknown");
    assert!(web.engine().is_err());
}

#[test]
fn a_new_provider_keeps_its_name() {
    let provider: Provider = serde_json::from_value(json!("future_cloud")).unwrap();
    assert_eq!(json!(provider), "future_cloud");
}

async fn fleet(team: &Team) -> laravel::Result<[Server; 4]> {
    let make = async |name: &str| Server::factory().recycle(team).create().name(name).await;
    let servers = [make("a").await?, make("b").await?, make("c").await?, make("d").await?];
    let [a, b, c, d] = servers.each_ref().map(|server| server.id.cast_signed());
    db::query!("UPDATE servers SET status = 'hibernating' WHERE id = {a}")
        .update()
        .await?;
    db::query!("UPDATE servers SET role = 'relay' WHERE id = {b}")
        .update()
        .await?;
    db::query!("UPDATE servers SET web_server = 'future_web' WHERE id = {c}")
        .update()
        .await?;
    db::query!("UPDATE servers SET provider = 'future_cloud' WHERE id = {d}")
        .update()
        .await?;
    Ok(servers)
}

#[laravel::test]
async fn the_pages_search_and_mcp_show_the_server_names(app: Application) -> laravel::Result<()> {
    let (user, team) = owner().await?;
    let servers = fleet(&team).await?;
    let project = Project::find_or_fail(servers[0].project_id).await?;
    for path in [
        "/servers".to_owned(),
        "/".into(),
        format!("/projects/{}", project.public_id),
    ] {
        let response = app.get(path).acting_as(&user).await;
        let props = json!(response.assert_inertia().page().props);
        let rows = props["map"]["servers"]
            .as_array()
            .or_else(|| props["servers"].as_array())
            .unwrap();
        assert_eq!(rows.iter().filter(|row| row["status"] == "unknown").count(), 3);
    }
    app.get("/projects").acting_as(&user).await.assert_ok();
    for (index, server) in servers.iter().enumerate() {
        let status = if index == 3 { "ready" } else { "unknown" };
        app.get(format!("/servers/{}", server.public_id))
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("server.status", status);
    }
    let search = app.get("/search").acting_as(&user).await.assert_ok().json();
    let token = AccessToken::issue(&user, "read", TokenScope::Read).await?;
    let result = app
        .post("/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .token(&token.plain_text)
        .body(
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_servers","arguments":{}}})
                .to_string(),
        )
        .await
        .assert_ok()
        .json();
    for list in [&search, &result["result"]["structuredContent"]] {
        let rows = &list["servers"];
        for index in 0..3 {
            assert_eq!(rows[index]["status"], "unknown", "{list}");
        }
        assert_eq!(rows[1]["role"], "unknown");
        assert_eq!(rows[3]["status"], "ready");
        assert_eq!(rows[3]["provider"], "future_cloud");
    }
    Ok(())
}

#[laravel::test]
async fn metrics_continue_for_both_teams_and_old_jobs_do_nothing(app: Application) -> laravel::Result<()> {
    let (_, team) = owner().await?;
    let [a, b, c, d] = fleet(&team).await?;
    let other = Server::factory().create().await?;
    let queue = queue::fake();
    metrics::collect_all().await?;
    queue.assert_pushed_times::<CollectServerMetrics>(2);
    for id in [d.id, other.id] {
        queue.assert_pushed_where::<CollectServerMetrics>(move |job| job.server.id == id);
    }
    let runner = FakeRemote::new().install(&app);
    for server in [&a, &b, &c] {
        let saved = Server::find_or_fail(server.id).await?;
        assert!(FakeRemote::new().connect(&saved).await.is_err());
        assert!(FakeRemote::new().connect_for_poll(&saved).await.is_err());
        app.job(CollectServerMetrics { server: server.clone() })
            .await
            .assert_succeeded();
    }
    assert!(runner.keys().is_empty());
    for server in [&d, &other] {
        let runner = FakeRemote::new().install(&app);
        crate::server_metrics::healthy(&runner, &crate::server_metrics::disk(42, 29_000_000_000, None));
        app.job(CollectServerMetrics { server: server.clone() })
            .await
            .assert_succeeded();
        app.assert_database_has("server_metrics", json!({"server_id":server.id, "cpus":2}))
            .await;
    }
    for row in [
        json!({"id":a.id, "status":"hibernating"}),
        json!({"id":b.id, "role":"relay"}),
        json!({"id":c.id, "web_server":"future_web"}),
        json!({"id":d.id, "provider":"future_cloud"}),
    ] {
        app.assert_database_has("servers", row).await;
    }
    assert!(
        FakeRemote::new()
            .connect(&Server::find_or_fail(d.id).await?)
            .await
            .is_ok()
    );
    Ok(())
}

#[laravel::test]
async fn setup_removal_and_recovery_leave_the_real_names_alone(app: Application) -> laravel::Result<()> {
    let (user, team) = owner().await?;
    let [a, b, c, _] = fleet(&team).await?;
    let queue = queue::fake();
    for server in [&a, &b, &c] {
        let url = format!("/servers/{}", server.public_id);
        app.post(format!("{url}/provision"))
            .acting_as(&user)
            .json(json!({}))
            .await
            .assert_invalid(&["server"]);
        let id = server.id.cast_signed();
        db::query!("UPDATE servers SET host_key_fingerprint = 'saved' WHERE id = {id}")
            .update()
            .await?;
        app.delete(format!("{url}/host-key"))
            .acting_as(&user)
            .json(json!({}))
            .await
            .assert_invalid(&["server"]);
        app.assert_database_has("servers", json!({"id":id,"host_key_fingerprint":"saved"}))
            .await;
        app.delete(url)
            .signed_in_as(&user)
            .json(json!({"confirmation":server.name}))
            .await
            .assert_invalid(&["server"]);
    }
    queue.assert_not_pushed::<ProvisionServer>();
    let role = b.id.cast_signed();
    let web = c.id.cast_signed();
    db::query!("UPDATE servers SET status = 'provisioning', provision_started_at = updated_at WHERE id = {role}")
        .update()
        .await?;
    db::query!("UPDATE servers SET switching_agent = true, agent_switch_started_at = updated_at WHERE id = {web}")
        .update()
        .await?;
    let runner = FakeRemote::new().install(&app);
    app.job(ProvisionServer::new(b)).await.assert_succeeded();
    app.job(SwitchServerAgent::new(c)).await.assert_succeeded();
    assert!(runner.keys().is_empty());
    app.travel(48.hours());
    recovery::recover_lost_runs().await?;
    after_restore::close_unfinished().await?;
    app.assert_database_has("servers", json!({"id":a.id,"status":"hibernating"}))
        .await;
    app.assert_database_has("servers", json!({"id":role,"role":"relay","status":"provisioning"}))
        .await;
    app.assert_database_has(
        "servers",
        json!({"id":web,"web_server":"future_web","switching_agent":true}),
    )
    .await;
    Ok(())
}

#[laravel::test]
async fn only_the_installation_on_the_new_provider_continues(app: Application) -> laravel::Result<()> {
    let (_, team) = owner().await?;
    let servers = fleet(&team).await?;
    let runner = FakeRemote::new().install(&app);
    let queue = queue::fake();
    for server in &servers {
        create!(ServerDatabase {
            server_id: server.id,
            kind: "mysql",
            version: "9.7",
            actor: "Alex",
        })
        .await?;
    }
    database_programs::move_along().await?;
    queue.assert_pushed_times::<InstallDatabase>(1);
    let allowed = ServerDatabase::on(servers[3].id).await?.unwrap().id;
    queue.assert_pushed_where::<InstallDatabase>(move |job| job.server_database_id == allowed);
    for server in &servers[..3] {
        let server_database_id = ServerDatabase::on(server.id).await?.unwrap().id;
        app.job(InstallDatabase { server_database_id }).await.assert_succeeded();
        assert!(ServerDatabase::on(server.id).await?.unwrap().installing());
    }
    assert!(runner.keys().is_empty());
    Ok(())
}

fn panel() -> Application {
    app::testing::configure()
        .with_env("APP_URL", "https://panel.test")
        .create()
}

#[laravel::test(app = panel)]
async fn expiry_keeps_a_draft_with_a_new_web_server(app: Application) -> laravel::Result<()> {
    let (user, _) = owner().await?;
    let draft = async || connect::draft(&user, None, None, None, ServerRole::App, WebServer::Caddy, None).await;
    let first = draft().await?.id;
    db::query!("UPDATE servers SET web_server = 'future_web' WHERE public_id = {first}")
        .update()
        .await?;
    let second = draft().await?.id;
    assert_ne!(first, second);
    app.travel(26.hours());
    connect::expire_drafts().await?;
    app.assert_database_has("servers", json!({"public_id":first,"web_server":"future_web"}))
        .await;
    app.assert_database_missing("servers", json!({"public_id":second}))
        .await;
    Ok(())
}

#[laravel::test]
async fn an_unknown_server_keeps_its_unused_monitor_and_open_outage(_app: Application) -> laravel::Result<()> {
    let (_, team) = owner().await?;
    let [server, ..] = fleet(&team).await?;
    let now = laravel::now().timestamp();
    let monitor = create!(DatabaseMonitor {
        server_id: server.id,
        kind: "mysql",
        failing_since: now,
        checked_at: now,
        down_since: now,
    })
    .await?;
    let outage = create!(Outage {
        team_id: team.id,
        server_id: server.id,
        database_kind: "mysql",
        started_at: now,
        last_failed_at: now,
    })
    .await?;
    let other = Server::factory().recycle(&team).create().await?;
    let unused = create!(DatabaseMonitor {
        server_id: other.id,
        kind: "mysql",
        failing_since: now,
        checked_at: now,
    })
    .await?;
    database_answers::ask_all(&FakeRemote::new()).await?;
    assert!(DatabaseMonitor::find(unused.id).await?.is_none());
    assert_eq!(json!(monitor.fresh().await?), json!(monitor));
    assert_eq!(json!(outage.fresh().await?), json!(outage));
    Ok(())
}

async fn unknown_database(team: &Team, site: &mut Site) -> laravel::Result<()> {
    let host = Server::factory()
        .recycle(team)
        .create()
        .role(ServerRole::Database)
        .await?;
    update!(site {
        database: "server",
        database_server_id: Some(host.id),
        database_network: Some("private"),
    })
    .await?;
    let id = host.id.cast_signed();
    db::query!("UPDATE servers SET web_server = 'future_web' WHERE id = {id}")
        .update()
        .await?;
    Ok(())
}

#[laravel::test]
async fn changes_wait_for_a_known_database_server(app: Application) -> laravel::Result<()> {
    let (user, team) = owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    unknown_database(&team, &mut site).await?;
    let queue = queue::fake();
    app.put(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .json(json!({"workers": 3}))
        .await
        .assert_invalid(&["server"]);
    app.post(format!("/sites/{}/domains", site.public_id))
        .acting_as(&user)
        .json(json!({"domain": "new.example.com", "role": "serve"}))
        .await
        .assert_invalid(&["domain"]);

    update!(site {
        setup_waiting_at: laravel::now()
    })
    .await?;
    // The database keeps fewer digits of a second than the clock.
    site.refresh().await?;
    app.job(SetUpSite { site_id: site.id }).await.assert_succeeded();
    SetUpSite { site_id: site.id }
        .failed(&laravel::Error::msg("Too many attempts"))
        .await?;
    app.travel(4.hours());
    recovery::recover_lost_runs().await?;
    let saved = Site::find_or_fail(site.id).await?;
    assert_eq!(saved.setup_waiting_at, site.setup_waiting_at);
    assert_eq!(saved.setup_status, SetupStatus::Ok);
    queue.assert_not_pushed::<SetUpSite>();
    Ok(())
}

#[laravel::test]
async fn recovery_keeps_a_removal_with_an_unknown_database_server(app: Application) -> laravel::Result<()> {
    let (_, team) = owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    unknown_database(&team, &mut site).await?;
    update!(site {
        removing_at: laravel::now(),
        removal_id: laravel::str::uuid(),
    })
    .await?;
    app.travel((recovery::REMOVAL_LOST_AFTER_MINUTES + 1).minutes());
    assert_eq!(recovery::recover_lost_runs().await?.removals, 0);
    assert!(Site::find_or_fail(site.id).await?.removing());
    Ok(())
}

#[laravel::test]
async fn setup_is_not_sent_for_an_unknown_database_server(_app: Application) -> laravel::Result<()> {
    let (_, team) = owner().await?;
    let mut site = Site::factory()
        .recycle(&team)
        .create()
        .setup_status(SetupStatus::Pending)
        .await?;
    unknown_database(&team, &mut site).await?;
    let queue = queue::fake();
    database_programs::move_along().await?;
    queue.assert_not_pushed::<SetUpSite>();
    Ok(())
}

#[laravel::test]
async fn an_unknown_server_allows_only_local_environment_saves(app: Application) -> laravel::Result<()> {
    let (user, team) = owner().await?;
    let [server, ..] = fleet(&team).await?;
    let queue = queue::fake();
    for status in [SetupStatus::Ok, SetupStatus::Pending] {
        let site = Site::factory()
            .recycle(&team)
            .for_(Site::server, &server)
            .create()
            .setup_status(status)
            .await?;
        let response = app
            .post(format!("/sites/{}/environment", site.public_id))
            .signed_in_as(&user)
            .json(json!({"key":"APP_NAME","value":"Shop","restart":false}))
            .await;
        let saved = Site::find_or_fail(site.id).await?;
        if status == SetupStatus::Ok {
            response.assert_invalid_messages(&[("key", Server::UNKNOWN)]);
            assert!(saved.environment.is_none());
        } else {
            response.assert_redirect();
            assert!(saved.environment_keys().contains(&"APP_NAME".to_owned()));
        }
        assert!(saved.environment_pending_at.is_none());
    }
    queue.assert_not_pushed::<app::jobs::PushEnvironment>();
    Ok(())
}

#[laravel::test]
async fn a_site_left_out_of_checks_does_not_report_a_stopped_panel(app: Application) -> laravel::Result<()> {
    let (_, team) = owner().await?;
    let (site, _) = crate::support::site_with_releases(&team, 1).await?;
    create!(HealthCheck {
        site: &site,
        status_code: 200,
        checked_at: laravel::now()
    })
    .await?;
    let id = site.server_id.cast_signed();
    db::query!("UPDATE servers SET role = 'relay' WHERE id = {id}")
        .update()
        .await?;
    app.travel(10.minutes());
    let silent = Unchecked::of_team(team.id).await?;
    assert_eq!(silent.status(site.id, site.status), SiteStatus::Up);
    assert!(silent.stopped(team.id).await?.is_none());
    Ok(())
}

#[laravel::test]
async fn an_unknown_database_server_blocks_a_new_deploy(_app: Application) -> laravel::Result<()> {
    let (_, team) = owner().await?;
    let (mut site, releases) = crate::support::site_with_releases(&team, 2).await?;
    unknown_database(&team, &mut site).await?;
    let _queue = queue::fake();
    let start = deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await;
    assert!(start.is_err_and(|error| error.is::<SiteBusy>()));
    Ok(())
}

#[laravel::test]
async fn sites_and_the_team_open_with_every_kind_of_server(app: Application) -> laravel::Result<()> {
    let (user, team) = owner().await?;
    let servers = fleet(&team).await?;
    let provider = &servers[3];
    update!(Server::query().filter(Server::id.eq(provider.id)) {
        host_key: "ssh-ed25519 AAAA"
    })
    .await?;
    for server in &servers {
        let site = Site::factory()
            .recycle(&team)
            .for_(Site::server, server)
            .create()
            .await?;
        let now = laravel::now().timestamp();
        create!(Outage {
            team_id: team.id,
            server_id: server.id,
            started_at: now,
            last_failed_at: now,
        })
        .await?;
        let name = site.database_name();
        create!(app::models::SiteDatabase {
            site: &site,
            name: &name,
            username: &name
        })
        .await?;
        let release = app::models::Release::factory()
            .for_(app::models::Release::site, &site)
            .create()
            .await?;
        let deploy = crate::support::deployed(&site, &release, DeploymentStatus::Succeeded).await?;
        app.get(format!("/deployments/{}", deploy.public_id))
            .acting_as(&user)
            .await
            .assert_ok();
        app.get(format!("/sites/{}", site.public_id))
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("site.id", site.public_id);
    }
    for path in [
        "/sites",
        "/sites/create",
        "/sites/protection",
        "/servers/create",
        "/servers/security",
        "/settings/team",
        "/backups",
        "/notifications",
        "/audit",
    ] {
        app.get(path).signed_in_as(&user).await.assert_ok();
    }
    for tab in [
        "sites",
        "databases",
        "backups",
        "access",
        "security",
        "updates",
        "tuning",
        "logs",
        "settings",
    ] {
        app.get(format!("/servers/{}/{tab}", provider.public_id))
            .acting_as(&user)
            .await
            .assert_ok();
    }
    Ok(())
}

#[laravel::test]
async fn a_new_provision_step_status_survives_recovery_of_the_running_step(app: Application) -> laravel::Result<()> {
    let (user, team) = owner().await?;
    let server = Server::factory()
        .recycle(&team)
        .provisioning(0)
        .create()
        .provision_started_at(laravel::now().timestamp())
        .await?;
    for (position, key) in [(1_i16, "connect"), (2, "packages")] {
        create!(ProvisionStep {
            server_id: server.id,
            position,
            key,
            label: key,
            command: key,
            status: app::models::StepStatus::Running,
        })
        .await?;
    }
    let id = server.id.cast_signed();
    db::query!("UPDATE provision_steps SET status = 'dreaming' WHERE server_id = {id} AND position = 1")
        .update()
        .await?;
    app.get(format!("/servers/{}", server.public_id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("steps.0.status", "unknown");

    app.travel((recovery::PROVISION_LOST_AFTER_MINUTES + 1).minutes());
    assert_eq!(recovery::recover_lost_runs().await?.provisions, 1);
    for (position, status) in [(1, "dreaming"), (2, "failed")] {
        app.assert_database_has(
            "provision_steps",
            json!({"server_id":id, "position":position, "status":status}),
        )
        .await;
    }
    Ok(())
}

#[laravel::test(app = crate::support::database_queue)]
async fn a_deploy_queued_without_a_separate_database_waits_if_its_new_host_is_unknown(
    app: Application,
) -> laravel::Result<()> {
    let (_, team) = owner().await?;
    for rolling_back in [false, true] {
        let (mut site, releases) = crate::support::site_with_releases(&team, 2).await?;
        let runner = FakeRemote::new().install(&app);
        let deployment = if rolling_back {
            crate::support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
            rollback(&site, &releases[0], Actor::GitHub).await?
        } else {
            deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?
        };
        unknown_database(&team, &mut site).await?;
        let job = || RunDeployment {
            deployment: deployment.clone(),
        };
        db::query!("DELETE FROM jobs").delete().await?;
        app.travel(4.hours());
        recovery::recover_lost_runs().await?;
        app.job(job()).await.assert_succeeded();
        app.assert_database_count("jobs", 1).await;
        let (delayed,): (bool,) = db::query!("SELECT available_at = created_at + interval '5 minutes' FROM jobs")
            .select_one_as()
            .await?
            .unwrap();
        assert!(delayed);
        assert_eq!(deployment.fresh().await?.unwrap().status, DeploymentStatus::Queued);
        assert!(runner.keys().is_empty());

        let id = site.database_server_id.unwrap().cast_signed();
        db::query!("UPDATE servers SET web_server = 'caddy' WHERE id = {id}")
            .update()
            .await?;
        assert_eq!(recovery::recover_lost_runs().await?.deployments, 0);
        assert_eq!(deployment.fresh().await?.unwrap().status, DeploymentStatus::Queued);
        app.travel(5.minutes());
        db::query!("DELETE FROM jobs").delete().await?;
        let queue = queue::fake();
        FakeRemote::new().refusing("Offline").install(&app);
        app.job(job()).await.assert_succeeded();
        assert!(deployment.fresh().await?.unwrap().claimed_at.is_some());
        db::query!("UPDATE servers SET web_server = 'future_web' WHERE id = {id}")
            .update()
            .await?;
        app.job(job()).await.assert_succeeded();
        queue.assert_not_pushed::<RunDeployment>();
    }
    Ok(())
}

#[test]
fn a_new_leftover_reason_is_unknown() {
    let name: app::models::LeftoverReason = serde_json::from_value(json!("no_space")).unwrap();
    assert_eq!(json!(name), "unknown");
}

#[laravel::test]
async fn only_the_leftover_with_a_known_reason_is_checked_again(app: Application) -> laravel::Result<()> {
    let (user, team) = owner().await?;
    let site = crate::support::backups::site(&team).await?;
    let left = async || {
        create!(app::models::RestoreLeftover {
            server_id: site.server_id,
            site_id: Some(site.id),
            job_id: laravel::str::uuid7(),
            database_name: site.database_name(),
            owner: site.public_id.to_string(),
            kind: "postgresql",
            next_try_at: laravel::now().timestamp(),
        })
        .await
    };
    let id = left().await?.id.cast_signed();
    let other = left().await?;
    db::query!("UPDATE restore_leftovers SET reason = 'no_space' WHERE id = {id}")
        .update()
        .await?;
    app.get(format!("/sites/{}/backups", site.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("backups.leftovers.0.reason", "unknown");

    let queue = queue::fake();
    app::actions::restore_leftovers::move_along().await?;
    queue.assert_pushed_where::<app::jobs::ClearLeftovers>(|job| job.server_id == site.server_id);
    app::actions::restore_leftovers::clear(&FakeRemote::new(), site.server_id).await?;
    app.assert_database_has("restore_leftovers", json!({"id":other.id,"reason":"old_agent"}))
        .await;
    app.assert_database_has("restore_leftovers", json!({"id":id,"reason":"no_space"}))
        .await;
    Ok(())
}
