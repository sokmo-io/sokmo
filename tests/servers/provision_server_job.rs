use crate::support;

use app::jobs::{CollectServerMetrics, ProvisionServer};
use app::models::{AuditLog, ProvisionStep, Server, ServerRole, ServerStatus, StepStatus, TeamRole, User, WebServer};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use sokmo_engine::FakeResponse;

async fn new_server() -> laravel::Result<Server> {
    let mut server = Server::factory().provisioning(0).create().await?;
    update!(server {
        console_access: true,
        ssh_public_key: Some("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeKeyForTests sokmo@test"),
    })
    .await?;

    Ok(server)
}

async fn statuses(server: &Server) -> laravel::Result<Vec<StepStatus>> {
    ProvisionStep::query()
        .filter(ProvisionStep::server_id.eq(server.id))
        .order_by(ProvisionStep::position)
        .pluck(ProvisionStep::status)
        .await
}

#[laravel::test]
async fn provisioning_bootstraps_root_and_verifies_the_agent(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake().only::<CollectServerMetrics>();
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.7.1 protocol 1 configured"),
    );
    runner.on_key(
        "provision.postgresql",
        FakeResponse::ok()
            .stdout("[info] Installing postgresql-17")
            .stdout("[ok] PostgreSQL 17 ready"),
    );
    let server = new_server().await?;

    app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();

    assert_eq!(
        runner.keys(),
        [
            "provision.connect",
            "provision.packages",
            "provision.sokmo_user",
            "provision.ssh_keys_only",
            "provision.postgresql",
            "provision.firewall",
            "provision.caddy",
            "provision.agent",
            "agent.version",
            "agent.retire_key",
        ]
    );
    let history = runner.history();
    // Step 3 creates the sokmo account without any key: the agent key goes to a root-owned
    // file in step 8.
    assert!(!history[2].script.contains("SOKMO_PUBLIC_KEY"));
    assert!(!history[0].script.contains("sudo"));
    // Step 5 installs the version chosen for the server.
    assert!(
        history[4].script.contains("SOKMO_POSTGRES_VERSION=18 ")
            || history[4].script.contains("SOKMO_POSTGRES_VERSION='18'"),
        "{}",
        history[4].script.lines().next().unwrap_or_default()
    );

    let server = Server::find_or_fail(server.id).await?;
    assert_eq!(server.status, ServerStatus::Ready);
    queue.assert_pushed_where::<CollectServerMetrics>(|job| job.server.id == server.id);
    app::actions::metrics::collect_all().await?;
    queue.assert_pushed_times::<CollectServerMetrics>(1);
    assert_eq!(server.provision_step, 8);
    assert!(server.provision_started_at.is_none() && !server.maintenance_claimed);
    assert_eq!(server.ssh_user, "sokmo");
    assert!(server.agent_private_key.is_some());
    // The helper comes from apt.sokmo.io: the bootstrap carries Sokmo's APT key, not a binary.
    assert_eq!(history[7].stdin, None);
    assert!(
        history[7]
            .script
            .contains("SOKMO_APT_KEY='-----BEGIN PGP PUBLIC KEY BLOCK-----")
    );
    assert!(history[7].script.contains("8597670E85292A56A2DAFC9F4B466E8DF9B596A7"));
    assert_eq!(statuses(&server).await?, vec![StepStatus::Ok; 8]);
    let postgres = ProvisionStep::first_where(ProvisionStep::server_id.eq(server.id) & ProvisionStep::position.eq(5))
        .await?
        .or_abort(404)?;
    assert!(postgres.output.contains("[ok] PostgreSQL 17 ready"));
    assert_eq!(postgres.command, "bash ops/provision/05-postgresql.sh");
    assert!(postgres.started_at.is_some());
    app.assert_database_has(
        "audit_logs",
        json!({ "action": "server.provision", "result": "succeeded", "target": server.name }),
    )
    .await;
    let entry = AuditLog::first_where(AuditLog::action.eq("server.provision"))
        .await?
        .or_abort(404)?;
    assert_eq!(entry.meta.unwrap()["server_id"], server.id);

    Ok(())
}

