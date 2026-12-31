use crate::support;

use app::jobs::{SetUpSite, SwitchServerAgent};
use app::models::{AuditLog, DaemonKind, Server, SetupStatus, Site, TeamRole};
use app::services::remote::Remote;
use app::services::ssh_keys;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use sokmo_engine::FakeResponse;

#[laravel::test]
async fn only_managers_can_queue_the_switch(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let (admin, team) = support::member(TeamRole::Admin).await?;
    let server = Server::factory().recycle(&team).create().await?;
    let url = format!("/servers/{}/agent", server.public_id);
    app.post(url.clone()).await.assert_redirect_to("/login");
    let (other, _) = support::owner().await?;
    app.post(url.clone()).acting_as(&other).await.assert_not_found();
    let (deployer, other_team) = support::member(TeamRole::Deployer).await?;
    let other_server = Server::factory().recycle(&other_team).create().await?;
    app.post(format!("/servers/{}/agent", other_server.public_id))
        .acting_as(&deployer)
        .await
        .assert_forbidden();
    queue.assert_nothing_pushed();
    app.post(url)
        .acting_as(&admin)
        .await
        .assert_redirect_to(format!("/servers/{}/access", server.public_id));
    queue.assert_pushed_times::<SwitchServerAgent>(1);
    queue.assert_pushed_where::<SwitchServerAgent>(|job| job.queue() == "maintenance" && job.server.id == server.id);
    app.assert_database_has(
        "audit_logs",
        json!({"action":"server.agent","result":"queued","target":server.name}),
    )
    .await;
    let entry = AuditLog::first_where(AuditLog::action.eq("server.agent"))
        .await?
        .or_abort(404)?;
    assert_eq!(entry.meta.unwrap()["server_id"], server.id);
    Ok(())
}

async fn existing() -> laravel::Result<(Server, Site)> {
    let mut site = Site::factory().create().await?;
    update!(site {
        port: 8101,
        setup_status: SetupStatus::Ok
    })
    .await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    let keys = ssh_keys::generate("old")?;
    update!(server {
        ssh_private_key: &keys.private_key,
        ssh_public_key: &keys.public_key,
        switching_agent: true
    })
    .await?;
    Ok((server, site))
}

#[laravel::test]
async fn switches_only_after_registering_existing_sites(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.17.0 protocol 1 configured"),
    );
    let (server, site) = existing().await?;
    let scheduler = create!(site.daemons() {
        kind: DaemonKind::Scheduler,
        unit_name: format!("/etc/cron.d/sokmo-{}", site.slug)
    })
    .await?;
    app.job(SwitchServerAgent::new(server.clone())).await.assert_succeeded();
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.ssh_user, "sokmo");
    assert!(saved.agent_switch_started_at.is_none() && !saved.maintenance_claimed);
    app.assert_database_has(
        "daemons",
        json!({"id": scheduler.id, "unit_name": site.target()?.scheduler_timer()}),
    )
    .await;
    assert!(saved.ssh_private_key.is_none());
    assert!(saved.agent_private_key.is_some() && saved.agent_private_key != server.ssh_private_key);
    assert_eq!(
        runner.keys(),
        ["provision.agent", "agent.version", "site.apply", "agent.retire_key"]
    );
    let history = runner.history();
    assert!(history[0].script.contains(&format!("{}:{}", site.id, site.public_id)));
    assert!(!history[0].script.contains(server.ssh_public_key.as_deref().unwrap()));
    assert_eq!(history[1].script, "sudo -n /usr/sbin/sokmo-agent version");
    let spec: sokmo_engine::agent::SiteSpec = serde_json::from_slice(history[2].stdin.as_ref().unwrap())?;
    assert_eq!(spec.owner, site.public_id.to_string());
    let entry = AuditLog::first_where(AuditLog::action.eq("server.agent"))
        .await?
        .or_abort(404)?;
    assert_eq!(entry.meta.unwrap()["server_id"], server.id);
    Ok(())
}

