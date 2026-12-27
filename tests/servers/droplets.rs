//! Creating droplets. DigitalOcean is a fake with the answers from its API documentation: nothing
//! here can reach the real one.

use crate::support;

use std::sync::{Arc, Mutex};

use crate::support::SignsIn as _;
use app::actions::droplets;
use app::jobs::{CreateDroplet, ProvisionServer};
use app::models::{
    ApiToken, AuditLog, ConnectToken, DigitaloceanAccount, Droplet, DropletProblem, DropletState, Membership, Server,
    ServerStatus, SshKey, TeamRole, User, WebServer,
};
use app::services::ssh_keys;
use laravel::http::client::{self, FakeResponse, HttpFake, Request};
use laravel::model::{create, joined, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;

const TOKEN: &str = "dop_v1_0000000000000000000000000000000000000000000000000000000000abcd";
const FORM: &str = "/servers/create/digitalocean";
const ADDRESS: &str = "203.0.113.4";

fn panel() -> Application {
    app::testing::configure()
        .with_env("APP_URL", "https://panel.test")
        .create()
}

/// What the fake answers to the next request that creates a droplet.
#[derive(Clone, Copy)]
enum Create {
    Works,
    Answers(u16, &'static str, &'static str),
    /// Makes the droplet, then the answer gets lost.
    WorksUnheard,
    /// The request itself gets lost.
    Lost,
}

struct Cloud {
    create: Create,
    /// Every read answers this instead.
    reads: Option<(u16, &'static str, &'static str)>,
    /// A path that answers 403.
    forbidden: Option<&'static str>,
    active: bool,
    tagged: bool,
    droplets: Vec<Value>,
}

struct DigitalOcean {
    http: HttpFake,
    cloud: Arc<Mutex<Cloud>>,
}

impl DigitalOcean {
    fn start() -> Self {
        let cloud = Arc::new(Mutex::new(Cloud {
            create: Create::Works,
            reads: None,
            forbidden: None,
            active: false,
            tagged: true,
            droplets: Vec::new(),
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

    fn made(&self) -> usize {
        self.cloud.lock().unwrap().droplets.len()
    }

    fn asked(&self) -> usize {
        self.http
            .sent()
            .iter()
            .filter(|request| request.method() == "POST")
            .count()
    }

    fn body(&self) -> Value {
        let sent = self.http.sent();
        sent.iter()
            .rfind(|request| request.method() == "POST")
            .unwrap()
            .data()
            .clone()
    }
}

fn error(status: u16, id: &str, message: &str) -> FakeResponse {
    client::response()
        .status(status)
        .json(json!({ "id": id, "message": message }))
}

fn size(slug: &str, memory: u32, price: Value, regions: &[&str]) -> Value {
    json!({ "slug": slug, "memory": memory, "vcpus": 1, "disk": 25, "transfer": 1.0, "price_monthly": price,
        "price_hourly": 0.00743999984115362, "regions": regions, "available": true, "description": "Basic" })
}

impl Cloud {
    fn answer(&mut self, request: &Request) -> FakeResponse {
        assert!(request.has_header("authorization", &format!("Bearer {TOKEN}")));
        let url = request.url().to_string();
        let path = url.trim_start_matches("https://api.digitalocean.com");
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        if request.method() == "POST" {
            assert_eq!(path, "/v2/droplets");
            return self.create(&request.data().clone());
        }
        if let Some((status, id, message)) = self.reads {
            return error(status, id, message);
        }
        if self.forbidden == Some(path) {
            return error(403, "forbidden", "You do not have permission to perform this action.");
        }
        let second = query.split('&').any(|part| part == "page=2");
        let page = |key: &str, first: Value, next: Value| {
            let links = if second {
                json!({ "pages": { "first": format!("https://api.digitalocean.com{path}?page=1") } })
            } else {
                json!({ "pages": { "next": format!("https://api.digitalocean.com{path}?page=2&per_page=200") } })
            };
            let rows = if second { next } else { first };
            client::response().json(json!({ key: rows, "links": links, "meta": { "total": 4 } }))
        };
        match path {
            "/v2/regions" => page(
                "regions",
                json!([
                    { "name": "New York 3", "slug": "nyc3", "available": true, "features": [], "sizes": [] },
                    { "name": "New York 2", "slug": "nyc2", "available": false, "features": [], "sizes": [] },
                ]),
                json!([
                    { "name": "Amsterdam 3", "slug": "ams3", "available": true, "features": [], "sizes": [] },
                    { "name": "Empty 1", "slug": "emp1", "available": true, "features": [], "sizes": [] },
                ]),
            ),
            "/v2/sizes" => {
                let mut sold_out = size("s-sold-out", 2048, json!(1), &["nyc3"]);
                sold_out["available"] = json!(false);
                let mut gpu = size("gpu-1", 2048, json!(2), &["nyc3"]);
                gpu["gpu_info"] = json!({ "count": 1 });
                page(
                    "sizes",
                    json!([
                        size("s-1vcpu-2gb", 2048, json!(10.0), &["nyc3", "nyc2"]),
                        size("s-1vcpu-512mb", 512, json!(4.0), &["nyc3"]),
                        sold_out,
                        gpu,
                    ]),
                    json!([size("s-1vcpu-1gb", 1024, json!(5.0), &["ams3", "nyc3"])]),
                )
            }
            "/v2/images" => page(
                "images",
                json!([{ "slug": "ubuntu-22-04-x64" }, { "slug": null }]),
                json!([{ "slug": "ubuntu-24-04-x64" }, { "slug": "ubuntu-26-04-x64" }]),
            ),
            "/v2/tags" => client::response().json(json!({ "tags": [], "links": {}, "meta": { "total": 0 } })),
            "/v2/droplets" => {
                let value = |key: &str| {
                    query
                        .split('&')
                        .find_map(|part| part.strip_prefix(key)?.strip_prefix('='))
                };
                let rows: Vec<_> = self
                    .droplets
                    .iter()
                    .filter(|droplet| {
                        value("tag_name").is_none_or(|tag| droplet["tags"].as_array().unwrap().contains(&json!(tag)))
                            && value("name").is_none_or(|name| droplet["name"] == name)
                    })
                    .map(|droplet| self.view(droplet))
                    .collect();
                client::response().json(json!({ "droplets": rows, "links": {}, "meta": { "total": rows.len() } }))
            }
            _ => {
                let id = path.trim_start_matches("/v2/droplets/");
                match self
                    .droplets
                    .iter()
                    .find(|droplet| droplet["id"].as_i64() == id.parse().ok())
                {
                    Some(droplet) => client::response().json(json!({ "droplet": self.view(droplet) })),
                    None => error(404, "not_found", "The resource you were accessing could not be found."),
                }
            }
        }
    }

    fn view(&self, droplet: &Value) -> Value {
        let mut droplet = droplet.clone();
        if self.active {
            droplet["status"] = json!("active");
            droplet["networks"]["v4"] = json!([
                { "ip_address": "10.128.192.124", "netmask": "255.255.0.0", "gateway": null, "type": "private" },
                { "ip_address": ADDRESS, "netmask": "255.255.255.0", "gateway": "203.0.113.1", "type": "public" },
            ]);
        }
        droplet
    }

    fn create(&mut self, body: &Value) -> FakeResponse {
        if let Create::Answers(status, id, message) = self.create {
            return error(status, id, message);
        }
        if !matches!(self.create, Create::Lost) {
            let tags = if self.tagged { body["tags"].clone() } else { json!([]) };
            self.droplets.push(json!({
                "id": 3164444 + self.droplets.len(), "name": body["name"], "status": "new", "tags": tags,
                "size_slug": body["size"], "region": { "slug": body["region"], "name": "New York 3" },
                "created_at": laravel::now().timestamp().to_string(), "networks": { "v4": [], "v6": [] },
            }));
        }
        match self.create {
            Create::Works => client::response().status(202).json(json!({
                "droplet": self.droplets.last(),
                "links": { "actions": [{ "id": 7515, "rel": "create", "href": "https://api.digitalocean.com/v2/actions/7515" }] },
            })),
            _ => error(504, "gateway_timeout", "Timed out."),
        }
    }
}

async fn connected() -> laravel::Result<User> {
    let (user, team) = support::owner().await?;
    account(team.id).await?;
    Ok(user)
}

async fn account(team_id: u64) -> laravel::Result<DigitaloceanAccount> {
    create!(DigitaloceanAccount {
        team_id,
        token: ApiToken(TOKEN.to_owned()),
        token_changed_at: laravel::now().timestamp(),
    })
    .await
}

fn order() -> Value {
    json!({ "attempt": laravel::str::uuid(), "name": "web-1", "region": "nyc3", "size": "s-1vcpu-1gb",
        "image": "ubuntu-24-04-x64", "price_monthly": "5.0", "role": "app_database", "postgres_version": 18 })
}

async fn press(app: &Application, user: &User, order: &Value) -> TestResponse {
    app.post("/servers/droplets").signed_in_as(user).json(order).await
}

/// Presses the button, and returns the server and its droplet.
async fn start(app: &Application, user: &User) -> laravel::Result<(Server, Droplet)> {
    press(app, user, &order()).await.assert_redirect();
    let droplet = Droplet::query().order_by(Droplet::id.desc()).first_or_fail().await?;
    Ok((Server::find_or_fail(droplet.server_id).await?, droplet))
}

async fn step(droplet: &Droplet) -> laravel::Result<Droplet> {
    Box::pin(droplets::advance(droplet.id)).await?;
    Droplet::find_or_fail(droplet.id).await
}

fn connect_path(body: &Value) -> String {
    let script = body["user_data"].as_str().unwrap();
    let (_, rest) = script.split_once("'https://panel.test").unwrap();
    rest.split_once('\'').unwrap().0.to_owned()
}

fn report(address: &str, root_keys: &[String]) -> Value {
    json!({ "hostname": "web-1", "ipv4": address, "ipv6": null, "ports": [22],
        "host_key": ssh_keys::generate("").unwrap().public_key.trim(), "root_keys": root_keys,
        "ram_mb": 961, "cpus": 1, "disk_mb": 24576, "free_mb": 20480, "ubuntu": true, "x86_64": true,
        "systemd": true, "container": false, "panel": true, "mirrors": true, "root_login": true, "installed": true })
}

async fn send_report(app: &Application, path: &str, source: &str, report: &Value) -> TestResponse {
    app.post(format!("{path}/report"))
        .header("x-forwarded-for", source)
        .header("x-forwarded-proto", "https")
        .json(report)
        .await
}

#[laravel::test(app=panel)]
async fn a_new_droplet_connects_itself_and_setup_starts(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let cloud = DigitalOcean::start();
    let user = connected().await?;
    let key = ssh_keys::generate("ada@laptop").unwrap().public_key;
    let fingerprint = ssh_keys::fingerprint(&key).unwrap();
    create!(SshKey {
        user_id: user.id,
        name: "Laptop",
        public_key: key.trim(),
        fingerprint: &fingerprint,
    })
    .await?;

    let (server, droplet) = start(&app, &user).await?;
    let page = format!("/servers/{}", server.public_id);
    assert_eq!(server.status, ServerStatus::Waiting);
    assert_eq!(server.size_label, "1024 MB · 1 vCPU · 25 GB");
    assert!(server.region.is_some());
    assert_eq!(cloud.asked(), 0, "the job asks, not the request");
    queue.assert_pushed_times::<CreateDroplet>(1);

    let droplet = step(&droplet).await?;
    assert_eq!(
        (droplet.state, droplet.droplet_id),
        (DropletState::Created, Some(3164444))
    );
    let body = cloud.body();
    assert_eq!(body["tags"], json!([droplet.tag()]));
    assert_eq!(
        (&body["name"], &body["region"], &body["size"], &body["image"]),
        (
            &json!("web-1"),
            &json!("nyc3"),
            &json!("s-1vcpu-1gb"),
            &json!("ubuntu-24-04-x64")
        )
    );
    let script = body["user_data"].as_str().unwrap();
    let blob = key.split_whitespace().nth(1).unwrap();
    assert!(script.contains(blob) && !script.contains("ada@laptop"));
    assert!(!script.contains(TOKEN) && !script.contains("PRIVATE KEY"));

    // A report before DigitalOcean named the address does not use up the command.
    let path = connect_path(&body);
    let facts = report(ADDRESS, &[fingerprint]);
    let early = send_report(&app, &path, ADDRESS, &facts).await;
    assert_eq!(
        early.json(),
        json!({ "proceed": false, "connected": false, "retryable": true })
    );
    assert!(Server::find_or_fail(server.id).await?.host_key.is_none());

    cloud.set(|cloud| cloud.active = true);
    let droplet = step(&droplet).await?;
    assert_eq!(droplet.state, DropletState::Active);
    assert_eq!(droplet.ip_address.unwrap().to_string(), ADDRESS);
    assert!(droplets::advance(droplet.id).await?.is_none());

    // Another machine with the address from the user data can't take the droplet's place.
    let other = send_report(&app, &path, "203.0.113.99", &report("203.0.113.99", &[])).await;
    assert_eq!(
        other.json(),
        json!({ "proceed": false, "connected": false, "retryable": false })
    );
    assert!(Server::find_or_fail(server.id).await?.host_key.is_none());

    let connected = send_report(&app, &path, ADDRESS, &facts).await;
    assert_eq!(
        connected.json(),
        json!({ "proceed": true, "connected": true, "retryable": false })
    );
    let server = Server::find_or_fail(server.id).await?;
    assert_eq!(server.status, ServerStatus::Provisioning);
    assert_eq!(server.ip_address.to_string(), ADDRESS);
    assert_eq!(server.host_key.as_deref(), facts["host_key"].as_str());
    queue.assert_pushed_times::<ProvisionServer>(1);
    send_report(&app, &path, ADDRESS, &facts).await.assert_status(404);
    // Nobody can have signed in on a server that Sokmo made a moment ago, and its setup goes on.
    let runner = support::FakeRemote::new().install(&app);
    let on_root = format!("sokmo:root-key {}", facts["root_keys"][0].as_str().unwrap());
    runner.on_key("provision.connect", sokmo_engine::FakeResponse::ok().stdout(on_root));
    runner.on_key("provision.packages", sokmo_engine::FakeResponse::exit(3));
    app.job(ProvisionServer::new(server)).await.assert_succeeded();
    assert_eq!(runner.keys(), ["provision.connect", "provision.packages"]);

    app.get(&page)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.droplet.state", "active")
        .equals("server.droplet.url", "https://cloud.digitalocean.com/droplets/3164444");
    assert_eq!(cloud.made(), 1);
    Ok(())
}

/// The droplet reports from its own address. Naming it is not enough, whatever other address the report has.
#[laravel::test(app=panel)]
async fn a_report_from_another_address_waits_for_the_owner(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let cloud = DigitalOcean::start();
    let user = connected().await?;
    let (server, droplet) = start(&app, &user).await?;
    let droplet = step(&droplet).await?;
    cloud.set(|cloud| cloud.active = true);
    step(&droplet).await?;
    let mut facts = report(ADDRESS, &[]);
    facts["ipv6"] = json!("2001:db8::7");
    let answer = send_report(&app, &connect_path(&cloud.body()), "2001:db8::7", &facts).await;
    assert_eq!(
        answer.json(),
        json!({ "proceed": false, "connected": true, "answer": true, "retryable": false })
    );
    let server = Server::find_or_fail(server.id).await?;
    assert_eq!(server.status, ServerStatus::Waiting);
    assert!(server.host_key.is_none());
    queue.assert_not_pushed::<ProvisionServer>();
    app.get(format!("/servers/{}", server.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.connection.confirmation.source", "2001:db8::7")
        .equals("server.connection.confirmation.address", ADDRESS);
    Ok(())
}

#[laravel::test(app=panel)]
async fn the_form_offers_what_can_be_bought_from_every_page(app: Application) -> laravel::Result<()> {
    let cloud = DigitalOcean::start();
    let user = connected().await?;
    let page = app.get(FORM).acting_as(&user).await;
    let page = page.assert_inertia();
    page.deferred("default", &["offer"])
        .equals("account.token_hint", "…abcd")
        .equals("scopes.0", "droplet:create");
    let page = page.load_deferred_props().await;
    let catalog = page.prop("offer.catalog").unwrap();
    let slugs = |key: &str| -> Vec<String> {
        let items = catalog[key].as_array().unwrap();
        items
            .iter()
            .map(|item| item["slug"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(slugs("regions"), ["ams3", "nyc3"]);
    assert_eq!(slugs("sizes"), ["s-1vcpu-1gb", "s-1vcpu-2gb"]);
    assert_eq!(slugs("images"), ["ubuntu-26-04-x64", "ubuntu-24-04-x64"]);
    assert_eq!(catalog["sizes"][0]["price_monthly"], "5.0");
    assert_eq!(catalog["sizes"][1]["regions"], json!(["nyc3"]));
    cloud.http.assert_sent_count(6);

    for (field, value) in [
        ("region", "nyc2"),
        ("region", "ams3?x=1"),
        ("size", "s-1vcpu-512mb"),
        ("size", "s-sold-out"),
        ("image", "ubuntu-22-04-x64"),
        ("name", "Web 1"),
        ("name", "web-"),
    ] {
        let mut order = order();
        order[field] = json!(value);
        press(&app, &user, &order).await.assert_invalid(&[field]);
    }
    let mut cheaper = order();
    cheaper["price_monthly"] = json!("4.0");
    press(&app, &user, &cheaper).await.assert_invalid(&["size"]);
    let mut other = order();
    other["web_server"] = json!("apache");
    press(&app, &user, &other).await.assert_invalid(&["web_server"]);
    cloud.http.assert_sent_count(6);
    assert_eq!(Server::query().count().await?, 0);
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_droplet_gets_the_web_server_that_was_picked_also_when_made_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let _cloud = DigitalOcean::start();
    let user = connected().await?;
    let (server, _) = start(&app, &user).await?;
    assert_eq!(server.web_server, WebServer::Nginx, "Nginx unless another is picked");

    let mut order = order();
    order["name"] = json!("web-2");
    order["web_server"] = json!("caddy");
    press(&app, &user, &order).await.assert_redirect();
    let server = Server::first_where(Server::name.eq("web-2")).await?.or_abort(404)?;
    assert_eq!(server.web_server, WebServer::Caddy);

    app.get(format!("{FORM}?replaces={}", server.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("again.web_server", "caddy");
    Ok(())
}

#[laravel::test(app=panel)]
async fn pressing_twice_makes_one_droplet(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let cloud = DigitalOcean::start();
    let user = connected().await?;
    let order = order();
    let (first, second) = tokio::join!(
        Box::pin(press(&app, &user, &order)),
        Box::pin(press(&app, &user, &order))
    );
    assert_eq!(first.header("location"), second.header("location"));
    press(&app, &user, &order).await.assert_redirect();
    assert_eq!(Server::query().count().await?, 1);
    queue.assert_pushed_times::<CreateDroplet>(1);

    let droplet = Droplet::query().first_or_fail().await?;
    let (one, two) = tokio::join!(
        Box::pin(droplets::advance(droplet.id)),
        Box::pin(droplets::advance(droplet.id))
    );
    one?;
    two?;
    droplets::follow_up().await?;
    step(&droplet).await?;
    assert_eq!((cloud.asked(), cloud.made()), (1, 1));
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_lost_answer_finds_the_droplet_instead_of_making_another(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let cloud = DigitalOcean::start();
    let user = connected().await?;
    for tagged in [true, false] {
        cloud.set(|cloud| {
            cloud.create = Create::WorksUnheard;
            cloud.tagged = tagged;
        });
        let asked = cloud.asked();
        let (server, droplet) = start(&app, &user).await?;
        let droplet = step(&droplet).await?;
        assert_eq!((droplet.state, droplet.maybe_created), (DropletState::Asking, true));
        app.delete(format!("/servers/{}", server.public_id))
            .signed_in_as(&user)
            .await
            .assert_invalid(&["server"]);

        let droplet = step(&droplet).await?;
        assert_eq!((droplet.state, droplet.maybe_created), (DropletState::Created, false));
        assert!(droplet.droplet_id.is_some());
        assert_eq!(cloud.asked(), asked + 1);
        cloud.set(|cloud| cloud.droplets.clear());
        server.delete().await?;
    }
    Ok(())
}

/// The panel was off for longer than a day in the middle of it.
#[laravel::test(app=panel)]
async fn a_request_from_days_ago_still_comes_to_an_end(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let cloud = DigitalOcean::start();
    let user = connected().await?;
    let followed = async |droplet: &Droplet| {
        droplets::follow_up().await?;
        Droplet::find_or_fail(droplet.id).await
    };
    let remove = async |server: &Server| {
        app.delete(format!("/servers/{}", server.public_id))
            .signed_in_as(&user)
            .await
            .assert_redirect();
        app.assert_model_missing(server).await;
    };

    cloud.set(|cloud| cloud.create = Create::Lost);
    let (server, droplet) = start(&app, &user).await?;
    step(&droplet).await?;
    app.travel(2.days());
    let droplet = followed(&droplet).await?;
    assert_eq!(
        (droplet.state, droplet.problem, droplet.maybe_created),
        (DropletState::Failed, Some(DropletProblem::Unanswered), true)
    );
    // Trying again keeps the time of the first request.
    app.post(format!("/servers/{}/droplet", server.public_id))
        .signed_in_as(&user)
        .await
        .assert_redirect();
    app.travel(1.minutes());
    cloud.set(|cloud| cloud.create = Create::Works);
    assert_eq!(followed(&droplet).await?.state, DropletState::Created);
    remove(&server).await;

    // A token that was deleted meanwhile does not come back by itself.
    let (server, droplet) = start(&app, &user).await?;
    step(&droplet).await?;
    cloud.set(|cloud| cloud.reads = Some((401, "unauthorized", "Unable to authenticate you")));
    app.travel(1.hours());
    assert_eq!(followed(&droplet).await?.state, DropletState::Created);
    app.travel(1.days());
    let droplet = followed(&droplet).await?;
    assert_eq!(
        (droplet.state, droplet.problem),
        (DropletState::Failed, Some(DropletProblem::Token))
    );
    assert!(droplet.may_still_run() && droplet.droplet_id.is_some());
    remove(&server).await;
    queue.assert_pushed_times::<CreateDroplet>(3);
    Ok(())
}

/// It has the name, the place and the size, but other tags, or it is too young for this request. A person
/// says what it is, because a second droplet costs money and a stranger's one is not Sokmo's to take.
#[laravel::test(app=panel)]
async fn a_droplet_that_only_looks_alike_is_shown_to_a_person(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let cloud = DigitalOcean::start();
    let user = connected().await?;
    for (another, tags, days) in [
        (false, json!(["production"]), 0),
        (true, json!(["production"]), 0),
        (false, json!([]), 2),
        (true, json!([]), 2),
    ] {
        cloud.set(|cloud| {
            cloud.create = Create::WorksUnheard;
            cloud.tagged = false;
        });
        let asked = cloud.asked();
        let (server, droplet) = start(&app, &user).await?;
        step(&droplet).await?;
        let made = laravel::now().plus(days.days()).timestamp().to_string();
        cloud.set(|cloud| {
            cloud.droplets[0]["tags"] = tags.clone();
            cloud.droplets[0]["created_at"] = json!(made);
        });
        app.travel(3.days());
        droplets::follow_up().await?;
        let droplet = Droplet::find_or_fail(droplet.id).await?;
        assert_eq!(
            (droplet.state, json!(droplet.problem), droplet.droplet_id),
            (DropletState::Failed, json!("similar"), Some(3164444)),
            "{tags} {days}"
        );
        assert!(droplet.may_still_run() && droplet.ip_address.is_none());
        // The page says which one it saw.
        let detail = droplet.detail.clone().unwrap();
        let tag = tags[0]
            .as_str()
            .map_or("no tags".to_owned(), |tag| format!("tags: {tag}"));
        assert!(detail.starts_with("droplet 3164444, created on "), "{detail}");
        assert!(detail.ends_with(&format!(" UTC, {tag}")), "{detail}");
        let page = format!("/servers/{}", server.public_id);
        app.get(&page)
            .signed_in_as(&user)
            .await
            .assert_inertia()
            .equals("server.droplet.created", false)
            .equals("server.droplet.similar", 3164444)
            .equals("server.droplet.url", "https://cloud.digitalocean.com/droplets/3164444");

        // Nobody has said yet what it is.
        app.post(format!("{page}/droplet"))
            .signed_in_as(&user)
            .await
            .assert_invalid(&["droplet"]);
        app.post(format!("{page}/droplet"))
            .signed_in_as(&user)
            .json(json!({ "another": another, "droplet": 3164444 }))
            .await
            .assert_redirect()
            .assert_valid(&["droplet"]);
        cloud.set(|cloud| cloud.create = Create::Works);
        let droplet = step(&droplet).await?;
        assert_eq!((droplet.state, droplet.maybe_created), (DropletState::Created, false));
        assert_eq!(droplet.droplet_id, Some(3164444 + i64::from(another)));
        assert_eq!(cloud.asked(), asked + 1 + usize::from(another));
        let said = AuditLog::query().order_by(AuditLog::id.desc()).first_or_fail().await?;
        assert_eq!((&*said.action, &*said.result), ("server.droplet.create", "succeeded"));
        cloud.set(|cloud| cloud.droplets.clear());
        server.delete().await?;
    }
    Ok(())
}

/// An order whose answer got lost, and a droplet that only looks like it. Sokmo asks a person about that one.
async fn looks_alike(app: &Application, cloud: &DigitalOcean, user: &User) -> laravel::Result<(Server, Droplet)> {
    cloud.set(|cloud| cloud.create = Create::WorksUnheard);
    let (server, droplet) = start(app, user).await?;
    step(&droplet).await?;
    cloud.set(|cloud| cloud.droplets[0]["tags"] = json!(["production"]));
    app.travel(3.days());
    let droplet = step(&droplet).await?;
    assert_eq!(droplet.problem, Some(DropletProblem::Similar));
    Ok((server, droplet))
}

/// An answer is about the droplet on the page. When Sokmo asks about another one by now, or asks nothing any
/// more, it orders nothing and takes nothing.
#[laravel::test(app=panel)]
async fn an_answer_about_another_droplet_than_the_one_of_now_does_nothing(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let cloud = DigitalOcean::start();
    let user = connected().await?;
    let (server, mut droplet) = looks_alike(&app, &cloud, &user).await?;
    let say = async |answer: Value| {
        app.post(format!("/servers/{}/droplet", server.public_id))
            .signed_in_as(&user)
            .json(answer)
            .await
    };
    for another in [true, false] {
        for answer in [
            json!({ "another": another }),
            json!({ "another": another, "droplet": 99 }),
        ] {
            say(answer).await.assert_invalid(&["droplet"]);
        }
    }

    // A colleague tried again meanwhile, and that ended in another way.
    update!(droplet {
        problem: Some(DropletProblem::Unanswered),
        droplet_id: None::<i64>,
    })
    .await?;
    for another in [true, false] {
        say(json!({ "another": another, "droplet": 3164444 }))
            .await
            .assert_invalid(&["droplet"]);
    }
    let droplet = Droplet::find_or_fail(droplet.id).await?;
    assert_eq!(
        (droplet.state, droplet.problem, droplet.maybe_created),
        (DropletState::Failed, Some(DropletProblem::Unanswered), true)
    );
    assert_eq!(cloud.asked(), 1);
    Ok(())
}

/// The answer was given for the account of that moment. The worker comes later.
#[laravel::test(app=panel)]
async fn another_droplet_is_not_ordered_at_an_account_that_came_after_the_answer(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let cloud = DigitalOcean::start();
    let user = connected().await?;
    let (server, droplet) = looks_alike(&app, &cloud, &user).await?;
    app.post(format!("/servers/{}/droplet", server.public_id))
        .signed_in_as(&user)
        .json(json!({ "another": true, "droplet": 3164444 }))
        .await
        .assert_redirect()
        .assert_valid(&["droplet"]);
    let mut account = DigitaloceanAccount::for_team(user.current_team_id).await?.unwrap();
    update!(account {
        token_changed_at: laravel::now().timestamp()
    })
    .await?;
    cloud.set(|cloud| cloud.create = Create::Works);
    let droplet = step(&droplet).await?;
    assert_eq!(
        (droplet.state, droplet.problem, droplet.maybe_created),
        (DropletState::Failed, Some(DropletProblem::TokenChanged), true)
    );
    assert_eq!(cloud.asked(), 1);
    Ok(())
}

/// DigitalOcean allows many long tags, and the column holds 255 characters.
#[laravel::test(app=panel)]
async fn a_droplet_with_many_tags_is_described_too(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let cloud = DigitalOcean::start();
    let user = connected().await?;
    cloud.set(|cloud| cloud.create = Create::WorksUnheard);
    let (_, droplet) = start(&app, &user).await?;
    step(&droplet).await?;
    app.travel(3.days());
    let many: Vec<String> = (0..30).map(|n| format!("customer-number-{n:02}")).collect();
    for (tags, end) in [(json!(many), " more"), (json!(["x".repeat(255)]), ", 1 tag")] {
        cloud.set(|cloud| cloud.droplets[0]["tags"] = tags.clone());
        let droplet = step(&droplet).await?;
        assert_eq!(droplet.problem, Some(DropletProblem::Similar));
        let detail = droplet.detail.unwrap();
        assert!(detail.starts_with("droplet 3164444, created on "), "{detail}");
        assert!(detail.ends_with(end) && detail.chars().count() <= 255, "{detail}");
        if end == " more" {
            assert!(
                detail.contains("tags: customer-number-00, customer-number-01, "),
                "{detail}"
            );
            assert!(detail.chars().count() > 220, "{detail}");
        }
        // Looks once more.
        update!(Droplet::query().filter(Droplet::id.eq(droplet.id)) {
            state: DropletState::Asking,
            droplet_id: None::<i64>,
        })
        .await?;
    }
    Ok(())
}

/// Two ways in which a droplet with the same name is surely another one, or says nothing.
#[laravel::test(app=panel)]
async fn a_droplet_that_looks_alike_never_ends_in_a_second_request_by_itself(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let cloud = DigitalOcean::start();
    let user = connected().await?;
    cloud.set(|cloud| cloud.create = Create::WorksUnheard);
    let (server, droplet) = start(&app, &user).await?;
    step(&droplet).await?;
    // The one of another order that Sokmo made.
    cloud.set(|cloud| cloud.droplets[0]["tags"] = json!(["sokmo-0198c0de-0000-7000-8000-000000000000"]));
    app.travel(3.minutes());
    let droplet = step(&droplet).await?;
    assert_eq!(droplet.problem, Some(DropletProblem::Unanswered));

    // Its tag was changed, and Sokmo sees that only when somebody tries again.
    cloud.set(|cloud| cloud.droplets[0]["tags"] = json!(["production"]));
    let retry = format!("/servers/{}/droplet", server.public_id);
    app.post(&retry).signed_in_as(&user).await.assert_redirect();
    let droplet = step(&droplet).await?;
    assert_eq!(json!(droplet.problem), json!("similar"));
    assert_eq!(cloud.asked(), 1);

    // With the token of another account nobody can say that there is none.
    let mut account = DigitaloceanAccount::for_team(user.current_team_id).await?.unwrap();
    update!(account {
        token_changed_at: laravel::now().timestamp()
    })
    .await?;
    cloud.set(|cloud| cloud.droplets.clear());
    app.post(&retry)
        .signed_in_as(&user)
        .json(json!({ "another": true, "droplet": droplet.droplet_id }))
        .await
        .assert_redirect()
        .assert_valid(&["droplet"]);
    let droplet = step(&droplet).await?;
    assert_eq!(droplet.problem, Some(DropletProblem::TokenChanged));
    assert_eq!(cloud.asked(), 1);
    Ok(())
}

#[laravel::test(app=panel)]
async fn trying_again_looks_first_and_asks_only_when_there_is_nothing(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let cloud = DigitalOcean::start();
    let user = connected().await?;
    cloud.set(|cloud| cloud.create = Create::Lost);
    let (server, droplet) = start(&app, &user).await?;
    let retry = format!("/servers/{}/droplet", server.public_id);
    let droplet = step(&droplet).await?;
    assert_eq!(step(&droplet).await?.state, DropletState::Asking);
    app.travel(3.minutes());
    let droplet = step(&droplet).await?;
    assert_eq!(
        (droplet.state, droplet.problem, droplet.maybe_created),
        (DropletState::Failed, Some(DropletProblem::Unanswered), true)
    );
    assert_eq!(cloud.asked(), 1);

    // The first request turns out to have worked after all.
    let late = json!({ "id": 99, "name": "web-1", "status": "new", "tags": [droplet.tag()], "networks": { "v4": [] } });
    cloud.set(|cloud| cloud.droplets.push(late));
    for _ in 0..2 {
        app.post(&retry).signed_in_as(&user).await.assert_redirect();
    }
    queue.assert_pushed_times::<CreateDroplet>(2);
    let droplet = step(&droplet).await?;
    assert_eq!((droplet.state, droplet.droplet_id), (DropletState::Created, Some(99)));
    assert_eq!(cloud.asked(), 1);

    // Deleted at DigitalOcean before it was ready: now there is nothing to find, so it asks again.
    cloud.set(|cloud| {
        cloud.droplets.clear();
        cloud.create = Create::Works;
    });
    let droplet = step(&droplet).await?;
    assert_eq!(droplet.problem, Some(DropletProblem::Gone));
    app.post(&retry).signed_in_as(&user).await.assert_redirect();
    let droplet = step(&droplet).await?;
    assert_eq!(
        (droplet.state, cloud.asked(), cloud.made()),
        (DropletState::Created, 2, 1)
    );
    Ok(())
}

#[laravel::test(app=panel)]
async fn another_token_never_repeats_a_request_that_may_have_worked(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let cloud = DigitalOcean::start();
    let user = connected().await?;
    cloud.set(|cloud| cloud.create = Create::Lost);
    let (server, droplet) = start(&app, &user).await?;
    step(&droplet).await?;
    app.travel(3.minutes());
    step(&droplet).await?;

    let mut account = DigitaloceanAccount::for_team(user.current_team_id).await?.unwrap();
    update!(account {
        token_changed_at: laravel::now().timestamp()
    })
    .await?;
    app.post(format!("/servers/{}/droplet", server.public_id))
        .signed_in_as(&user)
        .await
        .assert_redirect();
    let droplet = step(&droplet).await?;
    assert_eq!(droplet.problem, Some(DropletProblem::TokenChanged));
    assert_eq!(cloud.asked(), 1);
    Ok(())
}

#[laravel::test(app=panel)]
async fn removing_the_account_keeps_track_of_a_droplet_that_exists(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let cloud = DigitalOcean::start();
    let user = connected().await?;
    let (server, droplet) = start(&app, &user).await?;
    step(&droplet).await?;
    app.delete("/digitalocean")
        .signed_in_as(&user)
        .await
        .assert_redirect_to(FORM);
    let droplet = step(&droplet).await?;
    assert_eq!(droplet.problem, Some(DropletProblem::NoAccount));
    assert_eq!(droplet.droplet_id, Some(3164444));
    assert!(droplet.may_still_run() && ConnectToken::for_server(server.id).await?.is_some());

    account(user.current_team_id).await?;
    app.post(format!("/servers/{}/droplet", server.public_id))
        .signed_in_as(&user)
        .await
        .assert_redirect();
    cloud.set(|cloud| cloud.active = true);
    assert_eq!(step(&droplet).await?.state, DropletState::Active);
    assert_eq!((cloud.asked(), cloud.made()), (1, 1));
    Ok(())
}

#[laravel::test(app=panel)]
async fn another_account_does_not_make_a_known_droplet_look_deleted(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let cloud = DigitalOcean::start();
    let user = connected().await?;
    let (server, droplet) = start(&app, &user).await?;
    step(&droplet).await?;
    app.travel(1.minutes());
    let mut account = DigitaloceanAccount::for_team(user.current_team_id).await?.unwrap();
    update!(account {
        token_changed_at: laravel::now().timestamp()
    })
    .await?;
    cloud.set(|cloud| cloud.droplets.clear());
    for _ in 0..2 {
        let droplet = step(&droplet).await?;
        assert_eq!(droplet.problem, Some(DropletProblem::TokenChanged));
        assert_eq!(droplet.droplet_id, Some(3164444));
        app.post(format!("/servers/{}/droplet", server.public_id))
            .signed_in_as(&user)
            .await
            .assert_redirect();
    }
    assert_eq!(cloud.asked(), 1);
    Ok(())
}

#[laravel::test(app=panel)]
async fn each_refusal_says_what_to_do_and_leaves_no_way_in(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let cloud = DigitalOcean::start();
    let user = connected().await?;
    for (status, id, message, problem, words) in [
        (
            401,
            "unauthorized",
            "Unable to authenticate you.",
            DropletProblem::Token,
            "Replace the token",
        ),
        (
            403,
            "forbidden",
            "You do not have permission to perform this action.",
            DropletProblem::Scopes,
            "every scope",
        ),
        (
            422,
            "unprocessable_entity",
            "creating this/these droplet(s) will exceed your droplet limit",
            DropletProblem::Limit,
            "droplet limit",
        ),
        (
            402,
            "payment_required",
            "Payment Required",
            DropletProblem::Limit,
            "billing problem",
        ),
        (
            422,
            "unprocessable_entity",
            "Size is not available in this region.",
            DropletProblem::Size,
            "Pick another size",
        ),
        (
            422,
            "unprocessable_entity",
            "You specified an invalid image.",
            DropletProblem::Refused,
            "refused",
        ),
        (
            429,
            "too_many_requests",
            "API rate limit exceeded.",
            DropletProblem::Busy,
            "Wait a few minutes",
        ),
    ] {
        cloud.set(|cloud| cloud.create = Create::Answers(status, id, message));
        let (server, droplet) = start(&app, &user).await?;
        let asked = cloud.asked();
        let droplet = step(&droplet).await?;
        assert_eq!((droplet.state, droplet.problem), (DropletState::Failed, Some(problem)));
        assert!(droplets::advance(droplet.id).await?.is_none());
        assert_eq!(cloud.asked(), asked + 1, "a refusal is never sent again on its own");
        assert!(!droplet.may_still_run());
        assert!(ConnectToken::for_server(server.id).await?.is_none());

        let page = app.get(format!("/servers/{}", server.public_id)).acting_as(&user).await;
        let page = page.assert_inertia();
        let text = page
            .prop("server.droplet.message")
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned();
        assert!(text.contains(words), "{text}");
        if problem == DropletProblem::Refused {
            page.equals("server.droplet.detail", message);
        }
        app.get("/servers")
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("servers.0.droplet_state", "failed");

        // Choosing other settings takes this entry's place, so no empty server stays behind.
        cloud.set(|cloud| cloud.create = Create::Works);
        app.get(format!("{FORM}?replaces={}", server.public_id))
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("again.name", "web-1");
        let mut other = order();
        other["size"] = json!("s-1vcpu-2gb");
        other["price_monthly"] = json!("10.0");
        other["replaces"] = json!(server.public_id);
        press(&app, &user, &other).await.assert_redirect();
        app.assert_model_missing(&server).await;
        Server::query().delete().await?;
        app.travel(1.minutes());
    }
    assert_eq!(cloud.made(), 0);
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_droplet_that_never_connects_offers_a_new_command(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let cloud = DigitalOcean::start();
    cloud.set(|cloud| cloud.active = true);
    let user = connected().await?;
    let (server, droplet) = start(&app, &user).await?;
    let page = format!("/servers/{}", server.public_id);
    let renew = format!("{page}/connect");
    app.post(&renew).acting_as(&user).await.assert_not_found();
    step(&droplet).await?;
    let first = connect_path(&cloud.body());

    // It has an address already, so its own command must survive a rename, and nobody sets another address.
    let edit = |name: &str, address: &str| json!({ "name": name, "ip_address": address, "ssh_port": 22 });
    app.put(&page)
        .acting_as(&user)
        .json(edit("web-1", "203.0.113.9"))
        .await
        .assert_invalid(&["ip_address"]);
    app.put(&page)
        .acting_as(&user)
        .json(edit("shop", "0.0.0.0"))
        .await
        .assert_redirect();
    let secure = |path: &str| app.get(path).header("x-forwarded-proto", "https");
    assert!(support::connects(&secure(&first).await, &first));

    let stalled = async |expected: bool| {
        app.get(&page)
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("server.droplet.stalled", expected);
    };
    stalled(false).await;
    app.travel(13.minutes());
    droplets::follow_up().await?;
    connect_drafts_stay(&server).await?;
    stalled(true).await;

    let renewed = app.post(&renew).acting_as(&user).await;
    renewed.assert_ok();
    // It ends with an error, so the droplet tries again as it does without an answer.
    secure(&first)
        .await
        .assert_see("The panel did not accept this command.")
        .assert_see("exit 1");
    let command = renewed.json()["command"].as_str().unwrap().to_owned();
    assert!(renewed.json().get("url").is_none());
    let path = command
        .split_whitespace()
        .nth(2)
        .unwrap()
        .trim_start_matches("https://panel.test")
        .to_owned();
    let sent = send_report(&app, &path, ADDRESS, &report(ADDRESS, &[])).await;
    assert_eq!(sent.json()["connected"], true);
    assert_eq!(cloud.asked(), 1);

    app.delete(&page).signed_in_as(&user).await.assert_redirect();
    assert_eq!(cloud.made(), 1, "the droplet stays");
    Ok(())
}

/// Droplets are not drafts: nothing reuses or expires them.
async fn connect_drafts_stay(server: &Server) -> laravel::Result<()> {
    assert_eq!(ConnectToken::unused_drafts().count().await?, 0);
    assert!(Server::find(server.id).await?.is_some());
    Ok(())
}

#[laravel::test(app=panel)]
async fn only_a_token_that_works_is_saved_and_nobody_sees_it_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let cloud = DigitalOcean::start();
    let (user, team) = support::owner().await?;
    let save = async |token: &str| {
        app.put("/digitalocean")
            .header("referer", "https://panel.test/servers/create/digitalocean")
            .signed_in_as(&user)
            .json(json!({ "api_token": token }))
            .await
    };

    save("").await.assert_invalid(&["api_token"]);
    save("two words").await.assert_invalid(&["api_token"]);
    cloud.http.assert_nothing_sent();
    for (reads, forbidden, words) in [
        (
            Some((401, "unauthorized", "Unable to authenticate you.")),
            None,
            "did not accept",
        ),
        (Some((503, "service_unavailable", "Down.")), None, "did not answer"),
        (None, Some("/v2/sizes"), "lacks sizes:read"),
    ] {
        cloud.set(|cloud| (cloud.reads, cloud.forbidden) = (reads, forbidden));
        let answer = save(TOKEN).await;
        answer.assert_invalid(&["api_token"]);
        assert!(answer.text().contains(words), "{}", answer.text());
        assert!(!answer.text().contains(TOKEN));
        assert!(DigitaloceanAccount::for_team(team.id).await?.is_none());
    }
    cloud.set(|cloud| (cloud.reads, cloud.forbidden) = (None, None));
    save(&format!(" {TOKEN} ")).await.assert_redirect_to(FORM);
    save(TOKEN).await.assert_redirect_to(FORM);
    assert_eq!(DigitaloceanAccount::query().count().await?, 1);

    let account = DigitaloceanAccount::for_team(team.id).await?.unwrap();
    assert_eq!(account.token.0, TOKEN);
    let (stored,): (String,) = laravel::db::table("digitalocean_accounts")
        .select(["token"])
        .first_or_fail()
        .await?;
    assert!(!stored.contains("dop_v1"));
    let (server, droplet) = start(&app, &user).await?;
    step(&droplet).await?;
    for path in [
        FORM.to_owned(),
        "/servers".to_owned(),
        format!("/servers/{}", server.public_id),
        "/audit".to_owned(),
    ] {
        let page = app.get(&path).acting_as(&user).await;
        page.assert_ok();
        assert!(!page.text().contains(TOKEN), "{path}");
        assert!(!page.text().contains("/connect/"), "{path}");
    }
    let diary = AuditLog::query().get().await?;
    let droplet = Droplet::find_or_fail(droplet.id).await?;
    let text = format!("{account:?} {diary:?} {droplet:?} {}", serde_json::to_string(&account)?);
    assert!(!text.contains("dop_v1"));

    app.delete("/digitalocean")
        .signed_in_as(&user)
        .await
        .assert_redirect_to(FORM);
    assert!(DigitaloceanAccount::for_team(team.id).await?.is_none());
    assert_eq!(cloud.made(), 1, "removing the token touches no droplet");
    Ok(())
}

#[laravel::test(app=panel)]
async fn only_owners_and_admins_of_the_team_spend_its_money(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let cloud = DigitalOcean::start();
    let owner = connected().await?;
    cloud.set(|cloud| cloud.create = Create::Answers(422, "unprocessable_entity", "Size is not available."));
    let (server, droplet) = start(&app, &owner).await?;
    step(&droplet).await?;
    let sent = cloud.http.sent().len();
    let retry = format!("/servers/{}/droplet", server.public_id);

    for role in [TeamRole::Deployer, TeamRole::Viewer] {
        let (mut member, _) = support::member(role).await?;
        member
            .teams()
            .attach((owner.current_team_id, joined!(Membership { role })))
            .await?;
        update!(member {
            current_team_id: owner.current_team_id
        })
        .await?;
        app.get(FORM).acting_as(&member).await.assert_forbidden();
        press(&app, &member, &order()).await.assert_forbidden();
        app.post(&retry).signed_in_as(&member).await.assert_forbidden();
        app.put("/digitalocean")
            .signed_in_as(&member)
            .json(json!({ "api_token": "x" }))
            .await
            .assert_forbidden();
        app.delete("/digitalocean")
            .signed_in_as(&member)
            .await
            .assert_forbidden();
    }

    // Another team's owner sees neither the account nor the droplet.
    let (stranger, _) = support::owner().await?;
    app.post(&retry).signed_in_as(&stranger).await.assert_not_found();
    app.delete("/digitalocean")
        .signed_in_as(&stranger)
        .await
        .assert_not_found();
    let page = app
        .get(format!("{FORM}?replaces={}", server.public_id))
        .acting_as(&stranger)
        .await;
    page.assert_inertia()
        .equals("account", Value::Null)
        .equals("again", Value::Null);
    press(&app, &stranger, &order()).await.assert_invalid(&["region"]);
    account(stranger.current_team_id).await?;
    let mut theirs = order();
    theirs["replaces"] = json!(server.public_id);
    press(&app, &stranger, &theirs).await.assert_redirect();
    app.assert_model_exists(&server).await;

    let (admin, team) = support::member(TeamRole::Admin).await?;
    account(team.id).await?;
    press(&app, &admin, &order()).await.assert_redirect();
    queue.assert_pushed_times::<CreateDroplet>(3);
    let reads = cloud.http.sent().len() - sent;
    assert_eq!(reads, 12, "only the two teams with an account read their catalog");
    Ok(())
}

#[laravel::test(app=panel)]
async fn an_admin_puts_no_key_on_root(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let cloud = DigitalOcean::start();
    let (admin, team) = support::member(TeamRole::Admin).await?;
    account(team.id).await?;
    let key = ssh_keys::generate("admin").unwrap().public_key;
    create!(SshKey {
        user_id: admin.id,
        name: "Laptop",
        public_key: key.trim(),
        fingerprint: ssh_keys::fingerprint(&key).unwrap(),
    })
    .await?;
    let (_, droplet) = start(&app, &admin).await?;
    step(&droplet).await?;
    assert!(!cloud.body()["user_data"].as_str().unwrap().contains("authorized_keys"));

    // So the server connects and then waits for someone to confirm access.
    cloud.set(|cloud| cloud.active = true);
    step(&droplet).await?;
    let list = async || app.get("/servers").acting_as(&admin).await;
    list()
        .await
        .assert_inertia()
        .equals("servers.0.droplet_state", "active");
    let sent = send_report(&app, &connect_path(&cloud.body()), ADDRESS, &report(ADDRESS, &[])).await;
    assert_eq!(sent.json()["connected"], true);
    list().await.assert_inertia().missing("servers.0.droplet_state");
    Ok(())
}

#[laravel::test(app=panel)]
async fn the_job_comes_back_until_the_droplet_runs(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let cloud = DigitalOcean::start();
    let user = connected().await?;
    let (_, droplet) = start(&app, &user).await?;
    let job = || CreateDroplet { droplet_id: droplet.id };
    app.job(job()).await.assert_released();
    cloud.set(|cloud| cloud.active = true);
    app.job(job()).await.assert_succeeded();
    assert_eq!(Droplet::find_or_fail(droplet.id).await?.state, DropletState::Active);
    Ok(())
}