#[laravel::test]
async fn split_roles_keep_eight_rows_and_enroll_the_agent(app: Application) -> laravel::Result<()> {
    for (role, skip) in [(ServerRole::App, 5), (ServerRole::Database, 7)] {
        let runner = support::FakeRemote::new().install(&app);
        let version = if role == ServerRole::App { "0.8.0" } else { "0.7.5" };
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout(format!("sokmo-agent {version} protocol 1 configured")),
        );
        let mut server = new_server().await?;
        update!(server {
            role,
            private_ip_address: Some(std::net::IpAddr::from([10, 0, 0, 3]))
        })
        .await?;
        app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();
        let mut expected = [StepStatus::Ok; 8];
        expected[skip - 1] = StepStatus::Skipped;
        assert_eq!(statuses(&server).await?, expected);
        let commands = runner.history();
        let agent = commands.iter().find(|c| c.key == "provision.agent").unwrap();
        assert!(
            agent
                .script
                .contains(&format!("SOKMO_SERVER_ROLE='{}'", role.provisioning()?.as_str()))
        );
        assert_eq!(
            commands.iter().any(|c| c.key == "provision.caddy"),
            role == ServerRole::App
        );
        let pg = commands.iter().find(|c| c.key == "provision.postgresql");
        if role == ServerRole::Database {
            assert!(pg.unwrap().script.contains("SOKMO_PRIVATE_IPV4='10.0.0.3'"));
        } else {
            assert!(pg.is_none());
        }
        assert_eq!(Server::find_or_fail(server.id).await?.provision_step, 8);
    }
    Ok(())
}

#[laravel::test]
async fn a_failed_step_stops_provisioning_and_a_retry_continues_there(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake().only::<CollectServerMetrics>();
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.7.1 protocol 1 configured"),
    );
    runner.on_key(
        "provision.postgresql",
        FakeResponse::exit(3).stderr("[err] the PGDG key fingerprint did not match"),
    );
    let server = new_server().await?;

    app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();

    let mut failed = Server::find_or_fail(server.id).await?;
    assert_eq!(failed.status, ServerStatus::Failed);
    queue.assert_not_pushed::<CollectServerMetrics>();
    assert_eq!(failed.provision_step, 4);
    assert!(
        failed
            .provision_error
            .as_deref()
            .unwrap_or_default()
            .contains("fingerprint did not match")
    );
    let mut expected = vec![StepStatus::Ok; 4];
    expected.extend([
        StepStatus::Failed,
        StepStatus::Pending,
        StepStatus::Pending,
        StepStatus::Pending,
    ]);
    assert_eq!(statuses(&failed).await?, expected);

    let retry = support::FakeRemote::new().install(&app);
    retry.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.7.1 protocol 1 configured"),
    );
    update!(failed {
        status: ServerStatus::Provisioning
    })
    .await?;
    app.job(ProvisionServer::new(failed)).await.assert_succeeded();

    assert_eq!(
        retry.keys(),
        [
            "provision.postgresql",
            "provision.firewall",
            "provision.caddy",
            "provision.agent",
            "agent.version",
            "agent.retire_key"
        ]
    );
    let ready = Server::find_or_fail(server.id).await?;
    assert_eq!(ready.status, ServerStatus::Ready);
    queue.assert_pushed_times::<CollectServerMetrics>(1);
    assert!(ready.provision_error.is_none());
    assert_eq!(statuses(&ready).await?, vec![StepStatus::Ok; 8]);

    Ok(())
}

#[laravel::test(app = support::unavailable_queue)]
async fn a_server_stays_ready_when_its_first_check_cannot_be_queued(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.23.0 protocol 1 configured"),
    );
    let server = new_server().await?;
    app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();
    let ready = Server::find_or_fail(server.id).await?;
    assert_eq!(ready.status, ServerStatus::Ready);
    assert!(ready.next_metrics_at.is_none());
    Ok(())
}

#[laravel::test]
async fn a_server_that_refuses_the_key_fails_at_connect(app: Application) -> laravel::Result<()> {
    support::FakeRemote::new()
        .refusing("Permission denied (publickey).")
        .install(&app);
    let server = new_server().await?;

    app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();

    let server = Server::find_or_fail(server.id).await?;
    assert_eq!(server.status, ServerStatus::Failed);
    assert_eq!(server.provision_step, 0);
    assert_eq!(statuses(&server).await?[0], StepStatus::Failed);

    Ok(())
}