#[laravel::test]
async fn a_site_in_an_unknown_language_stops_the_switch(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (server, site) = existing().await?;
    let id = site.id.cast_signed();
    laravel::db::query!("UPDATE sites SET runtime = 'future' WHERE id = {id}")
        .update()
        .await?;
    app.job(SwitchServerAgent::new(server.clone())).await.assert_succeeded();
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.ssh_user, "root");
    assert_eq!(saved.ssh_private_key, server.ssh_private_key);
    assert!(!saved.switching_agent);
    assert!(saved.agent_error.unwrap().contains("Update this Sokmo first"));
    assert!(runner.keys().is_empty());
    Ok(())
}

#[laravel::test]
async fn an_import_failure_keeps_root_and_reports_the_reason(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.17.0 protocol 1 configured"),
    );
    runner.on_key("site.apply", FakeResponse::exit(1).stderr("Unmanaged unit"));
    let (server, _) = existing().await?;
    app.job(SwitchServerAgent::new(server.clone())).await.assert_succeeded();
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.ssh_user, "root");
    assert_eq!(saved.ssh_private_key, server.ssh_private_key);
    assert!(!saved.switching_agent);
    assert!(saved.agent_error.unwrap().contains("Unmanaged unit"));
    assert!(!runner.keys().contains(&"agent.retire_key".into()));
    Ok(())
}

/// 0.15.0 refuses the units of a site that this panel wrote as root.
#[laravel::test]
async fn a_server_with_sites_switches_only_to_an_agent_that_knows_them(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let old = FakeResponse::ok().stdout("sokmo-agent 0.15.0 protocol 1 configured");
    runner.on_key("agent.version", old);
    let (server, _) = existing().await?;
    app.job(SwitchServerAgent::new(server.clone())).await.assert_succeeded();
    let mut saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.ssh_user, "root");
    let error = saved.agent_error.clone().unwrap();
    assert!(error.contains("needs sokmo-agent 0.17.0 or later"), "{error}");
    assert_eq!(runner.keys(), ["provision.agent", "agent.version"]);

    // The next try installs the agent again, so it gets the newer one.
    let retry = compatible(&app);
    update!(saved { switching_agent: true }).await?;
    app.job(SwitchServerAgent::new(saved)).await.assert_succeeded();
    assert_eq!(retry.keys()[0], "provision.agent");
    assert_eq!(Server::find_or_fail(server.id).await?.ssh_user, "sokmo");

    // Without a site that was set up there is nothing to import.
    let runner = support::FakeRemote::new().install(&app);
    let old = FakeResponse::ok().stdout("sokmo-agent 0.15.0 protocol 1 configured");
    runner.on_key("agent.version", old);
    let (server, mut site) = existing().await?;
    update!(site {
        setup_status: SetupStatus::Pending
    })
    .await?;
    let _queue = laravel::queue::fake();
    app.job(SwitchServerAgent::new(server.clone())).await.assert_succeeded();
    assert_eq!(Server::find_or_fail(server.id).await?.ssh_user, "sokmo");
    Ok(())
}

#[laravel::test]
async fn agent_setup_registers_before_creating_the_database(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (mut server, site) = existing().await?;
    install_agent(&mut server).await?;
    app.job(SetUpSite { site_id: site.id }).await.assert_succeeded();
    assert_eq!(
        runner.keys(),
        [
            "site.apply",
            "agent.version",
            "site.database",
            "site.database.sign_in",
            "site.directories",
            "site.app_key",
            "site.env"
        ]
    );
    let history = runner.history();
    assert!(
        history[2]
            .script
            .ends_with(&format!("sokmo-agent --owner {} db create {}", site.public_id, site.id))
    );
    for command in &history[3..] {
        assert!(
            command
                .script
                .contains(&format!("sudo -n -u site_{} /usr/bin/dash -c ", site.id))
        );
    }
    Ok(())
}

