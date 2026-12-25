//! An app server and a database server in one step. DigitalOcean and both servers are fakes: nothing here
//! can reach a real one.

use crate::support;

use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::support::{FakeRemote, SignsIn as _};
use app::actions::{droplets, server_pairs, server_removal};
use app::jobs::{ConnectServerPair, CreateDroplet, InstallDatabase};
use app::models::{
    ApiToken, ConnectToken, DigitaloceanAccount, Droplet, DropletProblem, DropletState, Membership, PairNetwork,
    PairProblem, PairState, ProgramState, Project, Server, ServerDatabase, ServerMetric, ServerPair, ServerRole,
    ServerStatus, Site, Team, TeamRole, User,
};
use app::services::remote::{Connection, Remote};
use app::services::ssh_keys;
use laravel::http::client::{self, HttpFake, Request};
use laravel::model::{create, joined, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::{FakeResponse, FakeRunner, HealthChecker};

const NETWORK: &str = "5a4981aa-9653-4bd1-bef5-d6bff52042e4";
const OTHER_NETWORK: &str = "c33931f2-a26a-4e61-b85c-4e95a2ec431b";
const GIB: i64 = 1024 * 1024 * 1024;

fn panel() -> Application {
    app::testing::configure()
        .with_env("APP_URL", "https://panel.test")
        .create()
}

#[derive(Default)]
struct Cloud {
    /// What `GET /v2/vpcs` answers.
    networks: Vec<Value>,
    may_read_networks: bool,
    /// Refuses droplets with this name.
    refuses: Option<&'static str>,
    droplets: Vec<Value>,
}

struct DigitalOcean {
    http: HttpFake,
    cloud: Arc<Mutex<Cloud>>,
}

impl DigitalOcean {
    fn start() -> Self {
        let cloud = Arc::new(Mutex::new(Cloud {
            networks: vec![
                json!({ "id": OTHER_NETWORK, "region": "ams3", "default": true, "ip_range": "10.110.0.0/20" }),
                json!({ "id": "f1", "region": "nyc3", "default": false, "ip_range": "10.9.0.0/20" }),
                json!({ "id": NETWORK, "region": "nyc3", "default": true, "ip_range": "10.108.0.0/20" }),
            ],
            may_read_networks: true,
            ..Cloud::default()
        }));
        let state = Arc::clone(&cloud);
        let http = client::fake()
            .with("api.digitalocean.com/*", move |request: &Request| {
                state.lock().unwrap().answer(request)
            })
            .prevent_stray_requests();
        Self { http, cloud }
    }

    fn set(&self, change: impl FnOnce(&mut Cloud)) {
        change(&mut self.cloud.lock().unwrap());
    }

    /// The bodies of the requests for a droplet.
    fn asked(&self) -> Vec<Value> {
        let sent = self.http.sent();
        let posts = sent.iter().filter(|request| request.method() == "POST");
        posts.map(|request| request.data().clone()).collect()
    }
}

impl Cloud {
    fn answer(&mut self, request: &Request) -> client::FakeResponse {
        let url = request.url().to_string();
        let path = url.trim_start_matches("https://api.digitalocean.com");
        let path = path.split_once('?').map_or(path, |(path, _)| path);
        let error = |status: u16, id: &str| {
            client::response()
                .status(status)
                .json(json!({ "id": id, "message": "No." }))
        };
        let list = |key: &str, rows: Value| client::response().json(json!({ key: rows, "links": {}, "meta": {} }));
        let size = |slug: &str, memory: u32, price: f64| {
            json!({ "slug": slug, "memory": memory, "vcpus": 1, "disk": 50, "price_monthly": price,
                "regions": ["nyc3", "ams3"], "available": true, "description": "Basic" })
        };
        if request.method() == "POST" {
            let body = request.data().clone();
            if self.refuses.is_some_and(|name| body["name"] == name) {
                return error(422, "unprocessable_entity");
            }
            self.droplets.push(json!({
                "id": 100 + self.droplets.len(), "name": body["name"], "status": "active", "tags": body["tags"],
                "size_slug": body["size"], "region": { "slug": body["region"], "name": "New York 3" },
                "vpc_uuid": body.get("vpc_uuid").cloned().unwrap_or(json!(NETWORK)),
                "created_at": laravel::now().timestamp().to_string(),
                "networks": { "v4": [{ "ip_address": format!("203.0.113.{}", 10 + self.droplets.len()),
                    "netmask": "255.255.255.0", "gateway": "203.0.113.1", "type": "public" }], "v6": [] },
            }));
            return client::response()
                .status(202)
                .json(json!({ "droplet": self.droplets.last(), "links": {} }));
        }
        match path {
            "/v2/regions" => list(
                "regions",
                json!([
                    { "name": "New York 3", "slug": "nyc3", "available": true, "features": [], "sizes": [] },
                    { "name": "Amsterdam 3", "slug": "ams3", "available": true, "features": [], "sizes": [] },
                ]),
            ),
            "/v2/sizes" => list(
                "sizes",
                json!([
                    size("s-1gb", 1024, 6.0),
                    size("s-2gb", 2048, 12.0),
                    size("s-4gb", 4096, 24.0)
                ]),
            ),
            "/v2/images" => list("images", json!([{ "slug": "ubuntu-24-04-x64" }])),
            "/v2/tags" => list("tags", json!([])),
            "/v2/vpcs" if !self.may_read_networks => error(403, "forbidden"),
            "/v2/vpcs" => list("vpcs", json!(self.networks)),
            "/v2/droplets" => list("droplets", json!([])),
            _ => error(404, "not_found"),
        }
    }
}

async fn connected() -> laravel::Result<(User, Team)> {
    let (user, team) = support::owner().await?;
    create!(DigitaloceanAccount {
        team_id: team.id,
        token: ApiToken(format!("dop_v1_{}", "0".repeat(64))),
        token_changed_at: laravel::now().timestamp(),
    })
    .await?;
    Ok((user, team))
}

fn order() -> Value {
    json!({
        "attempt": laravel::str::uuid(), "region": "nyc3", "image": "ubuntu-24-04-x64", "web_server": "nginx",
        "database_kind": "mysql", "database_version": "9.7",
        "app": { "name": "app-1", "size": "s-2gb", "price_monthly": "12.0" },
        "database": { "name": "db-1", "size": "s-4gb", "price_monthly": "24.0" },
    })
}

async fn press(app: &Application, user: &User, order: &Value) -> TestResponse {
    app.post("/server-pairs").signed_in_as(user).json(order).await
}

async fn pair() -> laravel::Result<ServerPair> {
    ServerPair::query().first_or_fail().await
}

async fn halves(pair: &ServerPair) -> laravel::Result<(Server, Server)> {
    Ok((
        Server::find_or_fail(pair.app_server_id).await?,
        Server::find_or_fail(pair.database_server_id).await?,
    ))
}

async fn droplet(server: &Server) -> laravel::Result<Droplet> {
    Ok(Droplet::for_server(server.id).await?.unwrap())
}

#[laravel::test(app=panel)]
async fn both_servers_are_made_once_and_ask_for_one_network(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let cloud = DigitalOcean::start();
    let (user, _) = connected().await?;
    let order = order();
    let project = Project::query().first_or_fail().await?;
    for _ in 0..2 {
        press(&app, &user, &order)
            .await
            .assert_redirect_to(format!("/projects/{}", project.public_id));
    }
    assert_eq!(ServerPair::query().count().await?, 1);
    assert_eq!(Server::query().count().await?, 2);
    queue.assert_pushed_times::<CreateDroplet>(2);
    assert!(cloud.asked().is_empty(), "the jobs ask, not the request");

    let pair = pair().await?;
    let (web, data) = halves(&pair).await?;
    assert_eq!((web.role, data.role), (ServerRole::App, ServerRole::Database));
    assert_eq!((web.name.as_str(), data.name.as_str()), ("app-1", "db-1"));
    assert_eq!(web.web_server, app::models::WebServer::Nginx);
    for server in [&web, &data] {
        let made = droplet(server).await?;
        assert_eq!(made.network_id.as_deref(), Some(NETWORK));
        droplets::advance(made.id).await?;
        // The next look finds nothing left to ask.
        droplets::advance(made.id).await?;
        let made = droplet(server).await?;
        assert_eq!(made.state, DropletState::Active);
        assert_eq!(made.joined_network_id.as_deref(), Some(NETWORK));
        assert!(made.made_at.is_some());
    }
    let asked = cloud.asked();
    assert_eq!(asked.len(), 2);
    assert!(asked.iter().all(|body| body["vpc_uuid"] == NETWORK));

    let page = app
        .get(format!("/projects/{}", project.public_id))
        .acting_as(&user)
        .await;
    page.assert_inertia()
        .equals("making.0.state", "making")
        .equals("making.0.kind", "mysql")
        .equals("making.0.shares_network", true)
        .equals("making.0.app.name", "app-1")
        .equals("making.0.app.steps.1.status", "ok")
        .equals("making.0.app.steps.2.status", "running")
        .equals("making.0.database.steps.10.label", "Install MySQL 9.7")
        .equals("making.0.database.steps.10.status", "pending");
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_region_without_a_network_leaves_the_choice_to_digitalocean(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let cloud = DigitalOcean::start();
    cloud.set(|cloud| cloud.networks.truncate(2));
    let (user, _) = connected().await?;
    press(&app, &user, &order()).await.assert_redirect();
    let (web, data) = halves(&pair().await?).await?;
    for server in [&web, &data] {
        droplets::advance(droplet(server).await?.id).await?;
        // What DigitalOcean chose is what counts afterwards.
        assert_eq!(droplet(server).await?.joined_network_id.as_deref(), Some(NETWORK));
    }
    assert!(cloud.asked().iter().all(|body| body.get("vpc_uuid").is_none()));
    Ok(())
}

#[laravel::test(app=panel)]
async fn an_order_that_cannot_work_makes_nothing(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let cloud = DigitalOcean::start();
    let (user, team) = connected().await?;
    let changed = |path: &str, value: Value| {
        let mut order = order();
        *order.pointer_mut(path).unwrap() = value;
        order
    };
    for (path, value, field) in [
        ("/database/name", json!("app-1"), "database.name"),
        ("/app/name", json!("App 1"), "app.name"),
        ("/app/price_monthly", json!("11.0"), "app.size"),
        ("/database/price_monthly", json!("12.0"), "database.size"),
        ("/database/size", json!("s-8gb"), "database.size"),
        ("/database_kind", json!("oracle"), "database_kind"),
        ("/database_version", json!("5.7"), "database_version"),
        ("/region", json!("nyc2"), "region"),
    ] {
        press(&app, &user, &changed(path, value))
            .await
            .assert_status(422)
            .assert_invalid(&[field]);
    }
    app.travel(1.minute());
    // MySQL stands beside the PostgreSQL that every database server has.
    let mut small = order();
    small["database"] = json!({ "name": "db-1", "size": "s-1gb", "price_monthly": "6.0" });
    press(&app, &user, &small).await.assert_status(422);
    cloud.set(|cloud| cloud.may_read_networks = false);
    press(&app, &user, &order()).await.assert_status(422);
    cloud.set(|cloud| cloud.may_read_networks = true);
    assert_eq!(Server::query().count().await?, 0);

    small["database_kind"] = json!("postgresql");
    small["database_version"] = json!("17");
    press(&app, &user, &small).await.assert_redirect();
    let (_, data) = halves(&pair().await?).await?;
    assert_eq!(data.postgres_version, 17);

    let viewer = User::factory().create().current_team_id(team.id).await?;
    let role = TeamRole::Viewer;
    viewer.teams().attach((team.id, joined!(Membership { role }))).await?;
    press(&app, &viewer, &order()).await.assert_forbidden();
    assert_eq!(ServerPair::query().count().await?, 1);
    Ok(())
}

#[laravel::test(app=panel)]
async fn one_server_fails_and_the_other_goes_on(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let cloud = DigitalOcean::start();
    cloud.set(|cloud| cloud.refuses = Some("db-1"));
    let (user, team) = connected().await?;
    press(&app, &user, &order()).await.assert_redirect();
    let made = pair().await?;
    let (web, data) = halves(&made).await?;
    for server in [&web, &data] {
        droplets::advance(droplet(server).await?.id).await?;
    }
    assert_eq!(droplet(&web).await?.state, DropletState::Active);
    assert_eq!(droplet(&data).await?.state, DropletState::Failed);

    let project = Project::find_or_fail(web.project_id).await?;
    let url = format!("/projects/{}", project.public_id);
    let page = app.get(&url).acting_as(&user).await;
    page.assert_inertia()
        .equals("making.0.shares_network", Value::Null)
        .equals("making.0.app.failure", Value::Null)
        .equals("making.0.database.failure.part", "droplet")
        .equals("making.0.database.failure.may_still_run", false)
        .equals("making.0.database.failure.similar", Value::Null)
        .equals("making.0.database.steps.0.status", "failed");

    // A droplet that only looks like one of the two: the card says which one, and the answer names it.
    let retry = format!("/servers/{}/droplet", data.public_id);
    let failed = droplet(&data).await?;
    let similar = async |problem: DropletProblem, number: Option<i64>, maybe_created: bool| {
        update!(Droplet::query().filter(Droplet::id.eq(failed.id)) {
            problem: Some(problem),
            droplet_id: number,
            maybe_created,
        })
        .await
    };
    similar(DropletProblem::Similar, Some(77), true).await?;
    app.get(&url)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("making.0.database.failure.similar", 77);
    app.post(&retry)
        .signed_in_as(&user)
        .from(&url)
        .json(json!({ "another": true, "droplet": 78 }))
        .await
        .assert_invalid(&["droplet"]);
    assert_eq!(droplet(&data).await?.state, DropletState::Failed);
    similar(failed.problem.unwrap(), None, false).await?;

    // Trying again is for that one alone, and stays on the page.
    app.post(&retry)
        .signed_in_as(&user)
        .from(&url)
        .await
        .assert_redirect_to(&url);
    queue.assert_pushed_times::<CreateDroplet>(3);
    assert_eq!(droplet(&data).await?.state, DropletState::Checking);

    ConnectToken::for_server(web.id).await?.unwrap().delete().await?;
    let mut stopped = Server::find_or_fail(web.id).await?;
    update!(stopped {
        status: ServerStatus::Failed,
        host_key: Some("pinned"),
        ip_address: IpAddr::from([203, 0, 113, 11]),
        provision_error: Some("apt is locked."),
    })
    .await?;
    let page = app.get(&url).acting_as(&user).await;
    page.assert_inertia()
        .equals("making.0.app.failure.part", "setup")
        .equals("making.0.app.failure.detail", "apt is locked.");
    let viewer = User::factory()
        .recycle(&team)
        .with_role(TeamRole::Viewer)
        .create()
        .await?;
    app.get(&url)
        .acting_as(&viewer)
        .await
        .assert_inertia()
        .equals("making.0.app.failure.part", "setup")
        .equals("making.0.app.failure.detail", "An owner or admin can see why.");
    app.post(format!("/servers/{}/provision", web.public_id))
        .signed_in_as(&user)
        .from(&url)
        .json(json!({ "stay": true }))
        .await
        .assert_redirect_to(&url);

    cloud.set(|cloud| cloud.refuses = None);
    droplets::advance(droplet(&data).await?.id).await?;
    assert_eq!(droplet(&data).await?.state, DropletState::Active);
    let names: Vec<_> = cloud.asked().iter().map(|body| body["name"].clone()).collect();
    assert_eq!(names, ["app-1", "db-1", "db-1"]);
    assert_eq!(cloud.asked()[2]["vpc_uuid"], NETWORK);
    Ok(())
}

#[laravel::test(app=panel)]
async fn other_settings_for_a_failed_server_keep_the_pair(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let cloud = DigitalOcean::start();
    cloud.set(|cloud| cloud.refuses = Some("db-1"));
    let (user, team) = connected().await?;
    press(&app, &user, &order()).await.assert_redirect();
    let (web, data) = halves(&pair().await?).await?;
    droplets::advance(droplet(&data).await?.id).await?;
    let elsewhere = create!(Project {
        team_id: team.id,
        name: "Elsewhere"
    })
    .await?;

    let again = |change: Value| {
        let mut order = json!({ "attempt": laravel::str::uuid(), "name": "db-2", "region": "nyc3", "size": "s-2gb",
            "image": "ubuntu-24-04-x64", "price_monthly": "12.0", "role": "database", "postgres_version": 18,
            "replaces": data.public_id, "project_id": elsewhere.public_id });
        for (key, value) in change.as_object().unwrap() {
            order[key] = value.clone();
        }
        order
    };
    for wrong in [
        json!({ "role": "app" }),
        json!({ "region": "ams3" }),
        json!({ "size": "s-1gb", "price_monthly": "6.0" }),
    ] {
        let response = app
            .post("/servers/droplets")
            .signed_in_as(&user)
            .json(again(wrong))
            .await;
        response.assert_status(422);
    }
    assert_eq!(pair().await?.database_server_id, data.id);

    let form = app
        .get(format!("/servers/create/digitalocean?replaces={}", data.public_id))
        .acting_as(&user)
        .await;
    form.assert_inertia()
        .equals("again.paired", true)
        .equals("pair_databases.0.kind", "mysql")
        .equals("pair_databases.0.suggested", "9.7")
        .equals("pair_databases.0.least_memory_mb", 2048)
        .equals("pair_databases.1.kind", "mariadb")
        .equals("pair_databases.1.suggested", "12.3")
        .equals("pair_databases.1.least_memory_mb", 1024)
        .equals("pair_databases.2.kind", "postgresql");

    let response = app
        .post("/servers/droplets")
        .signed_in_as(&user)
        .json(again(json!({})))
        .await;
    response.assert_redirect();
    let (still, new) = halves(&pair().await?).await?;
    assert_eq!((still.id, new.name.as_str()), (web.id, "db-2"));
    assert_eq!(new.project_id, web.project_id, "both stay in one project");
    assert_eq!(droplet(&new).await?.network_id.as_deref(), Some(NETWORK));
    assert!(Server::find(data.id).await?.is_none());
    Ok(())
}

/// Two servers that are ready, each with its own runner.
pub struct World {
    pub user: User,
    pub team: Team,
    pub web: Server,
    pub data: Server,
    pub remote: Two,
}

pub struct Two {
    pub app: FakeRemote,
    pub data: FakeRemote,
    pub data_id: u64,
}

impl Two {
    fn of(&self, server: &Server) -> &FakeRemote {
        if server.id == self.data_id {
            &self.data
        } else {
            &self.app
        }
    }
}

#[async_trait::async_trait]
impl Remote for Two {
    async fn scan_host_key(&self, _: &Server) -> Option<String> {
        None
    }
    async fn connect_with_timeout(&self, server: &Server, timeout: Option<Duration>) -> laravel::Result<Connection> {
        self.of(server).connect_with_timeout(server, timeout).await
    }
    fn health(&self) -> Arc<dyn HealthChecker> {
        self.app.health()
    }
    async fn panel_online(&self) -> bool {
        true
    }
    async fn answers_outside(&self, _: IpAddr) -> Option<bool> {
        None
    }
    async fn reaches(&self, _: std::net::SocketAddr) -> bool {
        true
    }
}

async fn ready_server(team: &Team, role: ServerRole, end: u8, network: Option<&str>) -> laravel::Result<Server> {
    let mut server = Server::factory().recycle(team).create().role(role).await?;
    update!(server {
        name: if role == ServerRole::App { "app-1" } else { "db-1" },
        ip_address: IpAddr::from([203, 0, 113, end]),
        private_ip_address: Some(IpAddr::from([10, 108, 0, end])),
        region: Some("nyc3"),
        host_key: "ssh-ed25519 AAAAexample",
        host_key_fingerprint: "SHA256:example",
        ssh_user: "sokmo",
        agent_private_key: ssh_keys::generate("sokmo@test")?.private_key,
        agent_version: "0.15.0",
    })
    .await?;
    create!(ServerMetric {
        server_id: server.id,
        captured_at: laravel::now(),
        mem_total_bytes: Some(4 * GIB),
        mem_used_bytes: Some(GIB),
    })
    .await?;
    create!(Droplet {
        team_id: team.id,
        server_id: server.id,
        attempt: laravel::str::uuid(),
        region: "nyc3",
        region_name: "New York 3",
        size: "s-4gb",
        image: "ubuntu-24-04-x64",
        price_monthly: "24.0",
        state: DropletState::Active,
        droplet_id: Some(i64::from(end)),
        joined_network_id: network,
    })
    .await?;
    Ok(server)
}

impl World {
    pub async fn new(kind: &str, version: &str, networks: [Option<&str>; 2]) -> laravel::Result<Self> {
        let (user, team) = support::owner().await?;
        let web = ready_server(&team, ServerRole::App, 11, networks[0]).await?;
        let data = ready_server(&team, ServerRole::Database, 12, networks[1]).await?;
        create!(ServerPair {
            team_id: team.id,
            user_id: Some(user.id),
            attempt: laravel::str::uuid(),
            app_server_id: web.id,
            database_server_id: data.id,
            database_kind: kind,
            database_version: version,
        })
        .await?;
        let remote = Two {
            app: FakeRemote::new(),
            data: FakeRemote::new(),
            data_id: data.id,
        };
        Ok(Self {
            user,
            team,
            web,
            data,
            remote,
        })
    }

    async fn postgres() -> laravel::Result<Self> {
        Self::new("postgresql", "18", [Some(NETWORK); 2]).await
    }

    pub async fn step(&self) -> laravel::Result<ServerPair> {
        let pair = pair().await?;
        Box::pin(server_pairs::advance(&self.remote, pair.id)).await?;
        ServerPair::find_or_fail(pair.id).await
    }

    /// What the database server was asked about its firewall.
    pub fn asked(&self) -> Vec<Value> {
        let history = self.remote.data.runner.history();
        let firewall = history.iter().filter(|command| command.key.starts_with("database."));
        firewall
            .map(|command| serde_json::from_slice(command.stdin.as_ref().unwrap()).unwrap())
            .collect()
    }

    pub fn probes(&self) -> Vec<String> {
        let history = self.remote.app.runner.history();
        history.iter().map(|command| command.script.clone()).collect()
    }
}

fn request(operation: &str, kind: &str, public: bool) -> Value {
    let (source, address) = if public {
        ("203.0.113.11", "203.0.113.12")
    } else {
        ("10.108.0.11", "10.108.0.12")
    };
    json!({ "operation": operation, "kind": kind, "source": source, "address": address, "public": public })
}

#[laravel::test]
async fn mysql_comes_first_and_then_the_proof(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let world = World::new("mysql", "9.7", [Some(NETWORK); 2]).await?;
    assert_eq!(world.step().await?.state, PairState::Making);
    queue.assert_pushed_times::<InstallDatabase>(1);
    // It waits while MySQL is installed, and asks only once.
    assert_eq!(world.step().await?.state, PairState::Making);
    queue.assert_pushed_times::<InstallDatabase>(1);
    assert!(world.asked().is_empty());

    update!(ServerDatabase::query().filter(ServerDatabase::server_id.eq(world.data.id)) {
        state: ProgramState::Ready,
    })
    .await?;
    let pair = world.step().await?;
    assert_eq!(
        (pair.state, pair.network),
        (PairState::Connected, Some(PairNetwork::Private))
    );
    assert_eq!(
        world.asked(),
        [request("open", "mysql", false), request("close", "mysql", false)]
    );
    let probes = world.probes();
    assert_eq!(probes.len(), 1);
    assert!(probes[0].contains("(\"10.108.0.12\",3306)"), "{}", probes[0]);
    assert!(pair.opening.is_none() && pair.claimed_until.is_none());

    // Done is done.
    world.step().await?;
    assert_eq!(world.probes().len(), 1);
    let project = Project::find_or_fail(world.web.project_id).await?;
    let page = app
        .get(format!("/projects/{}", project.public_id))
        .acting_as(&world.user)
        .await;
    page.assert_inertia()
        .equals("making.0.state", "connected")
        .equals("making.0.network", "private")
        .equals("making.0.open", false);
    Ok(())
}

#[laravel::test]
async fn a_pair_can_have_mariadb(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let world = World::new("mariadb", "12.3", [Some(NETWORK); 2]).await?;
    for mut server in [world.web.clone(), world.data.clone()] {
        update!(server {
            agent_version: "0.17.0"
        })
        .await?;
    }
    assert_eq!(world.step().await?.state, PairState::Making);
    queue.assert_pushed_times::<InstallDatabase>(1);
    let added = ServerDatabase::query().first_or_fail().await?;
    assert_eq!((added.kind.as_str(), added.version.as_str()), ("mariadb", "12.3"));
    update!(ServerDatabase::query().filter(ServerDatabase::server_id.eq(world.data.id)) {
        state: ProgramState::Ready,
    })
    .await?;
    assert_eq!(world.step().await?.state, PairState::Connected);
    assert_eq!(
        world.asked(),
        [request("open", "mariadb", false), request("close", "mariadb", false)]
    );
    app.travel(1.minute());
    Ok(())
}

#[laravel::test]
async fn a_failed_installation_is_tried_again_by_a_person(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let world = World::new("mysql", "9.7", [Some(NETWORK); 2]).await?;
    world.step().await?;
    update!(ServerDatabase::query().filter(ServerDatabase::server_id.eq(world.data.id)) {
        state: ProgramState::Failed,
        error: Some("apt could not reach the packages."),
    })
    .await?;
    let failed = world.step().await?;
    assert_eq!(
        (failed.state, failed.problem),
        (PairState::Failed, Some(PairProblem::Database))
    );
    assert_eq!(failed.detail.as_deref(), Some("apt could not reach the packages."));

    let project = Project::find_or_fail(world.web.project_id).await?;
    let url = format!("/projects/{}", project.public_id);
    app.post(format!("/server-pairs/{}/connection", failed.public_id))
        .acting_as(&world.user)
        .from(&url)
        .await
        .assert_redirect_to(&url);
    assert_eq!(pair().await?.state, PairState::Making);
    let again = ServerDatabase::on(world.data.id).await?.unwrap();
    assert_eq!((again.state, again.error), (ProgramState::Installing, None));
    queue.assert_pushed_times::<ConnectServerPair>(1);

    let (stranger, _) = support::owner().await?;
    let response = app
        .post(format!("/server-pairs/{}/connection", failed.public_id))
        .acting_as(&stranger)
        .await;
    assert!(matches!(response.status().as_u16(), 403 | 404));
    Ok(())
}

#[laravel::test]
async fn two_networks_with_the_same_addresses_are_not_one(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for networks in [
        [Some(NETWORK), Some(OTHER_NETWORK)],
        [Some(NETWORK), None],
        [None, None],
    ] {
        let world = World::new("postgresql", "18", networks).await?;
        let pair = ServerPair::first_where(ServerPair::app_server_id.eq(world.web.id))
            .await?
            .unwrap();
        Box::pin(server_pairs::advance(&world.remote, pair.id)).await?;
        let pair = ServerPair::find_or_fail(pair.id).await?;
        assert_eq!(
            (pair.state, pair.network),
            (PairState::Connected, Some(PairNetwork::Encrypted))
        );
        let asked = world.asked();
        let opened = asked.iter().filter(|request| request["operation"] != "prove");
        assert!(opened.into_iter().all(|request| request["public"] == true));
        assert!(world.probes().last().unwrap().contains("(\"203.0.113.12\",5432)"));
    }
    Ok(())
}

#[laravel::test]
async fn a_private_network_that_carries_nothing_gives_way_to_encryption(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = World::postgres().await?;
    world.remote.app.runner.on_script("10.108.0.12", FakeResponse::exit(1));
    let pair = world.step().await?;
    assert_eq!(
        (pair.state, pair.network),
        (PairState::Connected, Some(PairNetwork::Encrypted))
    );
    let all = [("open", false), ("close", false), ("open", true), ("close", true)];
    assert_eq!(
        world.asked(),
        all.map(|(operation, public)| request(operation, "postgresql", public))
    );
    Ok(())
}

#[laravel::test]
async fn an_app_server_that_gets_nowhere_is_never_called_connected(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = World::postgres().await?;
    world.remote.app.runner.on_key("database.probe", FakeResponse::exit(1));
    let pair = world.step().await?;
    assert_eq!(
        (pair.state, pair.problem),
        (PairState::Failed, Some(PairProblem::Unreachable))
    );
    assert_eq!(pair.network, None);
    assert_eq!(world.asked().last(), Some(&request("close", "postgresql", true)));
    assert!(pair.opening.is_none());
    Ok(())
}

#[laravel::test]
async fn an_agent_that_does_not_know_the_question_is_no_proof(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = World::postgres().await?;
    let unknown = FakeResponse::exit(1).stderr("Error: Invalid database request");
    world.remote.data.runner.on_key("database.open", unknown);
    let pair = world.step().await?;
    assert_eq!(
        (pair.state, pair.problem),
        (PairState::Failed, Some(PairProblem::Agent))
    );
    assert!(world.probes().is_empty() && pair.opening.is_none());
    assert_eq!(
        world.asked().len(),
        1,
        "it opened nothing, so there is nothing to close"
    );
    Ok(())
}

#[laravel::test]
async fn a_firewall_that_stays_open_is_closed_later(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut world = World::postgres().await?;
    world.remote.data.runner.on_key("database.close", FakeResponse::exit(1));
    let open = world.step().await?;
    assert_eq!(open.state, PairState::Connected);
    assert!(open.opening.is_some());
    // Without the panel nobody would close it.
    let refused = server_removal::remove(&world.user, &world.web, Some("app-1"), None).await;
    assert!(
        refused
            .unwrap_err()
            .downcast_ref::<laravel::validation::InvalidInput>()
            .is_some()
    );

    world.remote.data.runner = FakeRunner::new();
    let closed = world.step().await?;
    assert_eq!((closed.state, closed.opening.is_none()), (PairState::Connected, true));
    assert_eq!(world.asked(), [request("close", "postgresql", false)]);
    server_removal::remove(&world.user, &world.web, Some("app-1"), None).await?;
    assert!(ServerPair::find(closed.id).await?.is_none());
    assert!(Server::find(world.data.id).await?.is_some());
    Ok(())
}

#[laravel::test]
async fn a_site_that_came_first_keeps_its_way_through(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = World::postgres().await?;
    let mut site = Site::factory()
        .recycle(&world.team)
        .recycle(&world.web)
        .create()
        .await?;
    update!(site {
        server_id: world.web.id,
        database: "server",
        database_server_id: Some(world.data.id)
    })
    .await?;
    let pair = world.step().await?;
    assert_eq!(pair.state, PairState::Connected);
    assert_eq!(world.asked(), [request("open", "postgresql", false)]);
    assert!(pair.opening.is_none());
    Ok(())
}

#[laravel::test]
async fn it_waits_for_both_servers_and_for_whoever_works_on_it(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mut world = World::postgres().await?;
    let mut data = Server::find_or_fail(world.data.id).await?;
    update!(data {
        status: ServerStatus::Provisioning
    })
    .await?;
    assert_eq!(world.step().await?.state, PairState::Making);
    server_pairs::server_ready(world.data.id).await;
    server_pairs::follow_up().await?;
    queue.assert_pushed::<ConnectServerPair>();
    update!(data {
        status: ServerStatus::Ready
    })
    .await?;

    let mut pair = pair().await?;
    update!(pair {
        claimed_until: Some(laravel::now().timestamp().plus(1.minute()))
    })
    .await?;
    assert_eq!(world.step().await?.state, PairState::Making);
    assert!(world.asked().is_empty());
    update!(pair {
        claimed_until: None::<laravel::time::Timestamp>
    })
    .await?;

    world.remote.data = FakeRemote::new().refusing("Connection timed out");
    let failed = world.step().await?;
    assert_eq!(
        (failed.state, failed.problem),
        (PairState::Failed, Some(PairProblem::Server))
    );
    assert_eq!(failed.detail.as_deref(), Some("Sokmo could not connect to db-1."));
    Ok(())
}

/// The database server is ready first, and its page can add a program too.
#[laravel::test]
async fn a_pair_that_waits_keeps_its_choice(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let world = World::new("mariadb", "12.3", [Some(NETWORK); 2]).await?;
    for mut server in [world.web.clone(), world.data.clone()] {
        update!(server {
            agent_version: "0.17.0"
        })
        .await?;
    }
    let url = format!("/servers/{}/databases", world.data.public_id);
    for (kind, version, field) in [("mysql", "9.7", "kind"), ("mariadb", "11.8", "version")] {
        let refused = app
            .post(url.as_str())
            .acting_as(&world.user)
            .json(json!({ "kind": kind, "version": version }))
            .await;
        refused.assert_status(422);
        let reason = refused.json()["errors"][field][0]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        assert!(reason.starts_with("db-1 waits for MariaDB 12.3"), "{reason}");
    }
    queue.assert_nothing_pushed();
    let page = app.get("/sites/create").acting_as(&world.user).await;
    let page = page.assert_inertia();
    let refusal = page.prop("database_servers.0.databases.refusals.mysql");
    assert!(refusal.is_some_and(Value::is_string));

    page.equals(
        "database_servers.0.databases.reserved",
        json!({ "kind": "mariadb", "version": "12.3" }),
    );

    // The same choice is what the pair wants.
    app.post(url.as_str())
        .acting_as(&world.user)
        .from(&url)
        .json(json!({ "kind": "mariadb", "version": "12.3" }))
        .await
        .assert_redirect();
    queue.assert_pushed_times::<InstallDatabase>(1);
    Ok(())
}

/// Such as after a failure, when the server's page offers every program again.
#[laravel::test]
async fn a_pair_never_asks_for_a_program_that_is_not_there(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut world = World::new("mariadb", "12.3", [Some(NETWORK); 2]).await?;
    update!(world.web {
        agent_version: "0.17.0"
    })
    .await?;
    create!(ServerDatabase {
        server_id: world.data.id,
        kind: "mysql",
        version: "9.7",
        state: ProgramState::Ready,
        actor: "Alex",
    })
    .await?;
    let failed = world.step().await?;
    assert_eq!(
        (failed.state, failed.problem),
        (PairState::Failed, Some(PairProblem::Database))
    );
    let reason = "MySQL is on this server already. A server has MySQL or MariaDB, not both.";
    assert_eq!(failed.detail.as_deref(), Some(reason));
    assert!(world.asked().is_empty());
    let again = app
        .post(format!("/server-pairs/{}/connection", failed.public_id))
        .acting_as(&world.user)
        .json(json!({}))
        .await;
    again.assert_status(422);
    assert_eq!(again.json()["errors"]["pair"][0], reason);

    // Another version of the same program connects as well, and the pair says which one it is.
    update!(ServerDatabase::query().filter(ServerDatabase::server_id.eq(world.data.id)) {
        kind: "mariadb",
        version: "11.8",
    })
    .await?;
    update!(ServerPair::query().filter(ServerPair::id.eq(failed.id)) { state: PairState::Making }).await?;
    let pair = world.step().await?;
    assert_eq!(
        (pair.state, pair.database_version.as_str()),
        (PairState::Connected, "11.8")
    );
    Ok(())
}

/// The care of the server finds out how the installation ended, so the pair is not over before that.
#[laravel::test]
async fn a_pair_waits_while_nobody_knows_how_the_installation_ended(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = World::new("mysql", "9.7", [Some(NETWORK); 2]).await?;
    let mut added = create!(ServerDatabase {
        server_id: world.data.id,
        kind: "mysql",
        version: "9.7",
        state: ProgramState::Unclear,
        error: Some("Sokmo could not reach db-1 for two hours."),
        job_id: Some(laravel::str::uuid7()),
        actor: "Alex",
    })
    .await?;
    let waits = world.step().await?;
    assert_eq!((waits.state, waits.problem), (PairState::Making, None));
    let project = Project::find_or_fail(world.web.project_id).await?;
    let page = app
        .get(format!("/projects/{}", project.public_id))
        .acting_as(&world.user)
        .await;
    let page = page.assert_inertia();
    let steps = page.prop("making.0.database.steps").and_then(Value::as_array).unwrap();
    // Nothing runs that the panel knows of.
    assert_eq!(steps.last().unwrap()["status"], "pending");
    assert_eq!(steps.last().unwrap().get("started_at"), None);
    page.equals("making.0.unclear", true);

    update!(added {
        state: ProgramState::Ready,
        error: None::<String>,
    })
    .await?;
    assert_eq!(world.step().await?.state, PairState::Connected);
    Ok(())
}

/// The connection would work, and the first site with MariaDB would not.
#[laravel::test]
async fn both_servers_of_a_pair_need_an_agent_that_knows_the_program(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut world = World::new("mariadb", "12.3", [Some(NETWORK); 2]).await?;
    create!(ServerDatabase {
        server_id: world.data.id,
        kind: "mariadb",
        version: "12.3",
        state: ProgramState::Ready,
        actor: "Alex",
    })
    .await?;
    update!(world.data {
        agent_version: "0.17.0"
    })
    .await?;
    let failed = world.step().await?;
    assert_eq!(failed.state, PairState::Failed);
    let detail = failed.detail.unwrap_or_default();
    assert!(
        detail.starts_with("MariaDB needs sokmo-agent 0.17.0 or later, and app-1 has 0.15.0."),
        "{detail}"
    );
    assert!(world.asked().is_empty());
    let project = Project::find_or_fail(world.web.project_id).await?;
    let page = app
        .get(format!("/projects/{}", project.public_id))
        .acting_as(&world.user)
        .await;
    page.assert_inertia()
        .equals("making.0.problem", "app_agent")
        .equals("making.0.message", "Check the agent on the app server first.");

    update!(world.web {
        agent_version: "0.17.0"
    })
    .await?;
    app.post(format!("/server-pairs/{}/connection", failed.public_id))
        .acting_as(&world.user)
        .await
        .assert_redirect();
    assert_eq!(world.step().await?.state, PairState::Connected);
    Ok(())
}

/// A server that has just come has no version in the panel yet.
#[laravel::test]
async fn a_pair_asks_an_app_server_for_the_version_that_nobody_wrote_down(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let version = |version: &str| FakeResponse::ok().stdout(format!("sokmo-agent {version} protocol 1 configured"));
    for (answer, says, state) in [
        (version("0.16.0"), Some("0.16.0"), PairState::Failed),
        (FakeResponse::exit(1), None, PairState::Failed),
        // No answer at all: this one is more than the panel reads.
        (FakeResponse::ok().stdout("x".repeat(9 << 20)), None, PairState::Failed),
        (version("0.17.0"), Some("0.17.0"), PairState::Connected),
    ] {
        ServerPair::query().delete().await?;
        let mut world = World::new("mariadb", "12.3", [Some(NETWORK); 2]).await?;
        create!(ServerDatabase {
            server_id: world.data.id,
            kind: "mariadb",
            version: "12.3",
            state: ProgramState::Ready,
            actor: "Alex",
        })
        .await?;
        update!(world.web {
            agent_version: None::<String>
        })
        .await?;
        world.remote.app.runner.on_key("agent.version", answer);
        let pair = world.step().await?;
        assert_eq!(pair.state, state, "{says:?} {:?}", pair.detail);
        assert_eq!(Server::find_or_fail(world.web.id).await?.agent_version.as_deref(), says);
        if state == PairState::Failed {
            assert_eq!(pair.problem, Some(PairProblem::AppAgent));
            let detail = pair.detail.unwrap_or_default();
            let reason = says.map_or(
                "app-1 did not say which agent it has.",
                |_| "MariaDB needs sokmo-agent 0.17.0 or later, and app-1 has 0.16.0.",
            );
            assert!(detail.starts_with(reason), "{detail}");
            assert!(world.asked().is_empty());
        }
    }
    Ok(())
}

/// The panel before this one asked for another version than the server has.
#[laravel::test]
async fn a_pair_takes_the_version_that_is_half_there(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = World::new("mariadb", "12.3", [Some(NETWORK); 2]).await?;
    update!(Server::query() {
        agent_version: "0.17.0"
    })
    .await?;
    let added = create!(ServerDatabase {
        server_id: world.data.id,
        kind: "mariadb",
        version: "12.3",
        state: ProgramState::Installing,
        job_id: Some(laravel::str::uuid7()),
        actor: "Alex",
    })
    .await?;
    let runner = support::backups::server("0.17.0");
    let refused = json!({
        "answer": "job", "id": laravel::str::uuid7(), "kind": "install_database", "state": "failed",
        "step": "installing", "started_at": 1, "updated_at": 2, "finished_at": 2, "bytes": 0,
        "problem": "postgres_refused"
    });
    runner.on_key("job.status", FakeResponse::ok().stdout(refused.to_string()));
    let half = json!([{ "kind": "mariadb", "version": "11.8", "unfinished": true }]);
    runner.on_key("database.status", FakeResponse::ok().stdout(half.to_string()));
    let mut running = refused.clone();
    running["state"] = "running".into();
    runner.on_key("job.start", FakeResponse::ok().stdout(running.to_string()));
    for _ in 0..3 {
        Box::pin(app::actions::database_programs::advance(
            &support::backups::remote(&runner),
            added.id,
        ))
        .await?;
    }
    let failed = world.step().await?;
    assert_eq!(
        (failed.state, failed.database_version.as_str()),
        (PairState::Failed, "11.8")
    );
    app.travel(1.hour());
    app.post(format!("/server-pairs/{}/connection", failed.public_id))
        .acting_as(&world.user)
        .await
        .assert_redirect();
    let again = ServerDatabase::on(world.data.id).await?.unwrap();
    assert_eq!(
        (again.state, again.version.as_str()),
        (ProgramState::Installing, "11.8")
    );

    // The server said it only after the pair had failed.
    update!(ServerPair::query() {
        state: PairState::Failed,
        problem: Some(PairProblem::Database),
        database_version: "12.3",
    })
    .await?;
    update!(ServerDatabase::query() {
        state: ProgramState::Failed,
        finished_at: Some(laravel::now().timestamp()),
    })
    .await?;
    app.post(format!("/server-pairs/{}/connection", failed.public_id))
        .acting_as(&world.user)
        .await
        .assert_redirect();
    let again = ServerDatabase::on(world.data.id).await?.unwrap();
    assert_eq!(
        (again.state, again.version.as_str()),
        (ProgramState::Installing, "11.8")
    );
    // The page says it at once.
    let pair = ServerPair::of(world.data.id).await?.unwrap();
    assert_eq!(
        (pair.state, pair.database_version.as_str()),
        (PairState::Making, "11.8")
    );
    Ok(())
}
