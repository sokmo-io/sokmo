use crate::support;
use app::actions::{after_restore, local_server, recovery};
use app::jobs::{CollectServerMetrics, ProvisionServer, SetUpSite};
use app::models::{
    AgentPhase, ConnectToken, Project, Server, ServerRole, ServerStatus, SetupStatus, Site, TeamRole, User, WebServer,
};
use app::services::local_server::{LocalServer, State};
use app::services::{remote, ssh_keys};
use laravel::model::update;
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use sokmo_engine::FakeResponse;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixListener;

#[tokio::test]
async fn reports_are_bounded_and_a_restart_interrupts_a_run() -> laravel::Result<()> {
    let dir = tempfile::tempdir_in(".")?;
    let local = LocalServer::in_directory(dir.path().to_owned());
    let path = dir.path().join("status.json");
    assert_eq!(local.report().await.state, State::Unknown);
    std::fs::write(dir.path().join("boot_id"), "now\n")?;
    let host = ssh_keys::generate("root@example.com")?.public_key;
    std::fs::write(dir.path().join("host.pub"), &host)?;
    assert_eq!(
        local.host_key().await.as_deref(),
        host.strip_suffix(" root@example.com")
    );
    let mut report = json!({"version":1,"state":"running","web_server":"nginx","memory_mib":1900,
        "address":"203.0.113.7","boot_id":"then","step":"08-agent","key":"SHA256:example"});
    std::fs::write(&path, report.to_string())?;
    assert_eq!(local.report().await.state, State::Failed);
    report["boot_id"] = json!("now");
    std::fs::write(&path, report.to_string())?;
    assert_eq!(local.report().await.state, State::Running);
    for bad in [
        format!("{report}{}", " ".repeat(65536)),
        "{".into(),
        report.to_string().replace("running", "future"),
        report.to_string().replace("\"version\":1", "\"version\":2"),
    ] {
        std::fs::write(&path, bad)?;
        assert_eq!(local.report().await.state, State::Unknown);
    }
    Ok(())
}

#[tokio::test]
async fn the_service_memory_and_address_are_checked_together() -> laravel::Result<()> {
    let dir = tempfile::tempdir_in(".")?;
    let local = LocalServer::in_directory(dir.path().to_owned());
    let mut facts = json!({"version":1, "state":"ready", "boot_id":"now", "web_server":"caddy",
        "address":"2001:db8::1", "memory_mib":900});
    let write = |facts: &Value| std::fs::write(dir.path().join("status.json"), facts.to_string());
    write(&facts)?;
    let check = || async { local_server::first(&local, &local.report().await) };
    assert!(check().await.unwrap_err().contains("service"));
    std::fs::write(dir.path().join("socket"), "")?;
    assert_eq!(check().await.unwrap().to_string(), "2001:db8::1");
    facts["memory_mib"] = json!(899);
    write(&facts)?;
    assert!(check().await.unwrap_err().contains("less than 1 GB"));
    facts["memory_mib"] = json!(900);
    for address in [
        Value::Null,
        json!("0.0.0.0"),
        json!("127.0.0.1"),
        json!("::"),
        json!("::ffff:127.0.0.1"),
    ] {
        facts["address"] = address;
        write(&facts)?;
        assert!(check().await.unwrap_err().contains("address"));
    }
    Ok(())
}

struct Machine {
    dir: tempfile::TempDir,
    socket: UnixListener,
    host: String,
}

impl Machine {
    fn new() -> laravel::Result<Self> {
        let dir = tempfile::tempdir_in(".")?;
        let socket = UnixListener::bind(dir.path().join("socket"))?;
        let host = ssh_keys::generate("")?.public_key.trim().to_owned();
        std::fs::write(dir.path().join("host.pub"), format!("{host} root@example.com\n"))?;
        std::fs::write(dir.path().join("hostname"), "web-1\n")?;
        std::fs::write(dir.path().join("boot_id"), "now\n")?;
        let machine = Self { dir, socket, host };
        machine.write(json!({"state":"ready"}))?;
        Ok(machine)
    }