#[laravel::test]
async fn failed_key_read_stops_an_agent_environment_write(_app: Application) -> laravel::Result<()> {
    let fake = support::FakeRemote::new();
    let runner = fake.runner.clone();
    runner.on_key("site.app_key", FakeResponse::exit(4).stderr("unreadable"));
    let (mut server, mut site) = existing().await?;
    install_agent(&mut server).await?;
    let connection = fake.connect(&server).await?;
    assert!(app::actions::environments::push(&connection, &mut site).await.is_err());
    assert_eq!(runner.keys(), ["site.app_key"]);
    Ok(())
}

async fn install_agent(server: &mut Server) -> laravel::Result<()> {
    let keys = ssh_keys::generate("sokmo@test")?;
    update!(server {
        ssh_user: "sokmo",
        ssh_private_key: None::<String>,
        ssh_public_key: None::<String>,
        agent_private_key: &keys.private_key,
        switching_agent: false
    })
    .await?;
    Ok(())
}

#[laravel::test]
async fn fake_requires_the_selected_identitys_own_key(_app: Application) -> laravel::Result<()> {
    let fake = support::FakeRemote::new();
    let (mut server, _) = existing().await?;
    server.ssh_user = "sokmo".into();
    assert!(fake.connect(&server).await.is_err());
    install_agent(&mut server).await?;
    assert!(fake.connect(&server).await?.agent());
    server.ssh_user = "root".into();
    assert!(fake.connect(&server).await.is_err());
    Ok(())
}

fn compatible(app: &Application) -> sokmo_engine::FakeRunner {
    let runner = support::FakeRemote::new().install(app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.17.0 protocol 1 configured"),
    );
    runner
}

#[laravel::test]
async fn interrupted_bootstrap_reuses_the_saved_key_and_resumes_after_install(app: Application) -> laravel::Result<()> {
    use app::models::AgentPhase;

    let first = support::FakeRemote::new().install(&app);
    first.on_key("provision.agent", FakeResponse::exit(255));
    let (server, _) = existing().await?;
    app.job(SwitchServerAgent::new(server.clone())).await.assert_succeeded();
    let mut stored = Server::find_or_fail(server.id).await?;
    assert_eq!(stored.agent_phase, Some(AgentPhase::KeyStored));
    assert_eq!(stored.ssh_user, "root");
    let public = ssh_keys::public_key(stored.agent_private_key.as_deref().unwrap())?;
    assert!(first.history()[0].script.contains(&public));

    let retry = support::FakeRemote::new().install(&app);
    retry.on_key("agent.version", FakeResponse::exit(255));
    update!(stored { switching_agent: true }).await?;
    app.job(SwitchServerAgent::new(stored)).await.assert_succeeded();
    assert!(retry.history()[0].script.contains(&public));
    let mut installed = Server::find_or_fail(server.id).await?;
    assert_eq!(installed.agent_phase, Some(AgentPhase::Bootstrapped));
    assert_eq!(installed.ssh_private_key, server.ssh_private_key);

    let last = compatible(&app);
    update!(installed { switching_agent: true }).await?;
    app.job(SwitchServerAgent::new(installed)).await.assert_succeeded();
    assert_eq!(last.keys(), ["agent.version", "site.apply", "agent.retire_key"]);
    assert_eq!(Server::find_or_fail(server.id).await?.ssh_user, "sokmo");
    Ok(())
}

