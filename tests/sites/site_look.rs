//! Where a site that is down stops, on its page.

use crate::support::{self, FakeRemote};

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use app::actions;
use app::models::{
    AccessToken, DeploymentStatus, DeploymentStep, HealthCheck, Release, Runtime, Server, ServerMetric, Site,
    SiteStatus, StepStatus, Team, TokenScope, User,
};
use app::notifications::SiteMonitor;
use app::services::dns::Resolver;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde_json::{Value, json};
use sokmo_engine::{FakeHealthChecker, FakeResponse};

const SECRET: &str = "s3cret-word";

struct Shop {
    owner: User,
    team: Team,
    site: Site,
    since: Timestamp,
}

impl Shop {
    /// A site with a database that has answered 500 for six minutes.
    async fn down() -> laravel::Result<Self> {
        let (owner, team) = support::owner().await?;
        let (mut site, _) = support::site_with_releases(&team, 1).await?;
        let now = laravel::now().timestamp();
        let since = now.minus(6.minutes());
        update!(site {
            status: SiteStatus::Down,
            database: "local",
            health_path: "/up",
            environment: format!("DATABASE_URL=postgres://shop:{SECRET}@127.0.0.1:5432/shop\n"),
        })
        .await?;
        create!(SiteMonitor {
            site_id: site.id,
            consecutive_failures: 6,
            failing_since: since,
        })
        .await?;
        create!(HealthCheck {
            site_id: site.id,
            status_code: 500,
            checked_at: now.minus(20.seconds()),
        })
        .await?;
        let shop = Self {
            owner,
            team,
            site,
            since,
        };
        shop.agent("0.15.0").await?;
        Ok(shop)
    }

    async fn agent(&self, version: &str) -> laravel::Result<()> {
        update!(Server::query().filter(Server::id.eq(self.site.server_id)) {
            ssh_user: "sokmo",
            agent_private_key: "test-key",
            agent_version: version,
        })
        .await?;
        Ok(())
    }

    async fn stops(&self, app: &Application) -> Value {
        let page = app
            .get(format!("/sites/{}", self.site.public_id))
            .acting_as(&self.owner)
            .await
            .assert_inertia();
        page.missing("where_it_stops");
        page.reload_only(&["where_it_stops"])
            .await
            .prop("where_it_stops")
            .unwrap()
            .clone()
    }
}

fn refused_look(at: Timestamp) -> Value {
    let unit = json!({ "state": "running", "since": 1_700_000_000 });
    json!({
        "web_server": unit,
        "app": unit,
        "answer": 500,
        "postgres": { "version": 18, "runs": true, "connections": [3, 100] },
        "login": "refused_password",
        "log_read": true,
        "error": {
            "line": format!("refused for shop with {SECRET} {}", "x".repeat(500)),
            "count": 38,
            "more": false,
            "first": at.as_second(),
            "last": at.as_second() + 300,
        },
    })
}

fn refused(at: Timestamp) -> FakeResponse {
    FakeResponse::ok().stdout(refused_look(at).to_string())
}