#[laravel::test]
async fn owners_start_provisioning_from_the_server_page(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let mut server = Server::factory().provisioning(0).recycle(&team).create().await?;

    app.post(format!("/servers/{}/provision", server.public_id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_status(422)
        .assert_invalid_messages(&[("server", "SSH host key")]);
    queue.assert_nothing_pushed();
    update!(server {
        host_key: Some("pinned")
    })
    .await?;
    app.post(format!("/servers/{}/provision", server.public_id))
        .acting_as(&user)
        .await
        .assert_redirect_to(format!("/servers/{}", server.public_id));

    queue.assert_pushed_where::<ProvisionServer>(|job| job.queue() == "maintenance" && job.server.id == server.id);

    let entry = AuditLog::first_where(AuditLog::action.eq("server.provision"))
        .await?
        .or_abort(404)?;
    assert_eq!(entry.meta.unwrap()["server_id"], server.id);
    Ok(())
}

#[laravel::test]
async fn the_page_counts_the_time_of_the_running_step_only(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let server = Server::factory().provisioning(1).recycle(&team).create().await?;
    for (position, status) in [(1, StepStatus::Ok), (2, StepStatus::Running)] {
        create!(ProvisionStep {
            server_id: server.id,
            position,
            key: "packages",
            label: "Install base packages",
            command: "bash",
            status,
            output: "Get:1 curl\n",
            started_at: laravel::now(),
        })
        .await?;
    }

    app.get(format!("/servers/{}", server.public_id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .missing("steps.0.started_at")
        .has("steps.1.started_at")
        .equals("steps.1.output", "Get:1 curl\n");

    Ok(())
}

/// What a step printed can name programs, addresses and settings of the server.
#[laravel::test]
async fn only_who_manages_servers_reads_what_a_step_printed(app: Application) -> laravel::Result<()> {
    let (admin, team) = support::member(TeamRole::Admin).await?;
    let mut server = Server::factory().provisioning(1).recycle(&team).create().await?;
    create!(ProvisionStep {
        server_id: server.id,
        position: 1,
        key: "packages",
        label: "Install base packages",
        command: "bash",
        status: StepStatus::Failed,
        output: "a line of the server",
        started_at: laravel::now(),
    })
    .await?;
    update!(server {
        status: ServerStatus::Failed,
        provision_error: Some("a reason with a line of the server"),
    })
    .await?;
    let meta = json!({ "step": "packages", "reason": "a reason with a line of the server" });
    AuditLog::user(&admin, "server.provision", &server.name, "failed", Some(meta)).await?;
    let pages = [
        (format!("/servers/{}", server.public_id), "a line of the server"),
        ("/audit".to_owned(), "a reason with a line of the server"),
    ];
    for role in [TeamRole::Deployer, TeamRole::Viewer] {
        let member = User::factory().recycle(&team).with_role(role).create().await?;
        for (page, line) in &pages {
            app.get(page).acting_as(&admin).await.assert_ok().assert_see(line);
            app.get(page).acting_as(&member).await.assert_ok().assert_dont_see(line);
        }
        app.get(&pages[0].0)
            .acting_as(&member)
            .await
            .assert_inertia()
            .equals("steps.0.label", "Install base packages")
            .equals("steps.0.status", "failed")
            .missing("steps.0.output")
            .equals("server.provision_error", "An owner or admin can see why.");
    }
    Ok(())
}

#[laravel::test]
async fn a_setup_that_waits_for_its_turn_is_not_called_running(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let mut server = Server::factory().provisioning(0).recycle(&team).create().await?;
    let path = format!("/servers/{}", server.public_id);

    app.get(path.clone())
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.setup_waits", true)
        .equals("steps.0.status", "pending");

    update!(server {
        maintenance_claimed: true
    })
    .await?;
    app.get(path.clone())
        .acting_as(&user)
        .await
        .assert_inertia()
        .missing("server.setup_waits")
        .equals("steps.0.status", "running");

    create!(ProvisionStep {
        server_id: server.id,
        position: 1_i16,
        key: "connect",
        label: "Connect to the server",
        command: "bash",
        status: StepStatus::Failed,
        output: "",
        started_at: laravel::now(),
    })
    .await?;
    update!(server {
        maintenance_claimed: false
    })
    .await?;
    app.get(path)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("steps.0.status", "pending");

    Ok(())
}

fn with_panel_ip(value: &'static str) -> laravel::foundation::ApplicationBuilder {
    app::testing::configure().with_env("SOKMO_PANEL_IP", value)
}

fn panel_ip_set() -> Application {
    with_panel_ip("198.51.100.7, 2001:db8::/64").create()
}

fn email_for_caddy() -> Application {
    app::testing::configure()
        .with_env("SOKMO_ACME_EMAIL", "ops=cert@example.com")
        .create()
}

fn panel_ip_invalid() -> Application {
    with_panel_ip("panel.example.com").create()
}

#[laravel::test(app = panel_ip_set)]
async fn the_panel_ip_reaches_the_firewall_step(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.7.1 protocol 1 configured"),
    );
    let server = new_server().await?;

    app.job(ProvisionServer::new(server)).await.assert_succeeded();

    let firewall = runner
        .history()
        .into_iter()
        .find(|command| command.key == "provision.firewall")
        .expect("the firewall step ran");
    let (assignments, _) = firewall.script.split_once(" bash -c ").expect("a provision step");
    assert!(assignments.contains(" SOKMO_PANEL_IP='198.51.100.7, 2001:db8::/64' "));

    Ok(())
}

#[laravel::test]
async fn without_a_panel_ip_the_variable_is_not_sent(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.7.1 protocol 1 configured"),
    );
    let server = new_server().await?;

    app.job(ProvisionServer::new(server)).await.assert_succeeded();

    // The variables come before `bash -c`; the scripts themselves mention the name.
    for command in runner.history().into_iter().take(8) {
        let (assignments, _) = command.script.split_once(" bash -c ").expect("a provision step");
        assert!(!assignments.contains("SOKMO_PANEL_IP"));
    }

    Ok(())
}

#[laravel::test(app = email_for_caddy)]
async fn an_email_address_that_nginx_cannot_take_stops_before_any_step(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let mut server = new_server().await?;
    update!(server {
        web_server: WebServer::Nginx
    })
    .await?;

    app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();

    assert!(runner.keys().is_empty());
    let server = Server::find_or_fail(server.id).await?;
    assert_eq!(server.status, ServerStatus::Failed);
    assert_eq!(
        server.provision_error.as_deref(),
        Some("With Nginx, SOKMO_ACME_EMAIL cannot have = or # in it: ops=cert@example.com")
    );

    Ok(())
}

#[laravel::test(app = panel_ip_invalid)]
async fn a_panel_ip_that_is_not_an_address_stops_before_any_step(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.7.1 protocol 1 configured"),
    );
    let server = new_server().await?;

    app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();

    assert!(runner.keys().is_empty());
    let server = Server::find_or_fail(server.id).await?;
    assert_eq!(server.status, ServerStatus::Failed);
    assert!(
        server
            .provision_error
            .as_deref()
            .unwrap_or_default()
            .contains("SOKMO_PANEL_IP must be IP addresses or networks")
    );

    Ok(())
}

#[laravel::test]
async fn incompatible_helper_keeps_the_bootstrap_identity(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.2.0 protocol 2"),
    );
    let server = new_server().await?;
    app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();
    let failed = Server::find_or_fail(server.id).await?;
    assert_eq!(failed.status, ServerStatus::Failed);
    assert_eq!(failed.ssh_user, "root");
    assert_eq!(failed.provision_step, 7);
    assert_eq!(statuses(&failed).await?[7], StepStatus::Failed);
    let error = failed.provision_error.unwrap();
    assert!(error.contains("is newer than this Sokmo. Update Sokmo"), "{error}");
    assert_eq!(runner.keys().last().unwrap(), "agent.version");
    Ok(())
}