#[laravel::test]
async fn a_lost_retirement_reply_resumes_through_the_verified_agent(app: Application) -> laravel::Result<()> {
    use app::models::AgentPhase;

    for retired in [true, false] {
        let first = compatible(&app);
        first.on_key("agent.retire_key", FakeResponse::exit(255).stderr("Disconnected"));
        let (server, _) = existing().await?;
        app.job(SwitchServerAgent::new(server.clone())).await.assert_succeeded();
        let mut saved = Server::find_or_fail(server.id).await?;
        assert_eq!(saved.agent_phase, Some(AgentPhase::Verified));
        assert_eq!(saved.ssh_user, "sokmo");
        assert!(saved.can_switch_agent() && !saved.switching_agent);
        assert_eq!(saved.ssh_private_key, server.ssh_private_key);
        let retry = compatible(&app);
        if retired {
            let blob = server
                .ssh_public_key
                .as_deref()
                .unwrap()
                .split_whitespace()
                .nth(1)
                .unwrap();
            retry.on_key("agent.retirement", FakeResponse::ok().stdout(format!("retired {blob}")));
            // No root credential can be used on this path.
            update!(saved {
                ssh_private_key: None::<String>
            })
            .await?;
        } else {
            retry.on_key("agent.retirement", FakeResponse::ok().stdout("pending"));
        }
        update!(saved { switching_agent: true }).await?;
        app.job(SwitchServerAgent::new(saved)).await.assert_succeeded();
        let finished = Server::find_or_fail(server.id).await?;
        assert!(finished.agent_phase.is_none() && finished.ssh_private_key.is_none());
        assert!(finished.agent_error.is_none());
        assert_eq!(retry.keys().contains(&"agent.retire_key".into()), !retired);
        assert_eq!(&retry.keys()[..2], ["agent.version", "agent.retirement"]);
    }
    Ok(())
}

#[laravel::test]
async fn a_setup_that_yielded_to_the_switch_is_queued_again(app: Application) -> laravel::Result<()> {
    let runner = compatible(&app);
    let (server, mut site) = existing().await?;
    update!(site {
        setup_status: SetupStatus::Pending
    })
    .await?;
    app.job(SetUpSite { site_id: site.id }).await.assert_succeeded();
    assert!(runner.keys().is_empty());

    let queue = laravel::queue::fake();
    app.job(SwitchServerAgent::new(server)).await.assert_succeeded();
    queue.assert_pushed_times::<SetUpSite>(1);
    queue.assert_pushed_where::<SetUpSite>(|job| job.site_id == site.id);
    app.job(SetUpSite { site_id: site.id }).await.assert_succeeded();
    assert_eq!(Site::find_or_fail(site.id).await?.setup_status, SetupStatus::Ok);
    assert!(site.databases().exists().await?);
    assert_eq!(runner.keys().last().unwrap(), "site.env");
    Ok(())
}

#[laravel::test]
async fn maintenance_requires_a_manager_and_an_agent(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (admin, team) = support::member(TeamRole::Admin).await?;
    let mut server = Server::factory().recycle(&team).create().await?;
    let url = format!("/servers/{}/maintenance", server.public_id);
    let on = [("operation", "enable_reboots")];
    app.post(url.clone()).form(on).await.assert_redirect_to("/login");
    let (other, _) = support::owner().await?;
    app.post(url.clone())
        .acting_as(&other)
        .form(on)
        .await
        .assert_not_found();
    let (deployer, other_team) = support::member(TeamRole::Deployer).await?;
    let other_server = Server::factory().recycle(&other_team).create().await?;
    app.post(format!("/servers/{}/maintenance", other_server.public_id))
        .acting_as(&deployer)
        .form(on)
        .await
        .assert_forbidden();
    app.post(url.clone())
        .acting_as(&admin)
        .form(on)
        .await
        .assert_invalid(&["operation"]);
    queue.assert_nothing_pushed();
    assert!(!Server::find_or_fail(server.id).await?.reboot_window);
    assert!(!Server::find_or_fail(other_server.id).await?.reboot_window);
    let keys = ssh_keys::generate("agent")?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: &keys.private_key,
        ssh_public_key: None::<String>,
        ssh_private_key: None::<String>
    })
    .await?;
    app.post(url.clone())
        .acting_as(&admin)
        .form([("operation", "invalid")])
        .await
        .assert_invalid(&["operation"]);
    let restart = [("operation", "restart_postgres")];
    app.post(url.clone())
        .acting_as(&admin)
        .form(restart)
        .await
        .assert_invalid(&["operation"]);
    assert!(runner.keys().is_empty());
    app.post(url.clone())
        .acting_as(&admin)
        .form(on)
        .await
        .assert_redirect_to(format!("/servers/{}/updates", server.public_id));
    assert!(Server::find_or_fail(server.id).await?.reboot_window);
    assert!(runner.history()[0].script.ends_with("reboot-window on"));
    app.assert_database_has(
        "audit_logs",
        json!({"action":"server.reboot_window","result":"succeeded","target":server.name}),
    )
    .await;
    update!(server {
        postgres_restart_pending: true
    })
    .await?;
    app.post(url.clone())
        .acting_as(&admin)
        .form(restart)
        .await
        .assert_redirect();
    assert!(!Server::find_or_fail(server.id).await?.postgres_restart_pending);
    assert!(runner.history()[1].script.ends_with("postgres restart"));
    app.assert_database_has(
        "audit_logs",
        json!({"action":"server.postgres_restart","result":"succeeded"}),
    )
    .await;
    runner.on_key("agent.reboot_window", FakeResponse::exit(1));
    app.post(url)
        .acting_as(&admin)
        .form([("operation", "disable_reboots")])
        .await
        .assert_invalid(&["operation"]);
    assert!(Server::find_or_fail(server.id).await?.reboot_window);
    app.assert_database_has("audit_logs", json!({"action":"server.reboot_window","result":"failed"}))
        .await;
    Ok(())
}