#[laravel::test]
async fn the_page_shows_the_part_and_the_reason_after_it_has_loaded(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let shop = Shop::down().await?;
    let runner = FakeRemote::new().install(&app);
    runner.on_key("site.look", refused(shop.since));
    create!(ServerMetric {
        server_id: shop.site.server_id,
        captured_at: laravel::now().timestamp(),
        load_1m: 0.36,
        cpus: 2,
        mem_used_percent: 61_i16,
        root_used_percent: 44_i16,
    })
    .await?;

    let stops = shop.stops(&app).await;

    assert_eq!(stops["asked_at"], json!(laravel::now().timestamp()));
    assert_eq!(stops["silence"], Value::Null);
    assert_eq!(
        stops["reason"],
        json!({ "part": "database", "text": "The database refuses the login of the app." })
    );
    let states: Vec<_> = stops["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| part["state"].clone())
        .collect();
    assert_eq!(states, ["ok", "ok", "bad", "ok"]);
    assert_eq!(stops["parts"][3]["cut"], "Login refused");
    assert_eq!(stops["room"]["cpu_percent"], 18.0);
    assert_eq!(stops["room"]["mem_used_percent"], 61);
    assert_eq!(stops["said"]["count"], 38);
    assert_eq!(stops["said"]["first"], json!(shop.since));
    let line = stops["said"]["line"].as_str().unwrap();
    assert!(line.starts_with("refused for shop with [redacted] xxx") && line.ends_with("x…"));
    assert!(!stops.to_string().contains(SECRET));

    let commands = runner.history();
    assert_eq!(commands.len(), 1);
    // One check earlier, because the first error comes before the first failed check.
    let from = shop.since.as_second() - 60;
    assert_eq!(
        commands[0].script,
        format!("sudo -n /usr/sbin/sokmo-agent site look {} '/up' {from}", shop.site.id)
    );
    Ok(())
}

/// It tries the network address, where another password can be right than the one that the app uses.
#[laravel::test]
async fn an_older_agent_cannot_say_whether_the_socket_lets_the_app_in(app: Application) -> laravel::Result<()> {
    let network = format!("postgres://shop:{SECRET}@127.0.0.1:5432/shop");
    let socket = format!("{network}?host=/var/run/postgresql");
    let encoded = format!("postgres://shop:{SECRET}@%2Fvar%2Frun%2Fpostgresql/shop");
    let parts = "DB_CONNECTION=pgsql\nDB_HOST=/var/run/postgresql\nDB_DATABASE=shop\nDB_USERNAME=shop";
    for (agent, environment, known) in [
        ("0.15.0", format!("DATABASE_URL={socket}"), false),
        ("0.15.0", format!("DATABASE_URL={encoded}"), false),
        ("0.15.0", format!("DATABASE_URL={network}\nDB_URL={socket}"), false),
        ("0.15.0", format!("DATABASE_URL={network}"), true),
        // Without an address the agent takes the folder as it is.
        ("0.15.0", parts.to_owned(), true),
        ("0.16.0", format!("DATABASE_URL={socket}"), true),
    ] {
        let mut shop = Shop::down().await?;
        shop.agent(agent).await?;
        let environment = format!("{environment}\nTOKEN={SECRET}\n");
        update!(shop.site { environment: environment.as_str() }).await?;
        let runner = FakeRemote::new().install(&app);
        runner.on_key("site.look", refused(shop.since));

        let stops = shop.stops(&app).await;

        let database = &stops["parts"][3];
        assert_eq!(database["cut"] == "Login refused", known, "{agent} {environment}");
        assert_eq!(stops["reason"]["part"] == "database", known, "{agent} {environment}");
        // The other facts stay.
        assert_eq!(database["fact"], "PostgreSQL 18 runs. 3 of 100 connections are used");
        assert_eq!(stops["said"]["count"], 38);
    }
    Ok(())
}

#[laravel::test]
async fn ten_open_pages_ask_the_server_once(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let shop = Shop::down().await?;
    let runner = FakeRemote::new().install(&app);
    runner.on_key("site.look", refused(shop.since));

    let first = shop.stops(&app).await;
    app.travel(20.seconds());
    let second = shop.stops(&app).await;
    assert_eq!(runner.history().len(), 1);
    assert_eq!(second["asked_at"], first["asked_at"], "it shows how old the answer is");

    app.travel(10.seconds());
    shop.stops(&app).await;
    assert_eq!(runner.history().len(), 2);
    Ok(())
}

#[laravel::test]
async fn an_older_agent_is_not_asked_and_the_last_check_speaks(app: Application) -> laravel::Result<()> {
    let shop = Shop::down().await?;
    shop.agent("0.14.0").await?;
    let runner = FakeRemote::new().install(&app);

    let stops = shop.stops(&app).await;

    assert!(runner.history().is_empty());
    assert_eq!(
        (&stops["silence"], &stops["asked_at"]),
        (&json!("old_agent"), &Value::Null)
    );
    assert_eq!(stops["parts"][1]["fact"], "Caddy answered the last check");
    assert_eq!(stops["parts"][2]["fact"], "Visitors get 500");
    assert_eq!(stops["parts"][3]["state"], "unknown");
    assert_eq!((&stops["said"], &stops["log_read"]), (&Value::Null, &json!(false)));
    Ok(())
}

#[laravel::test]
async fn a_server_that_does_not_answer_leaves_nothing_green_from_before(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let shop = Shop::down().await?;
    let remote = FakeRemote::new().refusing("no route");
    let connections = remote.connections.clone();
    remote.install(&app);
    let asked = || connections.load(std::sync::atomic::Ordering::Relaxed);

    assert_eq!(shop.stops(&app).await["silence"], "no_answer");
    shop.stops(&app).await;
    assert_eq!(asked(), 1, "it is left alone for a moment too");

    app.travel(10.minutes());
    let stops = shop.stops(&app).await;
    for part in stops["parts"].as_array().unwrap() {
        assert_eq!(part["state"], "unknown", "{part}");
    }
    assert_eq!(stops["reason"], Value::Null);
    Ok(())
}

#[laravel::test]
async fn a_command_that_the_agent_does_not_know_is_no_answer(app: Application) -> laravel::Result<()> {
    let shop = Shop::down().await?;
    let runner = FakeRemote::new().install(&app);
    runner.on_key("site.look", FakeResponse::exit(1).stderr("Error: Unknown operation"));

    assert_eq!(shop.stops(&app).await["silence"], "no_answer");
    Ok(())
}

#[laravel::test]
async fn after_a_day_the_first_error_is_not_told(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let shop = Shop::down().await?;
    let now = laravel::now().timestamp();
    update!(SiteMonitor::query().filter(SiteMonitor::site_id.eq(shop.site.id)) {
        failing_since: now.minus(72.hours()),
    })
    .await?;
    let runner = FakeRemote::new().install(&app);
    runner.on_key("site.look", refused(now.minus(1.hour())));

    let stops = shop.stops(&app).await;

    let from = now.minus(24.hours()).as_second();
    assert!(runner.history()[0].script.ends_with(&format!(" {from}")));
    assert_eq!(
        (&stops["said"]["first"], &stops["said"]["count"]),
        (&Value::Null, &json!(38))
    );
    Ok(())
}

#[laravel::test]
async fn only_the_overview_of_a_site_that_is_down_asks(app: Application) -> laravel::Result<()> {
    let mut shop = Shop::down().await?;
    let runner = FakeRemote::new().install(&app);
    let address = format!("/sites/{}", shop.site.public_id);
    let site = &mut shop.site;
    for (path, status) in [(format!("{address}/logs"), SiteStatus::Down), (address, SiteStatus::Up)] {
        update!(site { status }).await?;
        let page = app.get(&path).acting_as(&shop.owner).await.assert_inertia();
        page.reload_only(&["where_it_stops"])
            .await
            .equals("where_it_stops", Value::Null);
    }
    assert!(!runner.keys().iter().any(|key| key == "site.look"));
    assert_eq!(shop.team.id, shop.site.team_id);
    Ok(())
}

#[laravel::test]
async fn a_database_on_another_server_has_its_name(app: Application) -> laravel::Result<()> {
    let mut shop = Shop::down().await?;
    support::seed_secrets(&mut shop.site).await?;
    let runner = FakeRemote::new().install(&app);
    runner.on_key("site.look", refused(shop.since));

    let stops = shop.stops(&app).await;

    let host = Server::find_or_fail(shop.site.database_server_id.unwrap()).await?;
    assert_eq!(
        stops["database_server"],
        json!({ "id": host.public_id, "name": host.name })
    );
    assert_eq!(stops["parts"][3]["fact"], "PostgreSQL answers");
    Ok(())
}

#[laravel::test]
async fn a_site_that_is_down_for_days_has_a_log_that_was_read_in_part(app: Application) -> laravel::Result<()> {
    let shop = Shop::down().await?;
    let runner = FakeRemote::new().install(&app);
    runner.on_key("site.look", refused(shop.since));
    assert_eq!(shop.stops(&app).await["log_whole"], true);
    app.travel(2.days());
    assert_eq!(shop.stops(&app).await["log_whole"], false);
    app.travel(1.hour());
    let mut look = refused_look(shop.since);
    look["error"] = Value::Null;
    look["log_cut"] = json!(true);
    let runner = FakeRemote::new().install(&app);
    runner.on_key("site.look", FakeResponse::ok().stdout(look.to_string()));
    let stops = shop.stops(&app).await;
    assert_eq!((&stops["said"], &stops["log_cut"]), (&Value::Null, &json!(true)));
    Ok(())
}

/// The mark in the log stands where visitors got the release, not where somebody asked for it.
#[laravel::test]
async fn a_deploy_says_when_it_went_live(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let shop = Shop::down().await?;
    let release = Release::factory().for_(Release::site, &shop.site).create().await?;
    let asked = laravel::now().timestamp();
    let mut deploy = support::deployed(&shop.site, &release, DeploymentStatus::Succeeded).await?;
    update!(deploy {
        started_at: asked.plus(12.minutes()),
        finished_at: asked.plus(14.minutes())
    })
    .await?;
    let live_at = async || {
        app.get(format!("/sites/{}", shop.site.public_id))
            .acting_as(&shop.owner)
            .await
            .assert_inertia()
            .prop("deployments.0.live_at")
            .cloned()
    };
    let live_from = async || {
        app.get(format!("/deployments/{}", deploy.public_id))
            .acting_as(&shop.owner)
            .await
            .assert_inertia()
            .prop("changes.live_from")
            .cloned()
    };
    assert_eq!(live_at().await, Some(json!(asked.plus(14.minutes()))));
    assert_eq!(live_from().await, live_at().await);
    for (position, key, seconds) in [(6_i16, "switch", 780), (7, "restart", 800)] {
        create!(DeploymentStep {
            deployment_id: deploy.id,
            position,
            key,
            label: key,
            command: "",
            status: StepStatus::Ok,
            finished_at: asked.plus(seconds.seconds()),
        })
        .await?;
    }
    // The program of the old release answers until its restart. PHP reads the new files at once.
    for (runtime, seconds) in [(Runtime::Rust, 800), (Runtime::Go, 800), (Runtime::Php, 780)] {
        update!(Site::query().filter(Site::id.eq(shop.site.id)) { runtime }).await?;
        assert_eq!(live_at().await, Some(json!(asked.plus(seconds.seconds()))));
        assert_eq!(live_from().await, live_at().await);
    }
    // Visitors did not reach it, and it went live all the same.
    for (status, cause, live) in [
        (
            DeploymentStatus::Failed,
            Some("domain"),
            Some(json!(asked.plus(780.seconds()))),
        ),
        (DeploymentStatus::Failed, Some("app"), None),
        (DeploymentStatus::RolledBack, None, None),
    ] {
        update!(deploy { status, cause }).await?;
        assert_eq!(live_at().await, live, "{status:?} {cause:?}");
    }
    // The last one was rolled back, which was done at the end of the deploy.
    let page = app
        .get(format!("/sites/{}", shop.site.public_id))
        .acting_as(&shop.owner)
        .await;
    assert_eq!(
        page.assert_inertia().prop("deployments.0.went_back_at"),
        Some(&json!(asked.plus(14.minutes())))
    );
    Ok(())
}

/// What kept visitors away then is no reason for an outage after they came.
#[laravel::test]
async fn a_good_check_ends_the_story_of_a_deploy_that_nobody_reached(app: Application) -> laravel::Result<()> {
    let shop = Shop::down().await?;
    let release = shop.site.current_release().first_or_fail().await?;
    let mut deploy = support::deployed(&shop.site, &release, DeploymentStatus::Failed).await?;
    update!(deploy {
        cause: Some("domain"),
        finished_at: laravel::now()
    })
    .await?;
    let reached = async || {
        app.get(format!("/sites/{}", shop.site.public_id))
            .acting_as(&shop.owner)
            .await
            .assert_inertia()
            .prop("deployments.0.reached")
            .cloned()
    };
    for (status, came) in [(301, None), (200, Some(json!(true))), (500, Some(json!(true)))] {
        actions::health::check_all(&FakeHealthChecker::always(status)).await?;
        assert_eq!(reached().await, came, "{status}");
    }
    Ok(())
}

/// Where the domain of the site leads, and how often somebody asked.
#[derive(Default)]
struct Dns {
    leads: Vec<IpAddr>,
    asked: AtomicUsize,
}

#[async_trait::async_trait]
impl Resolver for Dns {
    async fn addresses(&self, _: &str) -> laravel::Result<Vec<IpAddr>> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        Ok(self.leads.clone())
    }
}

