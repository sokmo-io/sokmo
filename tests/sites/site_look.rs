//! Where a site that is down stops, on its page.

use crate::support::{self, FakeRemote};

use app::models::{
    DeploymentStatus, DeploymentStep, HealthCheck, Release, Runtime, Server, ServerMetric, Site, SiteStatus,
    StepStatus, Team, User,
};
use app::notifications::SiteMonitor;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde_json::{Value, json};
use sokmo_engine::FakeResponse;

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
    assert_eq!(live_at().await, Some(json!(asked.plus(14.minutes()))));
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
    }
    update!(deploy {
        status: DeploymentStatus::RolledBack
    })
    .await?;
    assert_eq!(live_at().await, None);
    Ok(())
}