#[laravel::test]
async fn sites_sharing_a_login_receive_distinct_database_credentials(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (mut server, mut first) = existing().await?;
    install_agent(&mut server).await?;
    update!(first {
        user_name: Some("shop"),
        database_role: Some("shop")
    })
    .await?;
    let mut second = Site::factory()
        .for_(Site::server, &server)
        .state(|site, _| site.port(8102))
        .create()
        .await?;
    update!(second {
        team_id: first.team_id,
        project_id: first.project_id,
        user_name: Some("shop"),
        database_role: Some("shop_2"),
        shared_with: Some(first.public_id)
    })
    .await?;
    let mut passwords = Vec::new();
    for site in [&first, &second] {
        app.job(SetUpSite { site_id: site.id }).await.assert_succeeded();
        let saved = Site::find_or_fail(site.id).await?;
        assert_eq!(saved.setup_status, SetupStatus::Ok);
        let db = saved.databases().first_or_fail().await?;
        assert_eq!(db.name, site.database_name());
        assert_eq!(db.username, db.name);
        let history = runner.history();
        let apply = history.iter().rev().find(|c| c.key == "site.apply").or_abort(500)?;
        let spec: sokmo_engine::agent::SiteSpec = serde_json::from_slice(apply.stdin.as_ref().unwrap())?;
        assert_eq!(spec.slug, site.slug);
        assert_eq!(spec.target()?.base_dir, site.base_dir());
        assert_eq!(spec.share_with, site.shared_with.map(|id| id.to_string()));
        assert_eq!(spec.target()?.user, "shop");
        assert_eq!(spec.database_name(), db.name);
        let command = history.iter().rev().find(|c| c.key == "site.database").or_abort(500)?;
        let request: serde_json::Value = serde_json::from_slice(command.stdin.as_ref().unwrap())?;
        let password = request["password"].as_str().or_abort(500)?;
        let url = format!("postgres://{}:{password}@127.0.0.1:5432/{}", db.name, db.name);
        assert!(saved.environment.as_deref().or_abort(500)?.contains(&url));
        passwords.push(password.to_owned());
    }
    assert_ne!(passwords[0], passwords[1]);
    Ok(())
}