fn dns(app: &Application, leads: &[&str]) -> Arc<Dns> {
    let dns = Arc::new(Dns {
        leads: leads.iter().map(|address| address.parse().unwrap()).collect(),
        ..Dns::default()
    });
    app.swap_as(Arc::clone(&dns) as Arc<dyn Resolver>);
    dns
}

fn sends(status: u16, to: &str) -> client::FakeHandler {
    client::response().status(status).header("location", to).into()
}

impl Shop {
    /// The app is fine on its server, and the last check from outside got this.
    async fn unreached(app: &Application, code: i32) -> laravel::Result<Self> {
        let shop = Self::down().await?;
        update!(HealthCheck::query().filter(HealthCheck::site_id.eq(shop.site.id)) { status_code: code }).await?;
        let runner = FakeRemote::new().install(app);
        let mut look = refused_look(shop.since);
        (look["answer"], look["login"], look["error"]) = (json!(200), json!("ok"), Value::Null);
        runner.on_key("site.look", FakeResponse::ok().stdout(look.to_string()));
        Ok(shop)
    }
}

#[laravel::test]
async fn a_circle_at_cloudflare_stops_before_the_server(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let shop = Shop::unreached(&app, 301).await?;
    let dns = dns(&app, &["104.16.0.9"]);
    let own = format!("https://{}/up", shop.site.domain);
    let http = client::fake()
        .prevent_stray_requests()
        .with(&format!("http://{}/up", shop.site.domain), sends(301, &own))
        .with(
            &own,
            client::sequence()
                .push(sends(301, &own))
                .push(client::response().status(200)),
        );
    let stops = shop.stops(&app).await;
    assert_eq!(
        stops["reason"],
        json!({
            "part": "visitors",
            "text": "Visitors see \"too many redirects\". Your server and your app are fine. The likely cause is one \
                     setting at Cloudflare.",
            "repair": "Set the encryption mode there to \"Full (strict)\". If it is set already, look for a redirect \
                       rule there.",
        })
    );
    let parts = &stops["parts"];
    assert_eq!(
        (&parts[0]["state"], &parts[1]["line"]),
        (&json!("unknown"), &json!("bad"))
    );
    assert_eq!(parts[1]["cut"], "Goes in circles");
    assert_eq!((&parts[1]["state"], &parts[2]["state"]), (&json!("ok"), &json!("ok")));
    assert_eq!((&parts[2]["line"], &parts[2]["cut"]), (&json!("ok"), &Value::Null));

    // Ten open pages ask once.
    assert_eq!(shop.stops(&app).await["reason"], stops["reason"]);
    http.assert_sent_count(3);
    assert_eq!(dns.asked.load(Ordering::Relaxed), 1);

    // An AI client gets the same.
    let token = AccessToken::issue(&shop.owner, "reader", TokenScope::Read).await?;
    let question = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "site_status", "arguments": { "site_id": shop.site.id } } });
    let status = app
        .post("/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .token(&token.plain_text)
        .body(question.to_string())
        .await
        .json();
    let told = &status["result"]["structuredContent"]["stops_at"];
    assert_eq!(told["reason"], stops["reason"]["text"], "{status}");
    assert_eq!(told["repair"], stops["reason"]["repair"]);
    Ok(())
}

