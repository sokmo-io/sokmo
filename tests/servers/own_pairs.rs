//! An app server and a database server that somebody has already: a command for each, and the proof that a
//! private network between them is one.

use crate::support;

use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::server_pairs::World;
use crate::support::FakeRemote;
use app::actions::{connect, databases, own_pairs, server_pairs};
use app::jobs::{ConnectServerPair, ProvisionServer};
use app::models::{
    ConnectToken, Droplet, PairNetwork, PairProblem, PairState, Project, Server, ServerPair, ServerRole, ServerStatus,
    Site, SshKey, User,
};
use app::services::remote::Remote as _;
use app::services::ssh_keys;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::FakeResponse;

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
    let response = app.get(path).header("x-forwarded-proto", "https").await;
    response.status().as_u16() == 200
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
    let world = World::new("postgresql", "18", [None; 2]).await?;
    Droplet::query().delete().await?;
    update!(Server::query() { private_ip_address: None::<IpAddr> }).await?;
    for (remote, end) in [(&world.remote.app, 11), (&world.remote.data, 12)] {
        let lines = FakeResponse::ok()
            .stdout("default via 203.0.113.1 dev eth0 proto static")
            .stdout(format!("2: eth0    inet 203.0.113.{end}/24 scope global eth0"))
            .stdout(format!("3: eth1    inet 10.108.0.{end}/20 scope global eth1"))
            .stdout("4: docker0    inet 172.17.0.1/16 scope global docker0");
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