    fn local(&self) -> LocalServer {
        LocalServer::in_directory(self.dir.path().to_owned())
    }

    fn write(&self, changes: Value) -> laravel::Result<()> {
        let mut report = json!({"version":1, "web_server":"nginx", "memory_mib":1900, "boot_id":"now",
            "address":"203.0.113.7"});
        report
            .as_object_mut()
            .unwrap()
            .extend(changes.as_object().unwrap().clone());
        std::fs::write(self.dir.path().join("status.json"), report.to_string())?;
        Ok(())
    }

    async fn answer(&self, reply: &str, state: &str) -> laravel::Result<String> {
        let (mut stream, _) = self.socket.accept().await?;
        let mut line = String::new();
        stream.read_to_string(&mut line).await?;
        let key = line.strip_suffix('\n').unwrap();
        assert_eq!(key.lines().count(), 1);
        self.write(
            json!({"state":state, "address":"203.0.113.8", "key":ssh_keys::fingerprint(key), "host_key":self.host,
            "port":2222, "reason":if state == "failed" {Some("interrupted")} else {None}}),
        )?;
        stream.write_all(reply.as_bytes()).await?;
        Ok(key.to_owned())
    }

    async fn start(&self, app: &Application) -> laravel::Result<(User, Server)> {
        app.swap(self.local());
        let (owner, _) = support::owner().await?;
        app.post("/servers/local").acting_as(&owner).await.assert_redirect();
        let server = Server::query().first_or_fail().await?;
        Ok((owner, server))
    }

    async fn run(&self, app: &Application, server: &Server, reply: &str, state: &str) -> laravel::Result<Server> {
        let job = ProvisionServer::new(server.clone());
        let (ran, request) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            tokio::join!(app.job(job), self.answer(reply, state))
        })
        .await?;
        ran.assert_succeeded();
        let saved = Server::find_or_fail(server.id).await?;
        let public = ssh_keys::public_key(remote::private_key(server)?)?;
        assert_eq!(request?, public);
        assert!(public.ends_with(&format!(" sokmo@{}", server.public_id)));
        assert_eq!(server.agent_key(), saved.agent_key());
        Ok(saved)
    }
}

#[tokio::test]
async fn only_the_public_line_crosses_the_socket_and_refusals_explain_the_next_step() -> laravel::Result<()> {
    let machine = Machine::new()?;
    let public = ssh_keys::generate(&format!("sokmo@{}", laravel::str::uuid()))?.public_key;
    let local = machine.local();
    for (reply, reason) in [
        ("refused busy\n", "Wait"),
        ("refused key\n", "key"),
        ("refused setup\n", "installation"),
        ("refused format\n", "Update"),
        ("", "answer"),
        ("unknown\n", "answer"),
    ] {
        let (result, sent) = tokio::join!(local.install(&public), machine.answer(reply, "done"));
        assert_eq!(sent?, public);
        assert!(result.unwrap_err().contains(reason));
    }
    let (result, _) = tokio::join!(local.install(&public), machine.answer("done\n", "done"));
    let found = result.unwrap();
    assert_eq!((found.port, found.host), (2222, machine.host));
    Ok(())
}

/// The service is busy with the run of a worker that was stopped.
#[tokio::test]
async fn a_run_that_still_goes_is_followed_to_its_end() -> laravel::Result<()> {
    let machine = Machine::new()?;
    let public = ssh_keys::generate(&format!("sokmo@{}", laravel::str::uuid()))?.public_key;
    let key = ssh_keys::fingerprint(&public);
    machine.write(json!({"state":"running", "key":key}))?;
    let local = machine.local();
    let ends = async {
        machine.answer("refused busy\n", "running").await?;
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        machine.write(json!({"state":"done", "key":key, "host_key":machine.host, "port":2222}))
    };
    let follow = tokio::time::timeout(std::time::Duration::from_secs(5), local.install(&public));
    let (result, written) = tokio::join!(follow, ends);
    written?;
    assert_eq!(result?.unwrap().port, 2222);
    Ok(())
}