#[laravel::test]
async fn a_redirect_of_the_app_itself_is_no_matter_of_cloudflare(app: Application) -> laravel::Result<()> {
    let shop = Shop::unreached(&app, 301).await?;
    dns(&app, &["104.16.0.9"]);
    let own = format!("https://{}/up", shop.site.domain);
    let _http = client::fake()
        .prevent_stray_requests()
        .with(&format!("http://{}/up", shop.site.domain), sends(301, &own))
        .with(&own, sends(301, &own));
    let stops = shop.stops(&app).await;
    assert_ne!(stops["reason"]["part"], "visitors", "{stops}");
    assert_ne!(stops["parts"][1]["cut"], "Goes in circles");
    Ok(())
}

#[laravel::test]
async fn a_record_to_another_server_is_named_with_what_to_change(app: Application) -> laravel::Result<()> {
    let shop = Shop::unreached(&app, 404).await?;
    dns(&app, &["198.51.100.7"]);
    let _http = client::fake().prevent_stray_requests().with(
        &format!("https://{}/up", shop.site.domain),
        client::response().status(200),
    );
    let stops = shop.stops(&app).await;
    assert_eq!(stops["parts"][1]["cut"], "Leads elsewhere");
    assert_eq!(stops["reason"]["part"], "visitors");
    let text = stops["reason"]["text"].as_str().unwrap();
    assert!(
        text.starts_with("Visitors land on another server.") && !text.contains("Cloudflare"),
        "{text}"
    );
    let repair = stops["reason"]["repair"].as_str().unwrap();
    assert!(repair.contains("points to 198.51.100.7. Change it to "), "{repair}");
    Ok(())
}