#[laravel::test]
async fn retry_finishes_provisioning_with_only_the_enrolled_agent(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let queue = laravel::queue::fake();
    for status in [ServerStatus::Failed, ServerStatus::Provisioning] {
        let mut server = Server::factory().recycle(&team).provisioning(7).create().await?;
        let key = app::services::ssh_keys::generate("agent@test")?;
        update!(server {
            status,
            host_key: Some("pinned"),
            ssh_user: "sokmo",
            ssh_private_key: None::<String>,
            ssh_public_key: None::<String>,
            agent_private_key: key.private_key,
        })
        .await?;
        app.post(format!("/servers/{}/provision", server.public_id))
            .acting_as(&owner)
            .await
            .assert_redirect_to(format!("/servers/{}", server.public_id));
        queue.assert_pushed_where::<ProvisionServer>(|job| job.queue() == "maintenance" && job.server.id == server.id);
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.7.1 protocol 1 configured"),
        );
        app.job(ProvisionServer::new(Server::find_or_fail(server.id).await?))
            .await
            .assert_succeeded();
        let ready = Server::find_or_fail(server.id).await?;
        assert_eq!(ready.status, ServerStatus::Ready);
        assert_eq!(ready.provision_step, 8);
        assert_eq!(statuses(&ready).await?, vec![StepStatus::Ok; 8]);
        assert_eq!(runner.keys(), ["agent.version"]);
    }
    Ok(())
}