#[laravel::test]
async fn restarting_the_database_for_a_failed_site_retries_only_after_success(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (admin, team) = support::member(TeamRole::Admin).await?;
    let (other, _) = support::owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    let mut db = Server::factory()
        .recycle(&team)
        .create()
        .role(app::models::ServerRole::Database)
        .await?;
    let keys = ssh_keys::generate("agent")?;
    update!(db {
        ssh_user: "sokmo",
        agent_private_key: &keys.private_key,
        ssh_private_key: None::<String>,
        ssh_public_key: None::<String>,
        postgres_restart_pending: true
    })
    .await?;
    let url = format!("/servers/{}/maintenance", db.public_id);
    let path = format!("/sites/{}", site.public_id);
    let input = json!({"operation":"restart_postgres","retry_site":site.public_id});
    app.post(&url).await.assert_redirect_to("/login");
    for role in [TeamRole::Viewer, TeamRole::Deployer] {
        let member = app::models::User::factory()
            .recycle(&team)
            .with_role(role)
            .create()
            .await?;
        app.post(&url)
            .acting_as(&member)
            .json(input.clone())
            .await
            .assert_forbidden();
    }
    app.post(&url)
        .acting_as(&other)
        .json(input.clone())
        .await
        .assert_not_found();
    app.post(&url)
        .acting_as(&admin)
        .json(input.clone())
        .await
        .assert_not_found();

    update!(site {
        database: "server",
        database_server_id: Some(db.id),
        setup_status: SetupStatus::Failed,
        setup_error: "Unrelated failure"
    })
    .await?;
    app.post(&url)
        .acting_as(&admin)
        .json(input.clone())
        .await
        .assert_status(422)
        .assert_invalid(&["operation"]);
    assert!(runner.keys().is_empty());
    let error = format!(
        "Restart PostgreSQL on {} to bind its public address, then retry setup.",
        db.name
    );
    update!(site { setup_error: &error }).await?;
    app.get(&path)
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Sites/Show")
        .equals("database_host.id", db.public_id)
        .equals("database_host.restart_required", true);

    let first = std::sync::atomic::AtomicBool::new(true);
    runner.on(
        move |cmd| cmd.key == "agent.postgres_restart" && first.swap(false, std::sync::atomic::Ordering::Relaxed),
        FakeResponse::exit(1),
    );
    app.post(&url)
        .acting_as(&admin)
        .json(input.clone())
        .await
        .assert_status(422)
        .assert_invalid(&["operation"]);
    queue.assert_nothing_pushed();
    assert!(Server::find_or_fail(db.id).await?.postgres_restart_pending);
    app.assert_database_has(
        "audit_logs",
        json!({"action":"server.postgres_restart","result":"failed","target":db.name}),
    )
    .await;

    let tab = format!("{path}/database");
    app.post(&url)
        .acting_as(&admin)
        .from(&tab)
        .json(input.clone())
        .await
        .assert_redirect_to(&tab);
    queue.assert_pushed_times::<SetUpSite>(1);
    queue.assert_pushed_where::<SetUpSite>(|job| job.site_id == site.id);
    assert!(!Server::find_or_fail(db.id).await?.postgres_restart_pending);
    app.assert_database_has(
        "audit_logs",
        json!({"action":"server.postgres_restart","result":"succeeded","target":db.name}),
    )
    .await;
    app.assert_database_has(
        "audit_logs",
        json!({"action":"site.setup","target":site.domain,"result":"queued"}),
    )
    .await;
    app.post(&url)
        .acting_as(&admin)
        .json(input)
        .await
        .assert_status(422)
        .assert_invalid(&["operation"]);
    assert_eq!(runner.keys(), ["agent.postgres_restart", "agent.postgres_restart"]);
    Ok(())
}