/// The panel keeps this answer in its database, where a key has 255 characters.
fn app_with_the_cache_of_a_panel() -> Application {
    app::testing::configure().with_env("CACHE_STORE", "database").create()
}

#[laravel::test(app = app_with_the_cache_of_a_panel)]
async fn the_longest_domain_has_an_answer_too(app: Application) -> laravel::Result<()> {
    let mut shop = Shop::unreached(&app, 404).await?;
    let label = "a".repeat(55);
    let domain = format!("{label}.{label}.{label}.{label}.example.com");
    update!(shop.site { domain }).await?;
    let dns = dns(&app, &["198.51.100.7"]);
    let _http = client::fake().with("https://*", client::response().status(200));
    for asked in [1, 1] {
        assert_eq!(shop.stops(&app).await["reason"]["part"], "visitors");
        assert_eq!(dns.asked.load(Ordering::Relaxed), asked);
    }
    // Another health path is another question.
    update!(shop.site { health_path: "/health" }).await?;
    assert_eq!(shop.stops(&app).await["reason"]["part"], "visitors");
    assert_eq!(dns.asked.load(Ordering::Relaxed), 2);
    Ok(())
}

/// One record goes through Cloudflare, and an old one does not.
#[laravel::test]
async fn an_old_record_beside_cloudflare_is_the_only_wrong_one(app: Application) -> laravel::Result<()> {
    let shop = Shop::unreached(&app, 404).await?;
    dns(&app, &["104.16.0.9", "2001:db8::9"]);
    let _http = client::fake().prevent_stray_requests().with(
        &format!("https://{}/up", shop.site.domain),
        client::response().status(200),
    );
    let stops = shop.stops(&app).await;
    let text = stops["reason"]["text"].as_str().unwrap();
    assert!(text.starts_with("Some visitors land on another server."), "{text}");
    assert_eq!(
        stops["reason"]["repair"],
        "The AAAA record points to 2001:db8::9. Remove it."
    );
    Ok(())
}

/// An error of the app says enough, and a site that works has no such card at all.
#[laravel::test]
async fn nobody_looks_at_the_way_when_the_app_says_what_is_wrong(app: Application) -> laravel::Result<()> {
    let mut shop = Shop::down().await?;
    let dns = dns(&app, &["104.16.0.9"]);
    let http = client::fake().prevent_stray_requests();
    let runner = FakeRemote::new().install(&app);
    runner.on_key("site.look", refused(shop.since));
    assert_eq!(shop.stops(&app).await["reason"]["part"], "database");

    update!(shop.site { status: SiteStatus::Up }).await?;
    update!(HealthCheck::query().filter(HealthCheck::site_id.eq(shop.site.id)) { status_code: 200 }).await?;
    assert_eq!(shop.stops(&app).await, Value::Null);
    assert_eq!(dns.asked.load(Ordering::Relaxed), 0);
    http.assert_nothing_sent();
    Ok(())
}
