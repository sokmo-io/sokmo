//! An app server and a database server that somebody has already: a command for each, and the proof that a
//! private network between them is one.

use crate::support;

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crate::server_pairs::World;
use crate::support::FakeRemote;
use app::actions::{connect, databases, own_pairs, server_pairs};
use app::jobs::{ConnectServerPair, ProvisionServer};
use app::models::{
    ConnectToken, Droplet, PairNetwork, PairProblem, PairState, Project, Runtime, Server, ServerPair, ServerRole,
    ServerStatus, Site, SshKey, User,
};
use app::services::remote::Remote as _;
use app::services::ssh_keys;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::{FakeResponse, RemoteCommand, Runner, RunnerError, RunningCommand};
use tokio::sync::Barrier;

fn panel() -> Application {
    app::testing::configure()
        .with_env("APP_URL", "https://panel.test")
        .create()
}

fn form() -> Value {
    json!({
        "attempt": laravel::str::uuid(), "web_server": "nginx", "database_kind": "mysql", "database_version": "8.4",
        "app": { "name": "app-1" }, "database": { "name": "db-1" },
    })
}

async fn send(app: &Application, user: &User, form: &Value) -> TestResponse {
    app.post("/server-pairs/own").acting_as(user).json(form).await
}

/// Where the machine of a command reports to.
fn path(command: &Value) -> String {
    let url = command["command"].as_str().unwrap().split_whitespace().nth(2).unwrap();
    url.trim_start_matches("https://panel.test").to_owned()
}

async fn halves() -> laravel::Result<(ServerPair, Server, Server)> {
    let pair = ServerPair::query().first_or_fail().await?;
    let app = Server::find_or_fail(pair.app_server_id).await?;
    let database = Server::find_or_fail(pair.database_server_id).await?;
    Ok((pair, app, database))
}

async fn works(app: &Application, path: &str) -> bool {
    support::connects(&app.get(path).header("x-forwarded-proto", "https").await, path)
}

/// A machine that passes every check, with a key of its owner.
async fn machine(user: &User, end: u8, memory: u32, programs: Value) -> laravel::Result<Value> {
    let key = ssh_keys::generate("owner")?.public_key;
    let fingerprint = ssh_keys::fingerprint(&key).unwrap();
    create!(SshKey {
        user_id: user.id,
        name: format!("Owner {end}"),
        public_key: key,
        fingerprint: &fingerprint
    })
    .await?;
    let host_key = ssh_keys::generate("")?.public_key;
    Ok(
        json!({"hostname":format!("node{end}"),"ipv4":format!("203.0.113.{end}"),"ipv6":null,"ports":[22],
        "host_key":host_key.trim(),"root_keys":[fingerprint],"signed_in_keys":[fingerprint],"ram_mb":memory,"cpus":2,"disk_mb":20480,"free_mb":4096,
        "ubuntu":true,"x86_64":true,"systemd":true,"container":false,"panel":true,"mirrors":true,
        "root_login":true,"installed":true,"programs":programs}),
    )
}

async fn report(app: &Application, path: &str, body: &Value) -> Value {
    let response = app
        .post(format!("{path}/report"))
        .header("x-forwarded-for", body["ipv4"].as_str().unwrap())
        .header("x-forwarded-proto", "https")
        .json(body.clone())
        .await;
    response.assert_ok();
    response.json()
}

fn mysql() -> Value {
    json!([{"name":"mysql","kind":"database","running":true,"ports":[3306]}])
}