#[laravel::test]
async fn deploys_wait_for_server_setup_and_switching_and_upkeep_skips_the_switch(
    app: Application,
) -> laravel::Result<()> {
    use app::actions::deployments::{Actor, SiteBusy, deploy};
    use app::jobs::ServerUpkeep;
    use app::models::{Release, ServerStatus, Trigger};

    let _queue = laravel::queue::fake();
    let remote = support::FakeRemote::new();
    let connections = remote.connections.clone();
    remote.install(&app);
    let (mut server, site) = existing().await?;
    let release = Release::factory().for_(Release::site, &site).create().await?;
    let start = || deploy(&site, &release, Trigger::Push, Actor::GitHub);
    assert!(start().await.is_err_and(|error| error.is::<SiteBusy>()));
    app.job(ServerUpkeep { server_id: server.id }).await.assert_succeeded();
    assert_eq!(connections.load(std::sync::atomic::Ordering::Relaxed), 0);

    update!(server {
        switching_agent: false,
        status: ServerStatus::Provisioning
    })
    .await?;
    assert!(start().await.is_err_and(|error| error.is::<SiteBusy>()));
    update!(server {
        status: ServerStatus::Ready
    })
    .await?;
    start().await?;
    Ok(())
}

#[laravel::test]
async fn an_agent_switch_cannot_overtake_an_environment_write(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (server, mut site) = existing().await?;
    update!(site {
        environment_pending_at: laravel::now(),
        environment_claimed: true
    })
    .await?;
    app.job(SwitchServerAgent::new(server.clone())).await.assert_succeeded();
    assert!(runner.keys().is_empty());
    let saved = Server::find_or_fail(server.id).await?;
    assert!(!saved.switching_agent);
    assert!(saved.agent_error.unwrap().contains("site changes"));
    Ok(())
}

/// A server can lose its new agent, and then the old one must get nothing of a PHP site.
#[laravel::test]
async fn php_sites_need_agent_0_13(app: Application) -> laravel::Result<()> {
    use app::jobs::RunDeployment;
    use app::models::{Deployment, DeploymentStatus, DeploymentStep, Runtime};

    let _queue = laravel::queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (mut site, _, deployment, _) = support::queued_deploy(&app).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    install_agent(&mut server).await?;
    assert!(server.required_agent().await? < (0, 13, 0));
    update!(site {
        runtime: Runtime::Php,
        php_version: "8.5"
    })
    .await?;
    assert_eq!(server.required_agent().await?, (0, 13, 0));

    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.12.0 protocol 1 configured"),
    );
    app.job(SetUpSite { site_id: site.id }).await;
    assert!(runner.keys().is_empty(), "{:?}", runner.keys());

    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await;
    let deployment = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    let steps = deployment.steps().order_by(DeploymentStep::position).get().await?;
    assert!(
        steps[0].output.contains("sokmo-agent 0.13.0 or later"),
        "{}",
        steps[0].output
    );

    update!(site {
        setup_status: SetupStatus::Ok,
        environment_id: laravel::str::uuid(),
        environment_pending_at: laravel::now(),
        environment_claimed: false,
        environment_restart: false,
    })
    .await?;
    app.job(support::environment_job(&site).await?).await;
    let error = Site::find_or_fail(site.id).await?.environment_error;
    assert!(
        error
            .as_deref()
            .is_some_and(|error| error.contains("sokmo-agent 0.13.0 or later")),
        "{error:?}"
    );
    assert!(
        runner.keys().iter().all(|key| key.starts_with("agent.")),
        "{:?}",
        runner.keys()
    );
    Ok(())
}

#[laravel::test]
async fn an_older_postgresql_needs_agent_0_15(_app: Application) -> laravel::Result<()> {
    use app::models::ServerRole;

    let mut server = Server::factory().create().await?;
    for (version, role, needs) in [
        (15, ServerRole::AppDatabase, true),
        (16, ServerRole::Database, true),
        (17, ServerRole::Database, false),
        // It has no database.
        (15, ServerRole::App, false),
    ] {
        update!(server {
            postgres_version: version,
            role
        })
        .await?;
        assert_eq!(
            server.required_agent().await? == (0, 15, 0),
            needs,
            "{version} {role:?}"
        );
    }
    Ok(())
}