#[laravel::test]
async fn the_panel_key_is_not_an_owner_key_even_on_retry(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).provisioning(3).create().await?;
    let key = server.ssh_public_key.as_deref().unwrap();
    let fingerprint = app::services::ssh_keys::fingerprint(key).unwrap();
    laravel::model::create!(app::models::SshKey {
        user_id: owner.id,
        name: "Copied",
        public_key: key,
        fingerprint: &fingerprint
    })
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "provision.connect",
        FakeResponse::ok().stdout(format!("sokmo:root-key {fingerprint}")),
    );
    app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();
    assert_eq!(runner.keys(), ["provision.connect"]);
    let mut stopped = Server::find_or_fail(server.id).await?;
    assert!(stopped.provision_error.as_deref().unwrap().contains("console access"));
    let key = app::services::ssh_keys::generate("owner")?.public_key;
    let fingerprint = app::services::ssh_keys::fingerprint(&key).unwrap();
    laravel::model::create!(app::models::SshKey {
        user_id: owner.id,
        name: "Personal",
        public_key: key,
        fingerprint: &fingerprint
    })
    .await?;
    let retry = support::FakeRemote::new().install(&app);
    retry.on_key(
        "provision.connect",
        FakeResponse::ok()
            .stdout(format!("sokmo:root-key {fingerprint}"))
            .stdout(format!("sokmo:signed-in {fingerprint}")),
    );
    retry.on_key("provision.ssh_keys_only", FakeResponse::exit(2));
    update!(stopped {
        status: ServerStatus::Provisioning
    })
    .await?;
    app.job(ProvisionServer::new(stopped)).await.assert_succeeded();
    assert_eq!(retry.keys(), ["provision.connect", "provision.ssh_keys_only"]);
    Ok(())
}

#[path = "../../database/migrations/2026_12_22_000130_move_waiting_server_jobs.rs"]
mod move_server_jobs;

#[laravel::test(app = support::database_queue)]
async fn an_upgrade_moves_only_waiting_server_jobs_and_keeps_their_payloads(_app: Application) -> laravel::Result<()> {
    use app::jobs::{CheckSites, ServerUpkeep, SwitchServerAgent};
    use laravel::db;

    let server = new_server().await?;
    ProvisionServer::new(server.clone()).dispatch().on_queue("high").await?;
    SwitchServerAgent::new(server.clone())
        .dispatch()
        .on_queue("high")
        .await?;
    ServerUpkeep { server_id: server.id }
        .dispatch()
        .on_queue("background")
        .await?;
    CheckSites.dispatch().await?;
    ProvisionServer::new(new_server().await?)
        .dispatch()
        .on_queue("high")
        .await?;
    db::query!("UPDATE jobs SET reserved_at = NOW(), attempts = 1 WHERE id = (SELECT MAX(id) FROM jobs)")
        .update()
        .await?;
    let jobs = db::table("jobs").order_by("id");
    let payloads: Vec<String> = jobs.pluck("payload").await?;

    db::transaction(async |tx| move_server_jobs::migrate(tx).await).await?;

    assert_eq!(
        jobs.pluck::<String>("queue").await?,
        ["maintenance", "maintenance", "maintenance", "background", "high"]
    );
    assert_eq!(jobs.pluck::<String>("payload").await?, payloads);
    Ok(())
}