#[laravel::test]
async fn only_the_first_teams_owner_can_start(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (admin, _) = support::member(TeamRole::Admin).await?;
    let (other, _) = support::owner().await?;
    app.post("/servers/local").await.assert_redirect();
    for user in [&admin, &other] {
        app.post("/servers/local").acting_as(user).await.assert_forbidden();
        for path in ["/sites/create", "/servers/create"] {
            app.get(path)
                .acting_as(user)
                .await
                .assert_inertia()
                .missing("local_server");
        }
    }
    assert_eq!(Server::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn refused_before_saving_anything(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, _) = support::owner().await?;
    let machine = Machine::new()?;
    let absent = tempfile::tempdir_in(".")?;
    app.swap(LocalServer::in_directory(absent.path().to_owned()));
    for (changes, reason) in [
        (json!({"state":"ready"}), "service"),
        (json!({"state":"ready","memory_mib":899}), "less than 1 GB"),
        (json!({"state":"ready","address":null}), "address"),
    ] {
        machine.write(changes)?;
        let reply = app.post("/servers/local").acting_as(&owner).json(json!({})).await;
        reply.assert_status(422).assert_invalid(&["server"]);
        assert!(reply.text().contains(reason));
        app.swap(machine.local());
    }
    // The agent of an earlier copy of the panel, or of another one.
    machine.write(json!({"state":"done"}))?;
    std::fs::write(machine.dir.path().join("agent.pub"), "restrict ssh-ed25519 other\n")?;
    let reply = app.post("/servers/local").acting_as(&owner).json(json!({})).await;
    reply.assert_invalid(&["server"]);
    assert!(reply.text().contains("already has a Sokmo agent"));
    assert_eq!(Server::query().count().await?, 0);
    queue.assert_not_pushed::<ProvisionServer>();
    Ok(())
}

#[laravel::test]
async fn the_first_site_offers_the_same_machine_as_add_server(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let machine = Machine::new()?;
    app.swap(machine.local());
    for path in ["/sites/create", "/servers/create"] {
        app.get(path)
            .acting_as(&owner)
            .await
            .assert_inertia()
            .equals("local_server.state", "ready")
            .equals("local_server.memory_mib", 1900)
            .equals("local_server.web_server", "nginx");
    }
    let adding = || async { app.get("/servers/create").acting_as(&owner).await };
    adding().await.assert_inertia().equals("first_server", true);
    app.get("/")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("first_run.steps.1.key", "server")
        .equals("first_run.steps.1.href", "/sites/create");

    // A server that is sold with 1 GB is enough.
    machine.write(json!({"state":"ready","memory_mib":961}))?;
    app.get("/sites/create")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("local_server.refusal", Value::Null)
        .equals("first_run.steps.1.href", "/sites/create");

    machine.write(json!({"state":"ready","memory_mib":899}))?;
    app.get("/sites/create")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .has("local_server.refusal")
        .equals("first_run.steps.1.href", "/servers/create");

    // Somebody with a server answered the question already, and finds this one above the form.
    Server::factory().recycle(&team).create().await?;
    adding()
        .await
        .assert_inertia()
        .has("local_server")
        .missing("first_server");
    Ok(())
}

#[laravel::test]
async fn a_start_goes_on_where_the_person_came_from(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, _) = support::owner().await?;
    let machine = Machine::new()?;
    app.swap(machine.local());
    for (from, next, to) in [
        (
            "/sites/create?project=shop",
            json!({"next":"here"}),
            Some("/sites/create?project=shop"),
        ),
        ("/servers/create", json!({"next":"site"}), Some("/sites/create")),
        (
            "/servers/create?project=8b1f0c52-6a3e-4d43-9a55-0c6b2f7d1e90",
            json!({"next":"site", "project":"8b1f0c52-6a3e-4d43-9a55-0c6b2f7d1e90"}),
            Some("/sites/create?project=8b1f0c52-6a3e-4d43-9a55-0c6b2f7d1e90"),
        ),
        ("/servers/create", json!({}), None),
    ] {
        let reply = app.post("/servers/local").acting_as(&owner).from(from).json(next).await;
        let server = Server::first_where(Server::runs_panel.eq(true)).await?.unwrap();
        reply.assert_redirect_to(to.map_or_else(|| format!("/servers/{}", server.public_id), str::to_owned));
        laravel::db::query!("delete from servers").update().await?;
    }
    Ok(())
}