/// It would refuse the whole site, and say only that a queue has a wrong name.
#[laravel::test]
async fn a_long_queue_name_needs_agent_0_17(app: Application) -> laravel::Result<()> {
    use app::actions::agent_updates::ready_for;
    use app::services::remote::Remote;

    let _queue = laravel::queue::fake();
    support::FakeRemote::new().install(&app);
    let (mut site, ..) = support::queued_deploy(&app).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    install_agent(&mut server).await?;
    let needs = "Queue names over 64 characters need sokmo-agent 0.17.0 or later. Check the server page and retry.";
    for (length, version, error) in [(64, "0.16.0", None), (65, "0.16.0", Some(needs)), (80, "0.17.0", None)] {
        update!(site {
            queues: vec!["q".repeat(length)]
        })
        .await?;
        let remote = support::FakeRemote::new();
        remote.runner().on_key(
            "agent.version",
            FakeResponse::ok().stdout(format!("sokmo-agent {version} protocol 1 configured")),
        );
        let connection = remote.connect(&server).await?;
        let ready = Box::pin(ready_for(&connection, &mut server, &site)).await;
        assert_eq!(ready.err().as_deref(), error, "{length} {version}");
    }
    Ok(())
}

/// A new server gets the agent before its first site, so nothing asked for the version that the site needs.
#[laravel::test]
async fn a_new_server_with_a_long_queue_name_gets_a_newer_agent_on_the_next_try(
    app: Application,
) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let old = FakeResponse::ok().stdout("sokmo-agent 0.16.0 protocol 1 configured");
    runner.on_key("agent.version", old);
    let (server, mut site) = existing().await?;
    update!(site {
        setup_status: SetupStatus::Pending,
        queues: vec!["q".repeat(70)]
    })
    .await?;
    assert_eq!(server.required_agent().await?, (0, 17, 0));
    app.job(SwitchServerAgent::new(server.clone())).await.assert_succeeded();
    let mut saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.ssh_user, "root");
    let error = saved.agent_error.clone().unwrap();
    assert!(error.contains("needs sokmo-agent 0.17.0 or later"), "{error}");
    assert_eq!(runner.keys(), ["provision.agent", "agent.version"]);

    let retry = compatible(&app);
    update!(saved { switching_agent: true }).await?;
    app.job(SwitchServerAgent::new(saved)).await.assert_succeeded();
    assert_eq!(retry.keys()[0], "provision.agent");
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.ssh_user, "sokmo");
    // Known from the first minute, not only from the first look.
    assert_eq!(saved.agent_version.as_deref(), Some("0.17.0"));
    Ok(())
}

/// An older agent must get nothing of the sites of a server with Nginx.
#[laravel::test]
async fn servers_with_nginx_need_agent_0_15(app: Application) -> laravel::Result<()> {
    use app::actions::agent_updates::ready_for;
    use app::models::WebServer;
    use app::services::remote::Remote;

    let _queue = laravel::queue::fake();
    support::FakeRemote::new().install(&app);
    let (site, ..) = support::queued_deploy(&app).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    install_agent(&mut server).await?;
    assert!(server.required_agent().await? < (0, 15, 0));
    update!(server {
        web_server: WebServer::Nginx
    })
    .await?;
    let mut server = Server::find_or_fail(server.id).await?;
    assert_eq!(server.web_server.engine()?, sokmo_engine::WebServer::Nginx);
    assert_eq!(server.required_agent().await?, (0, 15, 0));

    for (version, error) in [
        (
            "0.14.0",
            Some("Servers with Nginx need sokmo-agent 0.15.0 or later. Check the server page and retry."),
        ),
        ("0.15.0", None),
    ] {
        let remote = support::FakeRemote::new();
        let runner = remote.runner();
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout(format!("sokmo-agent {version} protocol 1 configured")),
        );
        let connection = remote.connect(&server).await?;
        let ready = Box::pin(ready_for(&connection, &mut server, &site)).await;
        assert_eq!(ready.err().as_deref(), error);
        assert!(
            runner.keys().iter().all(|key| key.starts_with("agent.")),
            "{:?}",
            runner.keys()
        );
    }
    Ok(())
}