#[laravel::test(app=panel)]
async fn each_of_two_servers_has_a_command_of_its_own(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    let form = form();
    let response = send(&app, &user, &form).await;
    response.assert_ok().assert_header("cache-control", "no-store");
    let body = response.json();
    let (first, second) = (path(&body["commands"][0]), path(&body["commands"][1]));
    assert!(first != second && works(&app, &first).await && works(&app, &second).await);

    let (pair, web, data) = halves().await?;
    assert_eq!((web.role, data.role), (ServerRole::App, ServerRole::Database));
    assert_eq!((web.name.as_str(), data.name.as_str()), ("app-1", "db-1"));
    assert_eq!((pair.state, pair.database_kind.as_str()), (PairState::Making, "mysql"));
    assert_eq!(body["commands"][0]["id"], web.public_id.to_string());

    // The same form again makes nothing new, and shows no command twice.
    let again = send(&app, &user, &form).await.json();
    assert_eq!(
        (&again["project_id"], &again["commands"]),
        (&body["project_id"], &json!([]))
    );
    assert_eq!(Server::query().count().await?, 2);

    // A single server gets its own draft, also when it asks twice.
    for _ in 0..2 {
        app.post("/servers/connect")
            .acting_as(&user)
            .json(json!({}))
            .await
            .assert_ok();
    }
    assert_eq!(Server::query().count().await?, 3);
    assert!(works(&app, &first).await && works(&app, &second).await);

    // A new command for one leaves the other one alone.
    let renewed = app
        .post(format!("/servers/{}/connect", data.public_id))
        .acting_as(&user)
        .await
        .json();
    assert!(works(&app, &first).await && !works(&app, &second).await);
    assert!(works(&app, &path(&renewed)).await);

    let page = app
        .get(format!("/projects/{}", body["project_id"].as_str().unwrap()))
        .acting_as(&user)
        .await;
    page.assert_inertia()
        .equals("making.0.app.connection.active", true)
        .equals("making.0.app.connection.reported", false)
        .equals("making.0.app.ip_address", "0.0.0.0")
        .equals("making.0.app.droplet", false)
        .equals("making.0.database.connection.active", true)
        .equals("making.0.can_test_again", false);
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_half_that_waits_stays_as_long_as_the_other_one_is_there(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    let body = send(&app, &user, &form()).await.json();
    let machine = machine(&user, 11, 2048, json!([])).await?;
    assert_eq!(
        report(&app, &path(&body["commands"][0]), &machine).await["proceed"],
        true
    );
    queue.assert_pushed_times::<ProvisionServer>(1);
    app.travel(26.hours());
    connect::expire_drafts().await?;
    let (_, web, data) = halves().await?;
    assert_eq!(
        (web.status, data.status),
        (ServerStatus::Provisioning, ServerStatus::Waiting)
    );

    // Two that nobody ever used go together.
    let elsewhere = send(&app, &user, &form()).await;
    elsewhere.assert_ok();
    app.travel(26.hours());
    connect::expire_drafts().await?;
    assert_eq!(ServerPair::query().count().await?, 1);
    assert_eq!(Server::query().count().await?, 2);
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_small_server_does_not_get_mysql(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    let body = send(&app, &user, &form()).await.json();
    let small = machine(&user, 12, 960, json!([])).await?;
    let reply = report(&app, &path(&body["commands"][1]), &small).await;
    assert_eq!(reply["proceed"], false);
    let (_, _, data) = halves().await?;
    let token = ConnectToken::for_server(data.id).await?.unwrap();
    assert_eq!(
        token.failures(),
        ["MySQL needs a server with 2 GB of memory. This one has 960 MB."]
    );
    let memory = token.checks().into_iter().find(|(label, _)| *label == "Memory");
    assert_eq!(memory.unwrap().1, app::models::StepStatus::Failed);
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test(app=panel)]
async fn an_old_mysql_stays_and_only_the_app_server_reaches_it(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    let body = send(&app, &user, &form()).await.json();
    let old = machine(&user, 12, 4096, mysql()).await?;
    assert_eq!(report(&app, &path(&body["commands"][1]), &old).await["answer"], true);
    let (_, web, data) = halves().await?;
    let project = format!("/projects/{}", body["project_id"].as_str().unwrap());
    let found = format!("/servers/{}/found", data.public_id);
    app.get(&project)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("making.0.database.question.programs.0.name", "mysql")
        .equals("making.0.database.question.postgresql", 18)
        .equals("making.0.database.question.keep.ports.0", 3306)
        .equals("making.0.database.question.keep.known", false);

    // The firewall needs an address, and nobody knows that of the app server yet.
    let answer = |keep: bool| json!({ "seen": ["mysql"], "keep_open": keep });
    let early = app.post(&found).acting_as(&user).json(answer(true)).await;
    early.assert_status(422).assert_invalid(&["keep_open"]);
    let web_machine = machine(&user, 11, 1024, json!([])).await?;
    report(&app, &path(&body["commands"][0]), &web_machine).await;
    app.post(&found)
        .acting_as(&user)
        .from(&project)
        .json(answer(true))
        .await
        .assert_redirect_to(&project);
    queue.assert_pushed_times::<ProvisionServer>(2);

    let (pair, _, mut data) = halves().await?;
    assert_eq!(
        (pair.database_kind.as_str(), pair.database_version.as_str()),
        ("postgresql", "18")
    );
    assert_eq!(own_pairs::kept_open(&data).await?, ["3306@203.0.113.11"]);
    let remote = FakeRemote::new();
    remote.runner.on_key("provision.connect", FakeResponse::exit(1));
    let runner = remote.runner();
    remote.install(&app);
    app.job(ProvisionServer::new(data.clone())).await.assert_succeeded();
    let sent = runner.history();
    let first = &sent.first().expect("the first step ran").script;
    assert!(
        first.contains("SOKMO_KEEP_OPEN=3306@203.0.113.11") || first.contains("SOKMO_KEEP_OPEN='3306@203.0.113.11'")
    );

    // Without the tick everybody is kept out.
    let mut kept = data.found.clone().unwrap();
    kept.keep.clear();
    update!(data { found: Some(kept) }).await?;
    assert!(own_pairs::kept_open(&data).await?.is_empty());
    assert!(!web.ip_address.is_loopback());
    Ok(())
}

#[laravel::test(app=panel)]
async fn another_server_takes_the_place_of_one_that_stays_as_it_is(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, _) = support::owner().await?;
    let body = send(&app, &user, &form()).await.json();
    let old = machine(&user, 12, 4096, mysql()).await?;
    report(&app, &path(&body["commands"][1]), &old).await;
    let (before, _, data) = halves().await?;
    FakeRemote::new().install(&app);
    let project = format!("/projects/{}", body["project_id"].as_str().unwrap());
    app.delete(format!("/servers/{}/found", data.public_id))
        .acting_as(&user)
        .await
        .assert_redirect_to(&project);
    let (after, _, new) = halves().await?;
    assert_eq!(after.id, before.id);
    assert!(new.id != data.id && Server::find(data.id).await?.is_none());
    assert_eq!((new.name.as_str(), new.role), ("db-1", ServerRole::Database));
    assert_eq!(after.database_kind, "mysql", "the next machine may have room for it");
    app.get(&project)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("making.0.database.connection.active", false)
        .equals("making.0.database.connection.reported", false);
    let renewed = app
        .post(format!("/servers/{}/connect", new.public_id))
        .acting_as(&user)
        .await;
    renewed.assert_ok();
    Ok(())
}

/// Two servers that Sokmo did not make, which it knows no private address of.
async fn own() -> laravel::Result<World> {
    own_in([&["10.108.0.11"], &["10.108.0.12"]]).await
}

/// The same with the private addresses that each server has.
async fn own_in(private: [&[&str]; 2]) -> laravel::Result<World> {
    let world = World::new("postgresql", "18", [None; 2]).await?;
    Droplet::query().delete().await?;
    let team = Server::team_id.eq(world.team.id);
    update!(Server::query().filter(team) { private_ip_address: None::<IpAddr> }).await?;
    for (remote, end, private) in [
        (&world.remote.app, 11, private[0]),
        (&world.remote.data, 12, private[1]),
    ] {
        let mut lines = FakeResponse::ok()
            .stdout("default via 203.0.113.1 dev eth0 proto static")
            .stdout(format!("2: eth0    inet 203.0.113.{end}/24 scope global eth0"));
        for (at, ip) in private.iter().enumerate() {
            lines = lines.stdout(format!(
                "{}: eth{}    inet {ip}/20 scope global eth{}",
                at + 3,
                at + 1,
                at + 1
            ));
        }
        let lines = lines.stdout("9: docker0    inet 172.17.0.1/16 scope global docker0");
        remote.runner.on_key("network.addresses", lines);
    }
    Ok(world)
}

/// The app server reaches the machine that waits with the word.
fn joined(world: &World) {
    let app = world.remote.app.runner.clone();
    world.remote.data.runner.on(
        move |command| {
            if command.key != "database.prove" {
                return false;
            }
            let request: Value = serde_json::from_slice(command.stdin.as_ref().unwrap()).unwrap();
            let port = format!("{}), 2)", request["port"]);
            app.on(
                move |command| command.key == "network.fetch" && command.script.contains(&port),
                FakeResponse::ok().stdout(request["word"].as_str().unwrap()),
            );
            true
        },
        FakeResponse::ok(),
    );
}

fn operations(world: &World) -> Vec<(String, bool)> {
    let asked = world.asked();
    let words = asked.iter().map(|request| {
        (
            request["operation"].as_str().unwrap().to_owned(),
            request["public"] == true,
        )
    });
    words.collect()
}

#[laravel::test]
async fn a_word_from_the_other_machine_proves_a_private_network(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = own().await?;
    joined(&world);
    let pair = world.step().await?;
    assert_eq!(
        (pair.state, pair.network),
        (PairState::Connected, Some(PairNetwork::Private))
    );
    let words = operations(&world);
    let expected = [("prove", false), ("open", false), ("close", false)];
    assert_eq!(words, expected.map(|(word, public)| (word.to_owned(), public)));
    // Sites use the addresses that worked.
    let (_, web, data) = halves().await?;
    assert_eq!(web.private_ip_address, Some(IpAddr::from([10, 108, 0, 11])));
    assert_eq!(data.private_ip_address, Some(IpAddr::from([10, 108, 0, 12])));
    Ok(())
}

#[laravel::test]
async fn somebody_else_at_the_same_address_is_not_the_database_server(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let world = own().await?;
    let stranger = FakeResponse::ok().stdout("SSH-2.0-OpenSSH_9.6");
    world.remote.app.runner.on(
        move |command| command.key == "network.fetch" && !command.script.is_empty(),
        stranger,
    );
    let pair = world.step().await?;
    assert_eq!(
        (pair.state, pair.network),
        (PairState::Connected, Some(PairNetwork::Encrypted))
    );
    let (_, web, data) = halves().await?;
    assert_eq!((web.private_ip_address, data.private_ip_address), (None, None));

    // Even with addresses that look right, a new site does not go there.
    let addresses = [(web, [10, 108, 0, 11]), (data, [10, 108, 0, 12])];
    for (mut server, address) in addresses {
        update!(server {
            private_ip_address: Some(IpAddr::from(address))
        })
        .await?;
    }
    let mut site = Site::factory()
        .recycle(&world.team)
        .recycle(&world.web)
        .create()
        .await?;
    update!(site {
        server_id: world.web.id,
        database: "server",
        database_kind: "postgresql",
        database_server_id: Some(world.data.id),
    })
    .await?;
    let mut web = Server::find_or_fail(world.web.id).await?;
    let connection = world.remote.connect(&web).await?;
    let _ = Box::pin(databases::create(&world.remote, &mut web, &connection, &mut site)).await;
    let grants = world.asked();
    let grants = grants.iter().filter(|request| request["operation"] == "grant");
    assert!(grants.clone().count() > 0 && grants.clone().all(|request| request["public"] == true));

    // And now that a site uses the connection, nobody tests it away.
    let used = ServerPair::find_or_fail(pair.id).await?;
    server_pairs::retry(&world.user, &used).await?;
    queue.assert_not_pushed::<ConnectServerPair>();
    assert_eq!(ServerPair::find_or_fail(pair.id).await?.state, PairState::Connected);
    drop(app);
    Ok(())
}

const CA: &str = "-----BEGIN CERTIFICATE-----\nU29rbW8=\n-----END CERTIFICATE-----\n";

/// The database server opens itself to the internet, with the certificate that the app checks.
fn encrypts(world: &World) {
    let public = |command: &RemoteCommand| {
        command.key == "database.grant"
            && String::from_utf8_lossy(command.stdin.as_deref().unwrap_or_default()).contains("\"public\":true")
    };
    world.remote.data.runner.on(public, FakeResponse::ok().stdout(CA));
}

/// The site comes over the internet, and checks who answers.
fn assert_encrypted(world: &World, site: &Site) {
    assert_eq!(grants(world), [true]);
    assert_eq!(site.database_network.as_deref(), Some("public"));
    let environment = site.environment.as_deref().unwrap();
    let url = environment
        .lines()
        .find(|line| line.starts_with("DATABASE_URL="))
        .unwrap();
    assert!(
        url.contains("@203.0.113.12:5432/") && url.contains("sslmode=verify-full"),
        "{url}"
    );
}

/// Two servers with addresses that look right, and a site whose database is to go on the second one.
async fn site_between(world: &World, kind: &str, runtime: Runtime) -> laravel::Result<Site> {
    for (server, end) in [(&world.web, 11), (&world.data, 12)] {
        let mut server = Server::find_or_fail(server.id).await?;
        update!(server {
            private_ip_address: Some(IpAddr::from([10, 108, 0, end]))
        })
        .await?;
    }
    site_on(world, kind, runtime).await
}

async fn site_on(world: &World, kind: &str, runtime: Runtime) -> laravel::Result<Site> {
    let mut site = Site::factory()
        .recycle(&world.team)
        .recycle(&world.web)
        .create()
        .runtime(runtime)
        .await?;
    update!(site {
        server_id: world.web.id,
        database: "server",
        database_kind: kind,
        database_server_id: Some(world.data.id),
    })
    .await?;
    Ok(site)
}

async fn connect_site(world: &World, site: &mut Site) -> laravel::Result<()> {
    let mut web = Server::find_or_fail(world.web.id).await?;
    let connection = world.remote.connect(&web).await?;
    Box::pin(databases::create(&world.remote, &mut web, &connection, site)).await
}

/// Whether each request to open the database of the site was for the internet.
fn grants(world: &World) -> Vec<bool> {
    let all = operations(world).into_iter().filter(|(word, _)| word == "grant");
    all.map(|(_, public)| public).collect()
}

#[laravel::test]
async fn a_site_uses_a_private_address_only_after_a_proof(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for pair in ["none", "still being made", "failed"] {
        let world = own().await?;
        let stranger = FakeResponse::ok().stdout("SSH-2.0-OpenSSH_9.6");
        world.remote.app.runner.on_key("network.fetch", stranger);
        match pair {
            "none" => ServerPair::query().delete().await?,
            "failed" => {
                update!(ServerPair::query() { state: PairState::Failed, problem: Some(PairProblem::Unreachable) })
                    .await?
            }
            _ => 0,
        };
        encrypts(&world);
        let mut site = site_between(&world, "postgresql", Runtime::Rust).await?;
        connect_site(&world, &mut site).await?;
        assert_encrypted(&world, &site);
    }

    // With the right word it does.
    let world = own().await?;
    ServerPair::query().delete().await?;
    joined(&world);
    let mut site = site_between(&world, "postgresql", Runtime::Rust).await?;
    connect_site(&world, &mut site).await?;
    assert_eq!(grants(&world), [false]);
    assert_eq!(site.database_network.as_deref(), Some("private"));

    // DigitalOcean named the same network for both, so nobody has to ask.
    let world = World::new("postgresql", "18", [Some("net-1"); 2]).await?;
    ServerPair::query().delete().await?;
    let mut site = site_between(&world, "postgresql", Runtime::Rust).await?;
    connect_site(&world, &mut site).await?;
    assert_eq!(operations(&world), [("grant".to_owned(), false)]);
    Ok(())
}

#[laravel::test]
async fn an_old_agent_that_cannot_prove_a_network_takes_the_encrypted_way(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = own().await?;
    ServerPair::query().delete().await?;
    let unknown = FakeResponse::exit(1).stderr("Error: Invalid database request");
    let runner = &world.remote.data.runner;
    runner.on_key("database.prove", unknown);
    let version = FakeResponse::ok().stdout("sokmo-agent 0.12.0 protocol 1 configured");
    runner.on_key("agent.version", version);
    let failed = FakeResponse::exit(1).stderr("apt could not reach the packages.");
    runner.on_key("agent.update", failed);
    encrypts(&world);
    let mut site = site_between(&world, "postgresql", Runtime::Rust).await?;
    connect_site(&world, &mut site).await?;
    // It was asked for a newer one first, and it still has the old one.
    assert!(runner.keys().contains(&"agent.update".to_owned()));
    let data = Server::find_or_fail(world.data.id).await?;
    assert_eq!(data.agent_version.as_deref(), Some("0.12.0"));
    assert_encrypted(&world, &site);
    Ok(())
}

/// Something else changed the address of a server since the pair was tested.
#[laravel::test]
async fn a_pair_whose_addresses_no_longer_fit_is_tested_again(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = own().await?;
    joined(&world);
    encrypts(&world);
    assert_eq!(world.step().await?.network, Some(PairNetwork::Private));
    let mut site = site_between(&world, "postgresql", Runtime::Rust).await?;
    let mut web = Server::find_or_fail(world.web.id).await?;
    update!(web {
        private_ip_address: Some(IpAddr::from([10, 2, 0, 11]))
    })
    .await?;
    connect_site(&world, &mut site).await?;
    assert_eq!(grants(&world), [false]);
    assert_eq!(site.database_network.as_deref(), Some("private"));
    let web = Server::find_or_fail(world.web.id).await?;
    assert_eq!(web.private_ip_address, Some(IpAddr::from([10, 108, 0, 11])));
    Ok(())
}

/// The app server is in two networks, with another database server in each.
#[laravel::test]
async fn a_test_with_another_server_keeps_the_address_of_a_pair(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let first = own().await?;
    joined(&first);
    assert_eq!(first.step().await?.network, Some(PairNetwork::Private));

    let mut other = own_in([&["10.108.0.11", "10.2.0.11"], &["10.2.0.12"]]).await?;
    joined(&other);
    encrypts(&other);
    update!(other.data {
        team_id: first.team.id,
        project_id: first.web.project_id,
    })
    .await?;
    other.team = first.team.clone();
    other.web = first.web.clone();
    let mut site = site_on(&other, "postgresql", Runtime::Rust).await?;
    connect_site(&other, &mut site).await?;
    assert_encrypted(&other, &site);

    let web = Server::find_or_fail(first.web.id).await?;
    assert_eq!(web.private_ip_address, Some(IpAddr::from([10, 108, 0, 11])));
    let mut site = site_on(&first, "postgresql", Runtime::Rust).await?;
    connect_site(&first, &mut site).await?;
    assert_eq!(grants(&first), [false]);
    Ok(())
}

/// A server that waits with the test of the port until the setup of another site is as far.
struct Meets(Arc<dyn Runner>, Arc<Barrier>);

#[async_trait::async_trait]
impl Runner for Meets {
    async fn run(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        if command.key == "database.probe" {
            let _ = tokio::time::timeout(Duration::from_secs(5), self.1.wait()).await;
        }
        self.0.run(command).await
    }
}

/// Two sites on two app servers get their database on one server at the same time, over two networks. A server
/// has one private address, and every site that comes privately uses that one.
#[laravel::test(app = support::lost_answers::app_that_loses_answers)]
async fn two_setups_at_once_agree_on_the_address_of_a_server(app: Application) -> laravel::Result<()> {
    support::lost_answers::ready(&app).await;
    let _queue = queue::fake();
    let first = own_in([&["10.2.0.11"], &["10.2.0.12", "10.9.0.12"]]).await?;
    let mut other = own_in([&["10.9.0.11"], &["10.2.0.12", "10.9.0.12"]]).await?;
    ServerPair::query()
        .filter(ServerPair::team_id.is_in([first.team.id, other.team.id]))
        .delete()
        .await?;
    for world in [&first, &other] {
        joined(world);
        encrypts(world);
    }
    update!(other.web {
        team_id: first.team.id,
        project_id: first.web.project_id,
        ip_address: IpAddr::from([203, 0, 113, 21]),
    })
    .await?;
    other.team = first.team.clone();
    other.data = first.data.clone();
    other.remote.data_id = first.data.id;
    let mut one = site_on(&first, "postgresql", Runtime::Rust).await?;
    let mut two = site_on(&other, "postgresql", Runtime::Rust).await?;
    let meeting = Arc::new(Barrier::new(2));
    let setup = async |world: &World, site: &mut Site| {
        let mut web = Server::find_or_fail(world.web.id).await?;
        let mut connection = world.remote.connect(&web).await?;
        connection.runner = Arc::new(Meets(connection.runner, Arc::clone(&meeting)));
        Box::pin(databases::create(&world.remote, &mut web, &connection, site)).await
    };
    let (a, b) = tokio::join!(setup(&first, &mut one), setup(&other, &mut two));
    assert!(a.is_ok() || b.is_ok(), "{a:?} {b:?}");
    for error in [a.err(), b.err()].into_iter().flatten() {
        assert_eq!(
            error.to_string(),
            "Another setup changed the private address of app-1 or db-1 meanwhile. Retry setup."
        );
    }
    // Trying again works, in whatever way is left.
    for (world, site) in [(&first, &mut one), (&other, &mut two)] {
        if site.database_network.is_none() {
            connect_site(world, site).await?;
        }
    }
    let saved = Server::find_or_fail(first.data.id).await?.private_ip_address.unwrap();
    let mut ways = Vec::new();
    for site in [one, two] {
        let environment = site.environment.as_deref().unwrap();
        let private = site.database_network.as_deref() == Some("private");
        assert_eq!(
            environment.contains(&format!("@{saved}:5432/")),
            private,
            "{environment}"
        );
        ways.push(private);
    }
    ways.sort_unstable();
    assert_eq!(ways, [false, true]);
    Ok(())
}

/// The private way opened and did not work, and the connection broke while Sokmo closed it.
#[laravel::test]
async fn a_private_way_that_may_be_open_is_told_until_the_server_says_more(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for (said, told, open) in [
        // The server takes no second grant, so the first one is gone. The page compares this message.
        (
            "Error: Restart PostgreSQL to use it",
            "Restart PostgreSQL on db-1 to bind its public address, then retry setup.",
            false,
        ),
        // Closing it failed once more. Why the setup failed is still that the private way did not work.
        (
            "Error: Revoke the previous database grant first",
            "The app server cannot reach PostgreSQL on port 5432.",
            true,
        ),
    ] {
        let world = World::new("postgresql", "18", [Some("net-1"); 2]).await?;
        let public = |command: &RemoteCommand| {
            command.key == "database.grant"
                && String::from_utf8_lossy(command.stdin.as_deref().unwrap_or_default()).contains("\"public\":true")
        };
        world.remote.data.runner.on(public, FakeResponse::exit(1).stderr(said));
        world
            .remote
            .data
            .runner
            .on_key("database.revoke", FakeResponse::exit(255));
        world.remote.app.runner.on_key("database.probe", FakeResponse::exit(1));
        let mut site = site_between(&world, "postgresql", Runtime::Rust).await?;
        let error = connect_site(&world, &mut site).await.unwrap_err().to_string();
        assert_eq!(grants(&world), [false, true]);
        assert_eq!(error, told);
        assert_eq!(Site::find_or_fail(site.id).await?.database_login_unsure, open, "{said}");
    }
    Ok(())
}

#[laravel::test]
async fn laravel_for_go_says_which_part_of_the_private_way_failed(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = own().await?;
    ServerPair::query().delete().await?;
    let mut site = site_between(&world, "mysql", Runtime::Go).await?;
    let error = connect_site(&world, &mut site).await.unwrap_err().to_string();
    assert!(error.contains("Sokmo could not prove that"), "{error}");
    assert!(grants(&world).is_empty());

    // They share one, but nothing answers on the port of MySQL. The test of a pair saw that too, and then took
    // the encrypted way.
    for network in [None, Some(PairNetwork::Encrypted)] {
        let world = own().await?;
        joined(&world);
        if network.is_some() {
            let pair = ServerPair::query().filter(ServerPair::team_id.eq(world.team.id));
            update!(pair {
                state: PairState::Connected,
                network
            })
            .await?;
        }
        world.remote.app.runner.on_key("database.probe", FakeResponse::exit(1));
        let mut site = site_between(&world, "mysql", Runtime::Go).await?;
        let error = connect_site(&world, &mut site).await.unwrap_err().to_string();
        assert_eq!(
            error,
            "app-1 cannot reach MySQL on db-1 over their private network. Check that the firewall of db-1 and of its \
             provider let app-1 in on port 3306, then retry setup."
        );
        assert_eq!(grants(&world), [false]);
    }
    Ok(())
}

#[laravel::test]
async fn a_network_that_came_later_is_found_by_testing_again(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let world = own().await?;
    let project = Project::find_or_fail(world.web.project_id).await?;
    let url = format!("/projects/{}", project.public_id);
    let pair = world.step().await?;
    assert_eq!(pair.network, Some(PairNetwork::Encrypted));
    app.get(&url)
        .acting_as(&world.user)
        .await
        .assert_inertia()
        .equals("making.0.can_test_again", true)
        .equals("links.0.state", "ready")
        .equals("links.0.network", "public")
        .equals("links.0.test_again", pair.public_id.to_string());

    joined(&world);
    app.post(format!("/server-pairs/{}/connection", pair.public_id))
        .acting_as(&world.user)
        .from(&url)
        .await
        .assert_redirect_to(&url);
    queue.assert_pushed_times::<ConnectServerPair>(1);
    let pair = world.step().await?;
    assert_eq!(
        (pair.state, pair.network),
        (PairState::Connected, Some(PairNetwork::Private))
    );
    // A private one is as good as it gets.
    server_pairs::retry(&world.user, &pair).await?;
    queue.assert_pushed_times::<ConnectServerPair>(1);
    Ok(())
}

#[laravel::test]
async fn an_old_agent_cannot_prove_anything(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = own().await?;
    let unknown = FakeResponse::exit(1).stderr("Error: Invalid database request");
    world.remote.data.runner.on_key("database.prove", unknown);
    let pair = world.step().await?;
    assert_eq!(
        (pair.state, pair.problem),
        (PairState::Failed, Some(PairProblem::Agent))
    );
    Ok(())
}

#[laravel::test]
async fn postgresql_restarts_for_a_new_address_only_while_nobody_uses_it(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for used in [false, true] {
        let world = own().await?;
        let opened = AtomicUsize::new(0);
        let waits = FakeResponse::exit(1).stderr("Error: Restart PostgreSQL to listen on the new address.");
        world.remote.data.runner.on(
            move |command| command.key == "database.open" && opened.fetch_add(1, Ordering::Relaxed) == 0,
            waits,
        );
        if used {
            let other = Server::factory().recycle(&world.team).create().await?;
            let mut site = Site::factory().recycle(&world.team).recycle(&other).create().await?;
            update!(site {
                server_id: other.id,
                database: "server",
                database_server_id: Some(world.data.id)
            })
            .await?;
        }
        let pair = ServerPair::first_where(ServerPair::app_server_id.eq(world.web.id))
            .await?
            .unwrap();
        Box::pin(server_pairs::advance(&world.remote, pair.id)).await?;
        let pair = ServerPair::find_or_fail(pair.id).await?;
        let restarted = world
            .remote
            .data
            .runner
            .keys()
            .contains(&"agent.postgres_restart".to_owned());
        assert_eq!(restarted, !used);
        let expected = if used { PairState::Failed } else { PairState::Connected };
        assert_eq!(pair.state, expected);
    }
    Ok(())
}

#[laravel::test(app=panel)]
async fn two_servers_in_sokmo_are_connected_as_they_are(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let world = own().await?;
    ServerPair::query().delete().await?;
    let project = Project::find_or_fail(world.web.project_id).await?;
    let url = format!("/projects/{}", project.public_id);
    app.get(&url)
        .acting_as(&world.user)
        .await
        .assert_inertia()
        .equals("links.0.can_connect", true)
        .equals("links.0.state", "waiting");

    let page = app.get("/servers/create").acting_as(&world.user).await;
    page.assert_inertia()
        .equals("pair_servers.0.name", "app-1")
        .equals("pair_servers.0.keeps", false)
        .equals("pair_servers.0.memory.1", 4_i64 * 1024 * 1024 * 1024)
        .equals("pair_servers.1.name", "db-1")
        .equals("pair_servers.1.keeps", true)
        .equals("pair_servers.1.program", "postgresql")
        .equals("pair_databases.0.kind", "mysql");

    let both = |app_id: laravel::str::Uuid, database_id: laravel::str::Uuid| json!({ "attempt": laravel::str::uuid(), "app": { "server_id": app_id }, "database": { "server_id": database_id } });
    // Each one has its own work.
    let turned = send(&app, &world.user, &both(world.data.public_id, world.web.public_id)).await;
    turned.assert_status(422).assert_invalid(&["app.server_id"]);
    let made = send(&app, &world.user, &both(world.web.public_id, world.data.public_id)).await;
    made.assert_ok();
    assert_eq!(made.json()["commands"], json!([]));
    queue.assert_pushed_times::<ConnectServerPair>(1);
    let (pair, web, data) = halves().await?;
    assert_eq!((web.id, data.id), (world.web.id, world.data.id));
    assert_eq!(
        (pair.database_kind.as_str(), pair.database_version.as_str()),
        ("postgresql", data.postgres_version.to_string().as_str())
    );
    app.get(&url)
        .acting_as(&world.user)
        .await
        .assert_inertia()
        .equals("links.0.can_connect", false);

    // A database server has one partner.
    let page = app.get("/servers/create").acting_as(&world.user).await;
    page.assert_inertia().equals("pair_servers", json!([]));
    let again = send(&app, &world.user, &both(world.web.public_id, world.data.public_id)).await;
    again.assert_status(422).assert_invalid(&["app.server_id"]);
    let mut half = form();
    half["database"] = json!({ "server_id": world.data.public_id });
    let half = send(&app, &world.user, &half).await;
    half.assert_status(422).assert_invalid(&["database.server_id"]);

    let (stranger, _) = support::owner().await?;
    let theirs = send(&app, &stranger, &both(world.web.public_id, world.data.public_id)).await;
    theirs.assert_status(422).assert_invalid(&["app.server_id"]);
    assert_eq!(ServerPair::query().count().await?, 1);
    Ok(())
}

#[laravel::test(app=panel)]
async fn one_new_server_joins_one_that_is_there(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = own().await?;
    ServerPair::query().delete().await?;
    let mut half = form();
    half["app"] = json!({ "server_id": world.web.public_id });
    half["database"] = json!({ "name": "app-1" });
    let same = send(&app, &world.user, &half).await;
    same.assert_status(422).assert_invalid(&["database.name"]);
    half["database"] = json!({ "name": "db-2" });
    let made = send(&app, &world.user, &half).await;
    made.assert_ok();
    let body = made.json();
    assert_eq!(body["commands"].as_array().unwrap().len(), 1);
    let (_, web, data) = halves().await?;
    assert_eq!((web.id, data.name.as_str()), (world.web.id, "db-2"));
    assert_eq!(data.project_id, web.project_id);
    assert_eq!(Server::find_or_fail(world.web.id).await?.status, ServerStatus::Ready);
    Ok(())
}

#[laravel::test(app=panel)]
async fn mariadb_works_for_two_servers_of_ones_own_too(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = own().await?;
    ServerPair::query().delete().await?;

    // The database server that is there keeps what it has.
    create!(app::models::ServerDatabase {
        server_id: world.data.id,
        kind: "mariadb",
        version: "11.8",
        actor: "owner",
        state: app::models::ProgramState::Ready,
    })
    .await?;
    let page = app.get("/servers/create").acting_as(&world.user).await;
    page.assert_inertia().equals("pair_servers.1.program", "mariadb");
    let mut half = form();
    half["app"] = json!({ "server_id": world.web.public_id });
    half["database"] = json!({ "server_id": world.data.public_id });
    let mut new_keeper = half.clone();
    new_keeper["database"] = json!({ "name": "db-3" });
    new_keeper["database_kind"] = json!("mariadb");
    new_keeper["database_version"] = json!("12.3");
    for form in [&half, &new_keeper] {
        let refused = send(&app, &world.user, form).await;
        refused.assert_status(422);
        let reason = refused.json()["errors"]["app.server_id"][0].to_string();
        assert!(
            reason.contains("MariaDB needs sokmo-agent 0.17.0 or later, and app-1 has 0.15.0."),
            "{reason}"
        );
    }
    let mut web = world.web.clone();
    update!(web {
        agent_version: "0.17.0"
    })
    .await?;
    send(&app, &world.user, &half).await.assert_ok();
    let (pair, ..) = halves().await?;
    assert_eq!(
        (pair.database_kind.as_str(), pair.database_version.as_str()),
        ("mariadb", "11.8")
    );
    ServerPair::query().delete().await?;

    // A new one gets what the form says. Without sites it needs less memory than MySQL.
    let mut new = form();
    new["database_kind"] = json!("mariadb");
    new["app"] = json!({ "name": "app-2" });
    new["database"] = json!({ "name": "db-2" });
    let version = send(&app, &world.user, &new).await;
    version.assert_status(422).assert_invalid(&["database_version"]);
    new["database_version"] = json!("12.3");
    let body = send(&app, &world.user, &new).await.json();
    let small = machine(&world.user, 13, 960, json!([])).await?;
    let reply = report(&app, &path(&body["commands"][1]), &small).await;
    assert_eq!(reply["proceed"], true, "{reply}");
    let (pair, ..) = halves().await?;
    assert_eq!(
        (pair.database_kind.as_str(), pair.database_version.as_str()),
        ("mariadb", "12.3")
    );
    Ok(())
}