fn container() -> Application {
    app::testing::configure().with_env("SOKMO_DOCKER", "true").create()
}

#[laravel::test(app = container)]
async fn a_panel_in_a_container_does_not_offer_its_own_machine(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    let machine = Machine::new()?;
    app.swap(machine.local());
    for path in ["/sites/create", "/servers/create"] {
        app.get(path)
            .acting_as(&owner)
            .await
            .assert_inertia()
            .missing("local_server");
    }
    Ok(())
}

#[laravel::test]
async fn the_page_of_a_new_site_keeps_its_address_and_shows_the_setup(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let machine = Machine::new()?;
    app.swap(machine.local());
    let page = "/sites/create?domain=shop.example.com";
    app.post("/servers/local")
        .acting_as(&owner)
        .from(page)
        .form([("next", "here")])
        .await
        .assert_redirect_to(page);

    // A server that only keeps databases cannot have the site.
    Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::Database)
        .await?;
    app.get(page)
        .acting_as(&owner)
        .await
        .assert_inertia()
        .has("servers.0.local_setup");
    Ok(())
}

#[laravel::test]
async fn two_presses_make_one_server_and_one_job(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let machine = Machine::new()?;
    app.swap(machine.local());
    app.get("/servers/create")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("local_server.state", "ready");
    let press = || async { app.post("/servers/local").acting_as(&owner).await };
    let (one, two) = tokio::join!(press(), press());
    assert_eq!(one.header("location"), two.header("location"));
    assert_eq!(Server::query().count().await?, 1);
    queue.assert_pushed_times::<ProvisionServer>(1);
    let server = Server::query().first_or_fail().await?;
    assert!(server.runs_panel);
    one.assert_redirect_to(format!("/servers/{}", server.public_id));
    app.get("/sites/create")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .missing("local_server")
        .equals("first_run.steps.1.runs_panel", true)
        .equals("servers.0.local_setup.steps.0.label", "Check this server")
        .equals("servers.0.local_setup.steps.1.label", "Install the agent")
        .equals("servers.0.local_setup.steps.2.label", "Sign in");
    app.get("/servers")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("servers.0.runs_panel", true);
    assert_eq!(server.team_id, team.id);
    assert_eq!(server.project_id, Project::resolve(team.id, None).await?.id);
    assert_eq!(server.name, "web-1");
    assert_eq!(server.ip_address.to_string(), "203.0.113.7");
    assert_eq!(server.role, ServerRole::AppDatabase);
    assert_eq!(server.web_server, WebServer::Nginx);
    let (major,): (i32,) = laravel::db::query!("SELECT current_setting('server_version_num')::int / 10000")
        .select_one_as()
        .await?
        .unwrap();
    assert_eq!(i32::from(server.postgres_version), major);
    assert_eq!(server.agent_phase, Some(AgentPhase::KeyStored));
    assert_eq!(
        server.host_key.as_ref(),
        Some(&machine.host),
        "a copy restored here knows it"
    );
    assert!(server.agent_key().is_some());
    let (encrypted,): (String,) = laravel::db::query!("SELECT agent_private_key FROM servers WHERE runs_panel")
        .select_one_as()
        .await?
        .unwrap();
    assert!(laravel::crypt::decrypt_string(&encrypted)? == remote::private_key(&server)?);
    assert!(server.ssh_private_key.is_none() && server.ssh_public_key.is_none());
    assert!(ConnectToken::for_server(server.id).await?.is_none());
    app.assert_database_has("audit_logs", json!({"action":"server.create","target":"web-1"}))
        .await;
    app.get(format!("/servers/{}", server.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("server.runs_panel", true)
        .equals("steps.0.label", "Check this server")
        .equals("steps.1.label", "Install the agent")
        .equals("steps.2.label", "Sign in");
    Ok(())
}

async fn retry(app: &Application, owner: &User, server: &Server) -> laravel::Result<Server> {
    app.post(format!("/servers/{}/provision", server.public_id))
        .acting_as(owner)
        .from("/sites/create")
        .json(json!({}))
        .await
        .assert_redirect_to("/sites/create");
    let current = Server::find_or_fail(server.id).await?;
    assert_eq!(current.status, ServerStatus::Provisioning);
    assert_eq!(current.agent_key(), server.agent_key());
    Ok(current)
}

#[laravel::test]
async fn silence_and_failure_retry_the_saved_key_then_sign_in_and_start_waiting_sites(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let machine = Machine::new()?;
    let (owner, mut server) = machine.start(&app).await?;
    let mut remote = support::FakeRemote::new();
    let sign_in = remote.pause("agent.version");
    let asked = remote.asked.clone();
    let runner = remote.install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.23.0 protocol 1 configured"),
    );
    for (answer, state, reason) in [("", "done", "answer"), ("accepted\n", "failed", "interrupted")] {
        server = machine.run(&app, &server, answer, state).await?;
        assert_eq!(server.status, ServerStatus::Failed);
        queue.assert_not_pushed::<CollectServerMetrics>();
        assert!(server.provision_error.as_ref().unwrap().contains(reason));
        app.get("/sites/create")
            .acting_as(&owner)
            .await
            .assert_inertia()
            .equals("servers.0.local_setup.error", server.provision_error.clone().unwrap())
            .equals("servers.0.local_setup.steps.1.status", "failed");
        assert!(runner.keys().is_empty());
        assert_eq!(server.ssh_port, 22);
        server = retry(&app, &owner, &server).await?;
    }
    let team = app::models::Team::find_or_fail(server.team_id).await?;
    let site = Site::factory()
        .recycle(&server)
        .recycle(&team)
        .create()
        .setup_status(SetupStatus::Pending)
        .await?;
    let inspect = async {
        tokio::time::timeout(std::time::Duration::from_secs(10), sign_in.started.notified()).await?;
        let saved = Server::find_or_fail(server.id).await?;
        assert_eq!(saved.ssh_port, 2222);
        assert_eq!(saved.host_key.as_ref(), Some(&machine.host));
        assert_eq!(saved.ssh_user, "sokmo");
        sign_in.resume.notify_one();
        Ok::<_, laravel::Error>(())
    };
    let (done, inspected) = tokio::join!(machine.run(&app, &server, "done\n", "done"), inspect);
    inspected?;
    let done = done?;
    assert_eq!(
        asked.lock().unwrap().as_slice(),
        &[("127.0.0.1".to_owned(), 2222, Some(machine.host.clone()))]
    );
    assert_eq!(runner.keys(), ["agent.version"]);
    assert_eq!(done.status, ServerStatus::Ready);
    queue.assert_pushed_where::<CollectServerMetrics>(|job| job.server.id == done.id);
    assert_eq!(done.ssh_user, "sokmo");
    assert_eq!(done.ssh_port, 2222);
    app.get("/sites/create")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .missing("local_server")
        .missing("servers.0.local_setup");
    assert_eq!(done.provision_step, 3);
    assert_eq!(done.provision_steps().count().await?, 3);
    assert_eq!(done.ip_address.to_string(), "203.0.113.8", "the address of today");
    assert_eq!(done.host_key.as_ref(), Some(&machine.host));
    assert_eq!(done.host_key_fingerprint, ssh_keys::fingerprint(&machine.host));
    assert!(done.agent_phase.is_none());
    assert_eq!(done.agent_version.as_deref(), Some("0.23.0"));
    queue.assert_pushed_where::<SetUpSite>(|job| job.site_id == site.id);
    Ok(())
}

#[laravel::test]
async fn an_old_agent_and_a_lost_worker_leave_the_same_retry(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let machine = Machine::new()?;
    let (owner, mut server) = machine.start(&app).await?;
    update!(server {
        maintenance_claimed: true
    })
    .await?;
    app.travel((recovery::PROVISION_LOST_AFTER_MINUTES + 1).minutes());
    assert_eq!(recovery::recover_lost_runs().await?.provisions, 1);
    let failed = Server::find_or_fail(server.id).await?;
    assert_eq!(failed.status, ServerStatus::Failed);
    assert_eq!(failed.agent_key(), server.agent_key());
    let team = app::models::Team::find_or_fail(server.team_id).await?;
    let admin = User::factory()
        .recycle(&team)
        .with_role(TeamRole::Admin)
        .create()
        .await?;
    app.post(format!("/servers/{}/provision", server.public_id))
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_forbidden();
    let again = retry(&app, &owner, &failed).await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.22.0 protocol 1 configured"),
    );
    let stopped = machine.run(&app, &again, "accepted\n", "done").await?;
    assert_eq!(stopped.status, ServerStatus::Failed);
    assert!(stopped.provision_error.unwrap().contains("0.23.0"));
    assert_eq!(runner.keys(), ["agent.version"]);
    Ok(())
}

