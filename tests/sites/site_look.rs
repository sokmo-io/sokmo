//! Where a site that is down stops, on its page.

use crate::support::{self, FakeRemote};

use app::models::{HealthCheck, Server, ServerMetric, Site, SiteStatus, Team, User};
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

fn refused(at: Timestamp) -> FakeResponse {
    let unit = json!({ "state": "running", "since": 1_700_000_000 });
    let look = json!({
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
    });
    FakeResponse::ok().stdout(look.to_string())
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
        json!({ "part": "database", "text": "The database refuses the password of the app." })
    );
    let states: Vec<_> = stops["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| part["state"].clone())
        .collect();
    assert_eq!(states, ["ok", "ok", "bad", "ok"]);
    assert_eq!(stops["parts"][3]["cut"], "Password refused");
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
