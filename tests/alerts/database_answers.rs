//! A database program that stops: one message for all of its sites, none for work of Sokmo itself, and
//! the way back.

use std::sync::atomic::Ordering;

use crate::support;

use app::actions::{database_answers, health, server_changes};
use app::jobs::AskDatabases;
use app::models::{
    AccessToken, AuditLog, DatabaseMonitor, Membership, ProgramState, Server, ServerChange, ServerDatabase, ServerRole,
    ServerStatus, ServerUpdate, Site, SiteStatus, Team, TeamRole, TokenScope, User,
};
use app::notifications::{Channel, ChannelKind, ChannelSecrets, Delivery, EventType, Outage, SiteMonitor};
use laravel::db::Json;
use laravel::model::{create, joined, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::{Dates, Timestamp};
use serde_json::{Value, json};
use sokmo_engine::{FakeHealthChecker, FakeResponse, FakeRunner, HealthChecker, HealthError, HealthResponse};

use EventType::{DatabaseDown, DatabaseRecovered, DatabaseUnchecked, SiteDown};

const HOUR: u64 = 3600;

struct Shop {
    owner: User,
    team: Team,
    db: Server,
    sites: Vec<Site>,
}

/// What the agent answers about MySQL.
fn answer(answers: bool, uptime: u64, busy: bool) -> FakeResponse {
    let mut program = json!({"kind": "mysql", "answers": answers});
    if !answers {
        program["state"] = json!("stopped");
    }
    FakeResponse::ok().stdout(json!({"uptime": uptime, "busy": busy, "programs": [program]}).to_string())
}

/// `shop-0` keeps answering its check, as a site without a check of its database does.
struct AllButTheFirst;

#[async_trait::async_trait]
impl HealthChecker for AllButTheFirst {
    async fn check(&self, url: &str) -> Result<HealthResponse, HealthError> {
        Ok(HealthResponse {
            status: if url.contains("shop-0") { 200 } else { 500 },
            elapsed: std::time::Duration::from_millis(20),
        })
    }
}

impl Shop {
    /// Two sites on `web-1` with their data in the MySQL of `db-1`.
    async fn new(app: &Application, agent: &str) -> laravel::Result<Self> {
        let (owner, team) = support::owner().await?;
        let server = async |name: &str, role: ServerRole| {
            let mut server = Server::factory()
                .recycle(&team)
                .create()
                .name(name)
                .role(role)
                .status(ServerStatus::Ready)
                .await?;
            update!(server {
                host_key: "ssh-ed25519 AAAAexample",
                host_key_fingerprint: "SHA256:example",
                ssh_user: "sokmo",
                agent_private_key: "fake key",
                agent_version: Some(agent.to_owned()),
            })
            .await?;
            Ok::<_, laravel::Error>(server)
        };
        let web = server("web-1", ServerRole::App).await?;
        let db = server("db-1", ServerRole::Database).await?;
        create!(ServerDatabase {
            server_id: db.id,
            kind: "mysql",
            version: "9.7",
            state: ProgramState::Ready,
            actor: "Alex",
        })
        .await?;
        let mut sites = Vec::new();
        for number in 0..2 {
            let (mut site, _) = support::site_with_releases(&team, 1).await?;
            update!(site {
                server_id: web.id,
                project_id: web.project_id,
                name: format!("shop-{number}"),
                domain: format!("shop-{number}.example.com"),
                database: "server",
                database_kind: "mysql",
                database_server_id: Some(db.id),
                database_network: Some("private"),
            })
            .await?;
            sites.push(site);
        }
        let secrets = ChannelSecrets::Slack {
            url: "https://hooks.slack.com/services/T0/B0/pager".into(),
        };
        create!(Channel {
            team_id: team.id,
            kind: ChannelKind::Slack,
            name: "pager",
            target: "hooks.slack.com/…",
            secrets,
            events: EventType::SUBSCRIBABLE.to_vec(),
        })
        .await?;
        app.travel_to("2026-12-22T06:00:30Z".parse::<Timestamp>()?);
        Ok(Self { owner, team, db, sites })
    }

    /// The checks of one minute.
    async fn minute(&self, app: &Application, mysql: FakeResponse, sites: &dyn HealthChecker) -> laravel::Result<()> {
        support::FakeRemote::new()
            .install(app)
            .on_key("database.answers", mysql);
        app.job(AskDatabases).await.assert_succeeded();
        health::check_all(sites).await?;
        app.travel(1.minute());
        Ok(())
    }

    async fn stopped(&self, app: &Application, minutes: usize) -> laravel::Result<()> {
        for _ in 0..minutes {
            self.minute(app, answer(false, HOUR, false), &AllButTheFirst).await?;
        }
        Ok(())
    }

    async fn sent(&self) -> laravel::Result<Vec<Delivery>> {
        Delivery::query().order_by(Delivery::id).get().await
    }

    async fn events(&self) -> laravel::Result<Vec<EventType>> {
        Ok(self
            .sent()
            .await?
            .into_iter()
            .map(|sent| sent.event.known().unwrap())
            .collect())
    }

    async fn page(&self, app: &Application, path: String) -> Value {
        let response = app.get(&path).acting_as(&self.owner).await;
        response.assert_ok();
        serde_json::to_value(&response.assert_inertia().page().props).unwrap()
    }

    /// What the page after this answer says once.
    async fn flash(&self, app: &Application, after: &laravel::testing::TestResponse) -> Value {
        after.assert_redirect();
        let page = app
            .get(format!("/servers/{}", self.db.public_id))
            .acting_as(&self.owner)
            .with_cookies_from(after)
            .await;
        serde_json::to_value(&page.assert_ok().assert_inertia().page().flash).unwrap()
    }

    async fn start(&self, app: &Application, user: &User, kind: &str) -> laravel::testing::TestResponse {
        app.post(format!("/servers/{}/databases/{kind}/start", self.db.public_id))
            .acting_as(user)
            .from(&format!("/servers/{}", self.db.public_id))
            .await
    }
}

fn starting(answers: bool, log: &[&str]) -> impl Fn(&Application) -> FakeRunner {
    let text = json!({"answers": answers, "starting": false, "log": log}).to_string();
    move |app| {
        let runner = support::FakeRemote::new().install(app);
        runner.on_key("database.start", FakeResponse::ok().stdout(text.clone()));
        runner
    }
}

#[laravel::test]
async fn a_database_that_stops_is_one_message_for_all_its_sites(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.15.0").await?;
    shop.minute(&app, answer(true, HOUR, false), &FakeHealthChecker::always(200))
        .await?;
    assert_eq!(DatabaseMonitor::query().count().await?, 0);

    shop.stopped(&app, 2).await?;
    assert!(shop.sent().await?.is_empty());
    let page = shop.page(&app, format!("/servers/{}", shop.db.public_id)).await;
    assert_eq!(page["stopped"], json!([]));
    shop.stopped(&app, 4).await?;

    // The site that is down for the same reason has no message of its own.
    assert_eq!(shop.events().await?, [DatabaseDown]);
    let message = &shop.sent().await?[0].message;
    assert_eq!(message.title, "MySQL is not running on db-1");
    assert_eq!(
        message.text,
        "MySQL has not accepted connections since 06:01 UTC. Pages that need data fail, even on sites that pass \
         their health check. Start it on the server's page. Sokmo tells you when it works again."
    );
    let facts: Vec<_> = message
        .facts
        .iter()
        .map(|fact| (fact.label.as_str(), fact.value.as_str()))
        .collect();
    assert_eq!(
        facts,
        [
            ("Server", "db-1"),
            ("Sites that use it", "shop-0.example.com, shop-1.example.com"),
            ("Down now", "shop-1.example.com"),
        ]
    );
    let outage = Outage::query().filter(Outage::ended_at.is_null()).get().await?;
    assert_eq!(outage.len(), 1);
    assert_eq!(outage[0].database_kind.as_deref(), Some("mysql"));

    // It comes and goes: the pages follow it at once, and the message waits until it stays.
    let stopped = async || shop.page(&app, format!("/servers/{}", shop.db.public_id)).await;
    for answers in [true, true, false, true, true] {
        shop.minute(&app, answer(answers, HOUR, false), &AllButTheFirst).await?;
        let page = stopped().await;
        assert_eq!(page["stopped"].as_array().map(Vec::len), Some(usize::from(!answers)));
        assert_eq!(page["outage"]["answers_since"].is_string(), answers);
        assert_eq!(shop.events().await?, [DatabaseDown]);
    }
    for _ in 0..2 {
        shop.minute(&app, answer(true, HOUR, false), &FakeHealthChecker::always(200))
            .await?;
    }
    assert_eq!(shop.events().await?, [DatabaseDown, DatabaseRecovered]);
    let message = &shop.sent().await?[1].message;
    assert_eq!(message.title, "MySQL is working again on db-1");
    assert_eq!(
        message.text,
        "MySQL accepts connections again after 9 minutes. It went down 2 times. \
         Sokmo goes on checking your live sites and alerts you if one stays down."
    );
    assert_eq!(DatabaseMonitor::query().count().await?, 0);
    assert_eq!(Outage::query().filter(Outage::ended_at.is_null()).count().await?, 0);
    Ok(())
}

/// Whoever starts it on a full disk sees it stop again.
#[laravel::test]
async fn the_alert_says_when_the_disk_of_the_database_is_almost_full(app: Application) -> laravel::Result<()> {
    for (used, minutes_ago, said) in [(97, 5, true), (89, 5, false), (97, 60, false)] {
        let _queue = queue::fake();
        let shop = Shop::new(&app, "0.15.0").await?;
        let earlier = Delivery::query().count().await?;
        create!(app::models::ServerMetric {
            server_id: shop.db.id,
            captured_at: laravel::now().minus(minutes_ago.minutes()),
            root_used_percent: Some(used),
            home_same_fs: Some(true),
        })
        .await?;
        shop.stopped(&app, 4).await?;
        let sent = shop.sent().await?;
        assert_eq!(sent.len() as i64, earlier as i64 + 1);
        let end = if said {
            "their health check. The disk of the server is 97% full, and a full disk can stop a database. Free some \
             space first. Start it on the server's page. Sokmo tells you when it works again."
        } else {
            "their health check. Start it on the server's page. Sokmo tells you when it works again."
        };
        let text = &sent.last().unwrap().message.text;
        assert!(text.ends_with(end), "{used} {minutes_ago}: {text}");
        for site in shop.sites {
            site.delete().await?;
        }
        DatabaseMonitor::query().delete().await?;
    }
    Ok(())
}

#[laravel::test]
async fn a_site_that_stays_down_gets_its_own_alert_afterwards(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.15.0").await?;
    shop.stopped(&app, 4).await?;
    for minute in 0..4 {
        assert_eq!(shop.events().await?.len(), 1 + minute / 3);
        shop.minute(&app, answer(true, HOUR, false), &AllButTheFirst).await?;
    }
    assert_eq!(shop.events().await?, [DatabaseDown, DatabaseRecovered]);
    // The site's own server is asked first whether something changed there, which can take some minutes.
    for _ in 0..6 {
        shop.minute(&app, answer(true, HOUR, false), &AllButTheFirst).await?;
    }
    assert_eq!(shop.events().await?, [DatabaseDown, DatabaseRecovered, SiteDown]);
    Ok(())
}

#[laravel::test]
async fn a_database_that_comes_and_goes_does_not_hide_a_site_that_is_down(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.15.0").await?;
    for minute in 0..12 {
        shop.minute(&app, answer(minute % 2 == 1, HOUR, false), &AllButTheFirst)
            .await?;
    }
    assert_eq!(shop.events().await?, [SiteDown]);
    assert!(shop.sent().await?[0].message.title.contains("shop-1"));
    Ok(())
}

#[laravel::test]
async fn work_on_the_server_does_not_count(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let up = FakeHealthChecker::always(200);
    let shop = Shop::new(&app, "0.15.0").await?;
    // Just started, then an update of the program, then it is back.
    for (uptime, busy) in [(20, false), (80, false), (140, false), (200, true), (260, true)] {
        shop.minute(&app, answer(false, uptime, busy), &up).await?;
    }
    shop.minute(&app, answer(true, 320, false), &up).await?;
    assert!(shop.sent().await?.is_empty());

    // An apt that hangs hides a stopped database for ten minutes, not for ever.
    for _ in 0..12 {
        shop.minute(&app, answer(false, HOUR, true), &up).await?;
    }
    assert!(shop.sent().await?.is_empty());
    shop.minute(&app, answer(false, HOUR, true), &up).await?;
    assert_eq!(shop.events().await?, [DatabaseDown]);
    Ok(())
}

#[laravel::test]
async fn an_older_agent_is_not_asked(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.14.0").await?;
    let remote = support::FakeRemote::new();
    let connections = remote.connections.clone();
    remote.install(&app);
    for _ in 0..4 {
        app.job(AskDatabases).await.assert_succeeded();
        health::check_all(&AllButTheFirst).await?;
        app.travel(1.minute());
    }
    assert_eq!(connections.load(Ordering::Relaxed), 0);
    assert_eq!(DatabaseMonitor::query().count().await?, 0);
    assert_eq!(shop.events().await?, [SiteDown]);
    shop.start(&app, &shop.owner, "mysql").await.assert_redirect();
    assert_eq!(connections.load(Ordering::Relaxed), 0);
    Ok(())
}

#[laravel::test]
async fn no_answer_from_the_server_says_nothing_about_the_database(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.15.0").await?;
    let up = FakeHealthChecker::always(200);
    shop.stopped(&app, 2).await?;
    for strange in [
        FakeResponse::exit(1),
        FakeResponse::ok().stdout("{"),
        FakeResponse::exit(255),
    ] {
        shop.minute(&app, strange, &up).await?;
    }
    let row = DatabaseMonitor::query().first().await?.unwrap();
    assert_eq!((row.consecutive_failures, row.down_since), (2, None));

    // After a longer gap the count starts again.
    app.travel(20.minutes());
    shop.stopped(&app, 2).await?;
    assert!(shop.sent().await?.is_empty());
    shop.stopped(&app, 1).await?;
    assert_eq!(shop.events().await?, [DatabaseDown]);

    // An old answer says nothing about now.
    app.travel(11.minutes());
    let page = shop.page(&app, format!("/servers/{}", shop.db.public_id)).await;
    assert_eq!(page["stopped"], json!([]));
    Ok(())
}

#[laravel::test]
async fn a_restart_that_it_did_not_survive_is_in_the_same_message(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.15.0").await?;
    let change = create!(ServerChange {
        server_id: shop.db.id,
        record: 7,
        happened_at: laravel::now().minus(1.minute()).timestamp(),
        checked_at: laravel::now().timestamp(),
        checked_by_server: laravel::now().timestamp().as_second().unsigned_abs(),
        restarted: true,
        automatic: false,
        programs: Json(Vec::new()),
        more_programs: 0,
        sites: 0,
        stopped: Json(Vec::new()),
        more_stopped: 0,
        told_services: Some(Json(Vec::new())),
        told_sites: Json(Vec::new()),
        services: Json(serde_json::from_value(
            json!([{"unit": "mysql.service", "site": null}])
        )?),
    })
    .await?;
    shop.stopped(&app, 2).await?;
    // The database's own message is on its way, so this one waits.
    server_changes::tell().await?;
    assert!(shop.sent().await?.is_empty());
    shop.stopped(&app, 2).await?;
    app.travel(3.minutes());
    server_changes::tell().await?;
    assert_eq!(shop.events().await?, [DatabaseDown]);
    let message = &shop.sent().await?[0].message;
    assert!(
        message.text.contains(" db-1 restarted at 05:59 UTC."),
        "{}",
        message.text
    );
    assert!(change.fresh().await?.unwrap().told_at.is_some());
    Ok(())
}

#[laravel::test]
async fn nobody_hears_of_a_database_that_no_site_uses(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.15.0").await?;
    shop.stopped(&app, 3).await?;
    for mut site in shop.sites.clone() {
        update!(site {
            database: "none",
            database_server_id: None::<u64>,
            database_network: None::<String>,
        })
        .await?;
    }
    shop.stopped(&app, 1).await?;
    assert_eq!(shop.events().await?, [DatabaseDown]);
    assert_eq!(DatabaseMonitor::query().count().await?, 0);
    assert_eq!(Outage::query().filter(Outage::ended_at.is_null()).count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn every_page_says_it_with_the_same_facts(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.15.0").await?;
    shop.stopped(&app, 3).await?;

    let page = shop.page(&app, format!("/servers/{}", shop.db.public_id)).await;
    let stopped = &page["stopped"][0];
    assert_eq!(stopped["kind"], "mysql");
    assert_eq!((&stopped["used_by"], &stopped["down"]), (&json!(2), &json!(1)));
    // The one that is down comes first.
    assert_eq!(stopped["sites"][0]["name"], "shop-1");
    assert_eq!(page["outage"]["kind"], "database");
    assert_eq!(page["outage"]["name"], "MySQL on db-1");

    for (site, status) in shop.sites.iter().zip([SiteStatus::Up, SiteStatus::Down]) {
        assert_eq!(site.fresh().await?.unwrap().status, status);
        let page = shop.page(&app, format!("/sites/{}", site.public_id)).await;
        assert_eq!(page["database_stopped"]["kind"], "mysql");
        assert_eq!(page["database_stopped"]["server_name"], "db-1");
    }

    let page = shop.page(&app, "/servers".into()).await;
    let marked = page["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|server| server["name"] == "db-1")
        .unwrap();
    assert_eq!(marked["marks"]["stopped"], json!(["mysql"]));

    let page = shop.page(&app, "/".into()).await;
    let line = &page["troubles"][0];
    assert_eq!(line["kind"], "database");
    assert_eq!(line["programs"], json!(["mysql"]));
    assert_eq!((&line["sites"], &line["down"]), (&json!(2), &json!(1)));
    assert_eq!(page["summary"]["servers"]["stopped"], 1);
    Ok(())
}

#[laravel::test]
async fn starting_it_ends_the_alarm_at_once(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.15.0").await?;
    shop.stopped(&app, 3).await?;

    // It does not start: the reason comes back, and the alarm stays.
    starting(false, &["[ERROR] Could not open the log: No space left on device"])(&app);
    let response = shop.start(&app, &shop.owner, "mysql").await;
    let flash = shop.flash(&app, &response).await;
    assert_eq!(flash["not_started"]["kind"], "mysql");
    assert_eq!(
        flash["not_started"]["log"][0],
        "[ERROR] Could not open the log: No space left on device"
    );
    assert_eq!(DatabaseMonitor::query().count().await?, 1);

    starting(true, &[])(&app);
    let response = shop.start(&app, &shop.owner, "mysql").await;
    assert_eq!(
        shop.flash(&app, &response).await["success"],
        "MySQL takes connections again."
    );
    assert_eq!(DatabaseMonitor::query().count().await?, 0);
    assert_eq!(shop.events().await?, [DatabaseDown, DatabaseRecovered]);
    let monitors = SiteMonitor::query()
        .filter(SiteMonitor::consecutive_failures.gt(0))
        .count()
        .await?;
    assert_eq!(monitors, 0);

    let audit: Vec<String> = AuditLog::query()
        .filter(AuditLog::action.eq("server.database_start"))
        .order_by(AuditLog::id)
        .get()
        .await?
        .into_iter()
        .map(|row| row.result)
        .collect();
    assert_eq!(audit, ["failed", "succeeded"]);
    Ok(())
}

#[laravel::test]
async fn only_who_may_change_the_server_starts_a_program_that_is_there(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.15.0").await?;
    let runner = starting(true, &[])(&app);
    let (stranger, _) = support::owner().await?;
    shop.start(&app, &stranger, "mysql").await.assert_not_found();
    for role in [TeamRole::Deployer, TeamRole::Viewer] {
        let user = User::factory().create().current_team_id(shop.team.id).await?;
        user.teams()
            .attach((shop.team.id, joined!(Membership { role })))
            .await?;
        shop.start(&app, &user, "mysql").await.assert_forbidden();
    }
    for kind in ["mariadb", "mysql;reboot"] {
        shop.start(&app, &shop.owner, kind).await.assert_not_found();
    }
    assert!(runner.history().is_empty());
    Ok(())
}

#[laravel::test]
async fn an_agent_hears_the_same_over_mcp(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.15.0").await?;
    let token = AccessToken::issue(&shop.owner, "claude", TokenScope::Read).await?;
    let call = async |tool: &str, arguments: Value| {
        let body = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": arguments},
        });
        let response = app
            .post("/mcp")
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", "2025-06-18")
            .token(&token.plain_text)
            .body(body.to_string())
            .await;
        response.json()["result"]["structuredContent"].clone()
    };
    let database = async || {
        let list = call("list_servers", json!({})).await;
        let servers = list["servers"].as_array().unwrap().clone();
        let server = servers.into_iter().find(|server| server["name"] == "db-1").unwrap();
        let programs = server["databases"].as_array().unwrap().clone();
        programs.into_iter().find(|program| program["kind"] == "mysql").unwrap()
    };
    let site = json!({"site_id": shop.sites[0].id});
    shop.stopped(&app, 2).await?;
    assert_eq!(database().await["stopped"], Value::Null);
    assert_eq!(call("site_status", site.clone()).await["database_stopped"], Value::Null);

    shop.stopped(&app, 1).await?;
    let said = json!({"what": "MySQL on db-1 does not run.", "since": "2026-12-22T06:00:30Z"});
    assert_eq!(database().await["stopped"], said);
    let status = call("site_status", site).await;
    assert_eq!(status["database_stopped"], said);
    assert_eq!(status["site"]["status"], "up");
    Ok(())
}

#[laravel::test]
async fn the_page_says_since_when_it_is_stopped_this_time(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.15.0").await?;
    // From 06:00:30 on.
    shop.stopped(&app, 3).await?;
    for _ in 0..2 {
        shop.minute(&app, answer(true, HOUR, false), &FakeHealthChecker::always(200))
            .await?;
    }
    shop.stopped(&app, 2).await?;
    let props = shop.page(&app, format!("/servers/{}", shop.db.public_id)).await;
    assert_eq!(props["stopped"][0]["since"], "2026-12-22T06:05:30Z", "{props}");
    // The outage keeps its start, and the message says how long all of it was.
    for _ in 0..3 {
        shop.minute(&app, answer(true, HOUR, false), &FakeHealthChecker::always(200))
            .await?;
    }
    let messages = shop.sent().await?;
    let back = messages.iter().find(|sent| sent.event == DatabaseRecovered).unwrap();
    let said = "MySQL accepts connections again after 7 minutes. It went down 2 times.";
    assert!(back.message.text.starts_with(said), "{}", back.message.text);
    Ok(())
}

#[laravel::test]
async fn a_start_that_did_not_work_ends_the_good_checks(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.15.0").await?;
    let good = async || {
        shop.minute(&app, answer(true, HOUR, false), &FakeHealthChecker::always(200))
            .await
    };
    shop.stopped(&app, 3).await?;
    good().await?;
    good().await?;
    // It stops again, and somebody presses Start on a page that is still open.
    starting(false, &["[ERROR] No space left on device"])(&app);
    shop.start(&app, &shop.owner, "mysql").await.assert_redirect();
    let monitor = DatabaseMonitor::query().first_or_fail().await?;
    assert_eq!(monitor.consecutive_failures, 1);
    good().await?;
    good().await?;
    assert_eq!(shop.events().await?, [DatabaseDown]);
    good().await?;
    assert_eq!(shop.events().await?, [DatabaseDown, DatabaseRecovered]);
    Ok(())
}

#[laravel::test]
async fn the_end_of_its_outage_keeps_failures_of_a_site_that_began_after_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.15.0").await?;
    for _ in 0..3 {
        shop.minute(&app, answer(false, HOUR, false), &FakeHealthChecker::always(200))
            .await?;
    }
    for _ in 0..3 {
        shop.minute(&app, answer(true, HOUR, false), &AllButTheFirst).await?;
    }
    let failures: Vec<i32> = SiteMonitor::query()
        .filter(SiteMonitor::site_id.eq(shop.sites[1].id))
        .pluck(SiteMonitor::consecutive_failures)
        .await?;
    assert_eq!(failures, [3]);
    Ok(())
}

/// Nobody knows how the program was while the panel was off.
#[laravel::test]
async fn a_database_that_is_back_was_not_down_for_the_hours_without_checks(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.15.0").await?;
    shop.stopped(&app, 5).await?;
    app.travel(6.hours());
    for _ in 0..3 {
        shop.minute(&app, answer(true, HOUR, false), &FakeHealthChecker::always(200))
            .await?;
    }
    let messages = shop.sent().await?;
    let back = messages.iter().find(|sent| sent.event == DatabaseRecovered).unwrap();
    let said = "MySQL accepts connections again after 4 minutes or more, with a period without checks.";
    assert!(back.message.text.starts_with(said), "{}", back.message.text);
    Ok(())
}

fn unchecked(busy: bool, missing: bool) -> FakeResponse {
    let mut reply = json!({"uptime": HOUR, "busy":busy, "programs":[], "unchecked":[]});
    if !missing {
        reply["unchecked"] = json!([{"kind":"mysql","reason":"missing"}]);
    }
    FakeResponse::ok().stdout(reply.to_string())
}

impl Shop {
    async fn missed(&self, app: &Application, minutes: usize) -> laravel::Result<()> {
        for _ in 0..minutes {
            self.minute(app, unchecked(false, false), &FakeHealthChecker::always(200))
                .await?;
        }
        Ok(())
    }

    async fn overview(&self, app: &Application) -> Value {
        self.page(app, format!("/servers/{}", self.db.public_id)).await
    }
}

#[laravel::test]
async fn a_used_program_left_out_for_eleven_minutes_has_one_warning(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.22.0").await?;
    for _ in 0..11 {
        shop.minute(&app, unchecked(false, true), &FakeHealthChecker::always(200))
            .await?;
    }
    assert_eq!(shop.events().await?, [DatabaseUnchecked]);
    let message = &shop.sent().await?[0].message;
    assert_eq!(message.title, "Sokmo cannot check MySQL on db-1");
    assert!(message.text.contains("Repair"));
    assert_eq!(shop.overview(&app).await["unchecked_databases"][0]["kind"], "mysql");
    shop.missed(&app, 12).await?;
    assert_eq!(shop.sent().await?.len(), 1);
    assert_eq!(Outage::query().count().await?, 0);
    shop.minute(&app, answer(true, HOUR, false), &FakeHealthChecker::always(200))
        .await?;
    assert_eq!(shop.overview(&app).await["unchecked_databases"], json!([]));
    assert_eq!(shop.sent().await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn a_published_agent_omitting_mysql_does_not_start_a_warning(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.21.0").await?;
    for _ in 0..12 {
        let old = FakeResponse::ok().stdout(r#"{"uptime":3600,"programs":[]}"#);
        shop.minute(&app, old, &FakeHealthChecker::always(200)).await?;
    }
    assert!(shop.sent().await?.is_empty());
    assert_eq!(shop.overview(&app).await["unchecked_databases"], json!([]));
    // An automatic update can arrive before the panel learns the new version.
    shop.missed(&app, 11).await?;
    assert_eq!(shop.sent().await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn nine_minutes_without_a_check_give_no_head_start_to_an_outage(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.22.0").await?;
    shop.missed(&app, 10).await?;
    let page = shop.overview(&app).await;
    assert_eq!(page["stopped"], json!([]));
    assert_eq!(page["unchecked_databases"], json!([]));
    shop.stopped(&app, 2).await?;
    assert!(shop.sent().await?.is_empty());
    shop.stopped(&app, 1).await?;
    assert_eq!(shop.events().await?, [DatabaseDown]);
    shop.missed(&app, 11).await?;
    assert_eq!(shop.events().await?.len(), 2);
    assert_eq!(shop.sent().await?[1].message.title, "Sokmo cannot check MySQL on db-1");
    assert_eq!(Outage::query().filter(Outage::ended_at.is_null()).count().await?, 1);
    for _ in 0..3 {
        shop.minute(&app, answer(true, HOUR, false), &FakeHealthChecker::always(200))
            .await?;
    }
    assert_eq!(shop.events().await?[2], DatabaseRecovered);
    Ok(())
}

#[laravel::test]
async fn a_reported_check_failure_ends_when_the_database_is_silent(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.22.0").await?;
    shop.missed(&app, 11).await?;
    shop.stopped(&app, 1).await?;
    assert_eq!(shop.overview(&app).await["unchecked_databases"], json!([]));
    shop.stopped(&app, 2).await?;
    assert_eq!(shop.events().await?, [DatabaseUnchecked, DatabaseDown]);
    Ok(())
}

#[laravel::test]
async fn work_and_a_lost_connection_do_not_count_as_failed_checks(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.22.0").await?;
    let mut program = ServerDatabase::on(shop.db.id).await?.unwrap();
    update!(program {
        state: ProgramState::Installing
    })
    .await?;
    shop.missed(&app, 12).await?;
    update!(program {
        state: ProgramState::Ready
    })
    .await?;
    for _ in 0..12 {
        shop.minute(&app, unchecked(true, false), &FakeHealthChecker::always(200))
            .await?;
    }
    assert!(shop.sent().await?.is_empty());
    shop.missed(&app, 8).await?;
    // Five lost polls leave six minutes between replies, beyond the shared gap.
    for _ in 0..5 {
        shop.minute(&app, FakeResponse::exit(255), &FakeHealthChecker::always(200))
            .await?;
    }
    shop.missed(&app, 1).await?;
    assert!(shop.sent().await?.is_empty());
    shop.missed(&app, 10).await?;
    assert_eq!(shop.sent().await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn an_unchecked_program_does_not_hide_another_outage_or_a_site(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = Shop::new(&app, "0.22.0").await?;
    let site = &mut shop.sites[0];
    update!(site {
        database_kind: "postgresql"
    })
    .await?;
    for _ in 0..11 {
        let reply = json!({"uptime": HOUR, "programs":[{"kind":"postgresql","answers":false}],
            "unchecked":[{"kind":"mysql","reason":"missing"}]});
        shop.minute(&app, FakeResponse::ok().stdout(reply.to_string()), &AllButTheFirst)
            .await?;
    }
    let page = shop.overview(&app).await;
    assert_eq!(page["stopped"][0]["kind"], "postgresql");
    assert_eq!(page["unchecked_databases"][0]["kind"], "mysql");
    assert_eq!(
        page["unchecked_databases"][0]["reason"],
        "The program that checks connections is missing."
    );
    assert!(shop.events().await?.contains(&SiteDown));
    assert_eq!(shop.events().await?.len(), 3);
    Ok(())
}

#[laravel::test]
async fn a_refused_restart_says_what_to_do_without_command_output(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.22.0").await?;
    let reason =
        "It is running, but Sokmo could not check its connections. Check the database installation on the server.";
    for (line, expected) in [
        (
            format!("Error: {reason}"),
            format!("Sokmo did not restart MySQL. {reason}"),
        ),
        (
            "Error: Sokmo could not check whether it started. Check the database installation on the server.".into(),
            "Sokmo asked the server to start MySQL. Sokmo could not check whether it started. Check the database installation on the server.".into(),
        ),
        (
            "private details".into(),
            "Sokmo could not confirm the start of MySQL. The start command exited with code 1. Try again.".into(),
        ),
    ] {
        support::FakeRemote::new()
            .install(&app)
            .on_key("database.start", FakeResponse::exit(1).stderr(line));
        let reply = app
            .post(format!("/servers/{}/databases/mysql/start", shop.db.public_id))
            .acting_as(&shop.owner)
            .json(json!({}))
            .await;
        reply.assert_status(422);
        assert_eq!(reply.json()["errors"]["program"][0], expected);
    }
    Ok(())
}

async fn mixed(app: &Application, period: usize, minutes: usize) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(app, "0.22.0").await?;
    for minute in 1..=minutes {
        let missed = minute % period == 0;
        let reply = if missed {
            unchecked(false, false)
        } else {
            answer(false, HOUR, false)
        };
        shop.minute(app, reply, &AllButTheFirst).await?;
        let reported = minute - minute / period >= 3;
        assert_eq!(
            shop.events().await?.contains(&DatabaseDown),
            reported,
            "minute {minute}"
        );
        // Until the outage is reported, only a minute that was silent itself speaks for the sites.
        assert_eq!(
            database_answers::explained(&shop.sites)
                .await?
                .contains(&shop.sites[1].id),
            reported || !missed,
            "minute {minute}"
        );
    }
    assert_eq!(shop.events().await?.iter().filter(|&&e| e == DatabaseDown).count(), 1);
    Ok(())
}

impl Shop {
    /// Both servers have said that nothing changed on them, so no alert waits for that answer.
    async fn nothing_changed(&self) -> laravel::Result<()> {
        for server_id in [self.db.id, self.sites[1].server_id] {
            create!(ServerUpdate {
                server_id,
                report: Json(json!({})),
                answered_at: laravel::now().plus(1.hour()).timestamp(),
            })
            .await?;
        }
        Ok(())
    }
}

/// The two checks of one minute run side by side, so the one of the sites can end first.
#[laravel::test]
async fn sites_that_are_checked_first_leave_the_message_to_their_database(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.22.0").await?;
    shop.nothing_changed().await?;
    for _ in 0..4 {
        health::check_all(&AllButTheFirst).await?;
        support::FakeRemote::new()
            .install(&app)
            .on_key("database.answers", answer(false, HOUR, false));
        app.job(AskDatabases).await.assert_succeeded();
        app.travel(1.minute());
    }
    assert_eq!(shop.events().await?, [DatabaseDown]);
    Ok(())
}

/// A check that broke after one silent minute says nothing about the sites.
#[laravel::test]
async fn sites_alert_when_only_the_first_check_was_silent(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.22.0").await?;
    shop.nothing_changed().await?;
    shop.stopped(&app, 1).await?;
    for _ in 0..4 {
        shop.minute(&app, unchecked(false, false), &AllButTheFirst).await?;
    }
    assert_eq!(shop.events().await?, [SiteDown]);
    Ok(())
}

#[laravel::test]
async fn alternating_silence_and_failed_checks_reach_the_team(app: Application) -> laravel::Result<()> {
    mixed(&app, 2, 40).await
}

#[laravel::test]
async fn two_silent_minutes_then_one_failed_check_reach_the_team(app: Application) -> laravel::Result<()> {
    mixed(&app, 3, 42).await
}

#[laravel::test]
async fn a_busy_hour_does_not_hide_a_broken_check(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.22.0").await?;
    for minute in 0..60 {
        shop.minute(&app, unchecked(true, false), &FakeHealthChecker::always(200))
            .await?;
        assert_eq!(shop.events().await?.len(), usize::from(minute >= 20));
    }
    assert_eq!(shop.events().await?, [DatabaseUnchecked]);
    Ok(())
}

#[laravel::test]
async fn an_outage_that_nobody_can_check_any_more_is_not_called_still_down(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.22.0").await?;
    let mut channel = Channel::query().first_or_fail().await?;
    update!(channel {
        escalate_after: Some(15_i16)
    })
    .await?;
    shop.stopped(&app, 3).await?;
    shop.missed(&app, 10).await?;
    // It was silent a moment ago, so that stays the best thing to say.
    let page = shop.overview(&app).await;
    assert_eq!(page["stopped"][0]["kind"], "mysql");
    assert_eq!(page["stopped"][0]["since"], "2026-12-22T06:00:30Z");
    assert_eq!(page["unchecked_databases"], json!([]));
    assert_eq!(shop.events().await?, [DatabaseDown]);
    shop.missed(&app, 1).await?;
    let page = shop.overview(&app).await;
    assert_eq!(page["stopped"], json!([]));
    assert_eq!(page["unchecked_databases"][0]["kind"], "mysql");
    shop.missed(&app, 20).await?;
    app::notifications::escalate_outages().await?;
    assert_eq!(shop.events().await?, [DatabaseDown, DatabaseUnchecked]);
    // Silent once more: the outage goes on, and the second channel hears of it.
    shop.stopped(&app, 1).await?;
    assert_eq!(shop.overview(&app).await["stopped"][0]["kind"], "mysql");
    app::notifications::escalate_outages().await?;
    assert_eq!(
        shop.events().await?,
        [DatabaseDown, DatabaseUnchecked, EventType::StillDown]
    );
    for _ in 0..3 {
        shop.minute(&app, answer(true, HOUR, false), &FakeHealthChecker::always(200))
            .await?;
    }
    let messages = shop.sent().await?;
    let back = messages.iter().find(|sent| sent.event == DatabaseRecovered).unwrap();
    assert!(
        back.message.text.contains("or more, with a period without checks"),
        "{}",
        back.message.text
    );
    Ok(())
}

#[laravel::test]
async fn only_ten_good_minutes_rearm_a_warning(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.22.0").await?;
    shop.missed(&app, 11).await?;
    shop.minute(&app, answer(false, HOUR, false), &FakeHealthChecker::always(200))
        .await?;
    shop.missed(&app, 12).await?;
    assert_eq!(shop.events().await?, [DatabaseUnchecked]);
    for good in [1, 9, 10] {
        for _ in 0..good {
            shop.minute(&app, answer(true, HOUR, false), &FakeHealthChecker::always(200))
                .await?;
        }
        assert_eq!(shop.overview(&app).await["unchecked_databases"], json!([]));
        shop.missed(&app, 10).await?;
        // The page starts a new count after each good answer.
        assert_eq!(shop.overview(&app).await["unchecked_databases"], json!([]));
        shop.missed(&app, 1).await?;
        assert_eq!(shop.overview(&app).await["unchecked_databases"][0]["kind"], "mysql");
        assert_eq!(shop.events().await?.len(), if good == 10 { 2 } else { 1 }, "{good}");
    }
    Ok(())
}

/// Silent, busy and failed checks in turn: some message comes within 25 minutes, whatever their order is.
#[laravel::test]
async fn a_warning_from_before_a_long_gap_does_not_hide_a_new_one(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.22.0").await?;
    shop.missed(&app, 11).await?;
    assert_eq!(shop.events().await?, [DatabaseUnchecked]);
    shop.minute(&app, answer(true, HOUR, false), &FakeHealthChecker::always(200))
        .await?;
    app.travel(3.hours());
    shop.missed(&app, 11).await?;
    assert_eq!(shop.events().await?, [DatabaseUnchecked, DatabaseUnchecked]);
    Ok(())
}

#[laravel::test]
async fn the_end_of_an_outage_does_not_bring_the_same_warning_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.22.0").await?;
    shop.stopped(&app, 3).await?;
    shop.missed(&app, 12).await?;
    for _ in 0..3 {
        shop.minute(&app, answer(true, HOUR, false), &FakeHealthChecker::always(200))
            .await?;
    }
    let told = [DatabaseDown, DatabaseUnchecked, DatabaseRecovered];
    assert_eq!(shop.events().await?, told);
    let page = shop.overview(&app).await;
    assert_eq!(
        (&page["stopped"], &page["unchecked_databases"]),
        (&json!([]), &json!([]))
    );
    shop.missed(&app, 12).await?;
    assert_eq!(shop.events().await?, told);
    // A new outage is still a new message, after the usual number of checks.
    shop.stopped(&app, 2).await?;
    assert_eq!(shop.events().await?, told);
    shop.stopped(&app, 1).await?;
    assert_eq!(shop.events().await?.len(), 4);
    Ok(())
}

#[laravel::test]
async fn one_good_answer_keeps_the_warning_and_ends_the_count_of_silent_checks(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.22.0").await?;
    let up = FakeHealthChecker::always(200);
    shop.missed(&app, 11).await?;
    shop.stopped(&app, 2).await?;
    shop.minute(&app, answer(true, HOUR, false), &up).await?;
    shop.stopped(&app, 2).await?;
    assert_eq!(shop.events().await?, [DatabaseUnchecked]);
    shop.stopped(&app, 1).await?;
    let told = [DatabaseUnchecked, DatabaseDown];
    assert_eq!(shop.events().await?, told);
    shop.minute(&app, answer(true, HOUR, false), &up).await?;
    shop.missed(&app, 12).await?;
    assert_eq!(shop.events().await?, told);
    Ok(())
}

#[laravel::test]
async fn an_outage_that_is_seen_now_and_then_needs_no_warning(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.22.0").await?;
    shop.stopped(&app, 3).await?;
    for _ in 0..4 {
        shop.missed(&app, 4).await?;
        shop.stopped(&app, 1).await?;
    }
    assert_eq!(shop.events().await?, [DatabaseDown]);
    Ok(())
}

#[laravel::test]
async fn no_mix_of_silent_busy_and_failed_checks_hides_an_outage(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.22.0").await?;
    let up = FakeHealthChecker::always(200);
    for pattern in [
        "sb", "bs", "bbs", "sbm", "smb", "snb", "nb", "msb", "s", "sn", "bn", "m", "n",
    ] {
        for _ in 0..12 {
            shop.minute(&app, answer(true, HOUR, false), &up).await?;
        }
        let before = shop.events().await?.len();
        let mut first = None;
        for (minute, kind) in pattern.chars().cycle().take(30).enumerate() {
            let reply = match kind {
                's' => answer(false, HOUR, true),
                'b' => answer(false, HOUR, false),
                'n' => unchecked(true, false),
                _ => unchecked(false, false),
            };
            shop.minute(&app, reply, &up).await?;
            if first.is_none() && shop.events().await?.len() > before {
                first = Some(minute);
            }
        }
        assert!(first.is_some_and(|minute| minute <= 25), "{pattern}: {first:?}");
    }
    Ok(())
}

/// The message about the database named its sites. That holds them back only while somebody can tell.
#[laravel::test]
async fn a_site_alerts_again_when_nobody_can_check_its_stopped_database(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.22.0").await?;
    shop.nothing_changed().await?;
    for _ in 0..4 {
        shop.minute(&app, answer(false, HOUR, false), &AllButTheFirst).await?;
    }
    for _ in 0..10 {
        shop.minute(&app, unchecked(false, false), &AllButTheFirst).await?;
    }
    assert_eq!(shop.events().await?, [DatabaseDown]);
    for _ in 0..2 {
        shop.minute(&app, unchecked(false, false), &AllButTheFirst).await?;
    }
    let mut events = shop.events().await?;
    events.sort_by_key(|event| format!("{event:?}"));
    assert_eq!(events, [DatabaseDown, DatabaseUnchecked, SiteDown]);
    Ok(())
}

#[laravel::test]
async fn a_lost_connection_during_start_keeps_its_reason(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(&app, "0.22.0").await?;
    for remote in [
        support::FakeRemote::new(),
        support::FakeRemote::new().refusing("The connection was lost."),
    ] {
        remote
            .install(&app)
            .on_key("database.start", FakeResponse::exit(255).stderr("private details"));
        let reply = app
            .post(format!("/servers/{}/databases/mysql/start", shop.db.public_id))
            .acting_as(&shop.owner)
            .json(json!({}))
            .await;
        reply.assert_status(422);
        let error = reply.json()["errors"]["program"][0].as_str().unwrap().to_owned();
        assert!(error.contains("connection was lost"), "{error}");
        assert!(!error.contains("private") && !error.contains("log"), "{error}");
    }
    Ok(())
}

#[laravel::test]
async fn the_page_and_warning_give_one_step_for_the_failed_check(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = Shop::new(&app, "0.22.0").await?;
    for (reason, advice) in [
        (
            "interrupted",
            "Look in the server journal for the signal that stopped the check.",
        ),
        ("failed", "Check that mysqladmin can run on the server."),
    ] {
        for _ in 0..11 {
            let reply = json!({"uptime": HOUR, "programs":[], "unchecked":[{"kind":"mysql","reason":reason}]});
            shop.minute(
                &app,
                FakeResponse::ok().stdout(reply.to_string()),
                &FakeHealthChecker::always(200),
            )
            .await?;
        }
        assert_eq!(shop.overview(&app).await["unchecked_databases"][0]["advice"], advice);
        let messages = shop.sent().await?;
        let text = &messages.last().unwrap().message.text;
        assert!(text.contains(advice) && !text.contains("Repair"), "{text}");
        for _ in 0..10 {
            shop.minute(&app, answer(true, HOUR, false), &FakeHealthChecker::always(200))
                .await?;
        }
    }
    Ok(())
}