#[laravel::test]
async fn only_a_matching_host_key_keeps_loopback_after_restore(app: Application) -> laravel::Result<()> {
    let machine = Machine::new()?;
    app.swap(machine.local());
    let server = Server::factory()
        .create()
        .runs_panel(true)
        .allow_new_sites(false)
        .host_key(Some(machine.host.clone()))
        .await?;
    // A damaged key of this one server does not stop the restore.
    laravel::db::query!("UPDATE servers SET agent_private_key = 'damaged'")
        .update()
        .await?;
    after_restore::close_unfinished().await?;
    let (kept,): (bool,) = laravel::db::query!("SELECT runs_panel FROM servers")
        .select_one_as()
        .await?
        .unwrap();
    assert!(kept);
    laravel::db::query!("UPDATE servers SET agent_private_key = NULL")
        .update()
        .await?;
    std::fs::write(
        machine.dir.path().join("host.pub"),
        ssh_keys::generate("other")?.public_key,
    )?;
    after_restore::close_unfinished().await?;
    let restored = Server::find_or_fail(server.id).await?;
    assert!(!restored.runs_panel);
    assert!(restored.allow_new_sites);
    assert_eq!(restored.ssh_address(), server.ip_address);
    Ok(())
}

#[laravel::test]
async fn a_panel_machine_cannot_use_root_setup(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let machine = Machine::new()?;
    let (owner, mut server) = machine.start(&app).await?;
    let path = format!("/servers/{}", server.public_id);
    app.post(format!("{path}/connect"))
        .acting_as(&owner)
        .await
        .assert_not_found();
    app.post(format!("{path}/reconnect"))
        .acting_as(&owner)
        .json(json!({"key":"other"}))
        .await
        .assert_invalid(&["server"]);
    server.agent_private_key = None;
    assert!(!remote::private_key(&server).unwrap_err().to_string().contains("Remove"));
    Ok(())
}
