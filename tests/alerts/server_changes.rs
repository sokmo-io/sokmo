//! Sites that stop answering next to an update or a restart of their server share one message, and no
//! alert gets lost on the way.

use crate::support;

use app::actions::{health, server_changes};
use app::jobs::{AskDatabases, CollectServerMetrics};
use app::models::{ActorType, AuditLog, HealthCheck, Server, ServerChange, Site, Team};
use app::notifications::{Channel, ChannelKind, ChannelSecrets, Delivery, EventType, SiteMonitor};
use laravel::db;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::{Dates, Timestamp};
use serde_json::{Value, json};
use sokmo_engine::updates::UpdatesStatus;
use sokmo_engine::{FakeHealthChecker, FakeResponse, HealthChecker, HealthError, HealthResponse};

use EventType::{DatabaseDown, ServiceStopped, SiteDown, SiteRecovered};

/// Its clock is an hour behind, which must not matter.
const BEHIND: i64 = 3600;

struct Fleet {
    team: Team,
    server: Server,
    sites: Vec<Site>,
    pager: Channel,
    /// What the agent answers. `None`: it does not finish.
    answer: Option<Value>,
}

fn answer(checking: bool, records: Value) -> Option<Value> {
    Some(json!({
        "now": laravel::now().timestamp().as_second() - BEHIND,
        "sources": [], "waiting": [], "old_files": [],
        "changes": {"checking": checking, "records": records},
    }))
}

fn nginx() -> Value {
    json!([{"source": "nginx", "from": "1.30.1-1~noble", "to": "1.30.2-1~noble", "packages": 2}])
}

/// A record of the agent, `ago` seconds old.
fn record(id: u64, ago: i64, more: Value) -> Value {
    let at = laravel::now().timestamp().as_second() - BEHIND - ago;
    let mut record = json!({"id": id, "at": at, "checked_at": at + 30, "automatic": true, "sites": 3});
    for (key, value) in more.as_object().unwrap() {
        record[key] = value.clone();
    }
    record
}

/// Every other site answers with an error.
struct OnlyShop2;

#[async_trait::async_trait]
impl HealthChecker for OnlyShop2 {
    async fn check(&self, url: &str) -> Result<HealthResponse, HealthError> {
        Ok(HealthResponse {
            status: if url.contains("shop-2") { 200 } else { 502 },
            elapsed: std::time::Duration::from_millis(20),
        })
    }
}

impl Fleet {
    async fn new(app: &Application, sites: usize, agent: &str) -> laravel::Result<Self> {
        let (_, team) = support::owner().await?;
        let mut server = Server::factory().recycle(&team).create().await?;
        update!(server {
            name: "web-1",
            ssh_user: "sokmo",
            agent_private_key: "fake key",
            agent_version: Some(agent.to_owned()),
        })
        .await?;
        let mut list = Vec::new();
        for number in 0..sites {
            let (mut site, _) = support::site_with_releases(&team, 1).await?;
            update!(site {
                server_id: server.id,
                name: format!("shop-{number}"),
                domain: format!("shop-{number}.example.com"),
            })
            .await?;
            list.push(site);
        }
        let secrets = ChannelSecrets::Slack {
            url: "https://hooks.slack.com/services/T0/B0/pager".into(),
        };
        let pager = create!(Channel {
            team_id: team.id,
            kind: ChannelKind::Slack,
            name: "pager",
            target: "hooks.slack.com/…",
            secrets,
            events: EventType::SUBSCRIBABLE.to_vec(),
        })
        .await?;
        app.travel_to("2026-12-22T06:00:30Z".parse::<Timestamp>()?);
        let fleet = Self {
            team,
            server,
            sites: list,
            pager,
            answer: answer(false, json!([])),
        };
        fleet.minute(app, 200).await?;
        Ok(fleet)
    }

    /// The panel's work of one minute: the site checks, then the poll of the server when it is due.
    async fn minute(&self, app: &Application, status: u16) -> laravel::Result<()> {
        self.minute_with(app, &FakeHealthChecker::always(status)).await
    }

    async fn minute_with(&self, app: &Application, health: &dyn HealthChecker) -> laravel::Result<()> {
        health::check_all(health).await?;
        let runner = support::FakeRemote::new().install(app);
        for key in ["health.disk", "health.memory", "health.reboot"] {
            runner.on_key(key, FakeResponse::exit(1));
        }
        runner.on_key(
            "updates.status",
            match &self.answer {
                Some(answer) => FakeResponse::ok().stdout(answer.to_string()),
                None => FakeResponse::exit(1),
            },
        );
        app.job(CollectServerMetrics {
            server: self.server.clone(),
        })
        .await
        .assert_succeeded();
        app.travel(1.minute());
        Ok(())
    }

    async fn sent(&self) -> laravel::Result<Vec<Delivery>> {
        Delivery::query()
            .filter(Delivery::channel_id.eq(self.pager.id))
            .order_by(Delivery::id)
            .get()
            .await
    }

    async fn events(&self) -> laravel::Result<Vec<EventType>> {
        Ok(self
            .sent()
            .await?
            .into_iter()
            .map(|sent| sent.event.known().unwrap())
            .collect())
    }

    async fn changes(&self) -> laravel::Result<Vec<ServerChange>> {
        server_changes::newest(self.server.id, 50).await
    }

    async fn diary(&self) -> laravel::Result<Vec<AuditLog>> {
        AuditLog::query()
            .filter(AuditLog::team_id.eq(self.team.id))
            .filter(AuditLog::action.is_in(["server.packages", "server.restarted"]))
            .order_by(AuditLog::id)
            .get()
            .await
    }
}

#[laravel::test]
async fn sites_that_stop_after_an_update_share_one_message(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut fleet = Fleet::new(&app, 3, "0.15.0").await?;
    // 06:01:30. The agent asks the sites behind Nginx, so it says that all of them answer.
    fleet.answer = answer(false, json!([record(7, 20, json!({"programs": nginx()}))]));
    for _ in 0..5 {
        fleet.minute(&app, 502).await?;
    }

    let sent = fleet.sent().await?;
    assert_eq!(fleet.events().await?, [SiteDown]);
    let message = &sent[0].message;
    assert_eq!(message.title, "3 sites on web-1 are down");
    assert_eq!(
        message.text,
        "3 sites stopped answering at 06:01 UTC, right after Nginx was updated from 1.30.1 to 1.30.2. \
         Sokmo checks every minute and tells you when each site is back."
    );
    let facts: Vec<_> = message
        .facts
        .iter()
        .map(|fact| (fact.label.as_str(), fact.value.as_str()))
        .collect();
    assert_eq!(
        facts,
        [
            ("Server", "web-1"),
            ("Sites", "shop-0.example.com, shop-1.example.com, shop-2.example.com"),
            ("Updated", "Nginx 1.30.1 → 1.30.2"),
        ]
    );
    let change = &fleet.changes().await?[0];
    assert!(change.told_at.is_some());
    assert_eq!(change.said_sites().as_deref(), Some("All 3 sites stopped answering"));

    // Each one is down by itself from here on.
    for _ in 0..3 {
        fleet.minute(&app, 200).await?;
    }
    assert_eq!(
        fleet.events().await?,
        [SiteDown, SiteRecovered, SiteRecovered, SiteRecovered]
    );
    Ok(())
}

#[laravel::test]
async fn an_update_that_harms_nothing_is_one_quiet_line(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut fleet = Fleet::new(&app, 1, "0.15.0").await?;
    // One failed check at the wrong moment is what asks the server.
    let first = record(7, 20, json!({"programs": nginx()}));
    fleet.answer = answer(false, json!([first]));
    fleet.minute(&app, 502).await?;
    fleet.minute(&app, 200).await?;
    assert!(fleet.diary().await?.is_empty());

    // More packages of the same run join it: it stays one row.
    let mut grown = first;
    grown["checked_at"] = json!(grown["checked_at"].as_i64().unwrap() + 60);
    grown["programs"] = json!([
        {"source": "bash", "from": "5.2", "to": "5.3", "packages": 1},
        nginx()[0],
    ]);
    let keep = async |records: Value| {
        let status = UpdatesStatus::parse(&answer(false, records).unwrap().to_string());
        server_changes::keep(&fleet.server, &status.unwrap()).await
    };
    keep(json!([grown])).await?;
    assert!(fleet.diary().await?.is_empty());
    app.travel(15.minutes());
    for _ in 0..2 {
        keep(json!([grown])).await?;
        server_changes::tell().await?;
    }

    let changes = fleet.changes().await?;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].happened_at.to_string(), "2026-12-22T06:01:10Z");
    let diary = fleet.diary().await?;
    assert_eq!(diary.len(), 1);
    assert_eq!(
        (diary[0].actor_type, diary[0].action.as_str(), diary[0].target.as_str()),
        (ActorType::Sokmo, "server.packages", "web-1")
    );
    assert_eq!(diary[0].created_at, changes[0].happened_at);
    assert_eq!(
        diary[0].meta,
        Some(json!({
            "server_id": fleet.server.id,
            "installed": "Nginx was updated from 1.30.1 to 1.30.2, with one other program",
            "answered": "All 3 sites answered",
        }))
    );
    assert!(fleet.sent().await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn an_alert_waits_for_the_server_and_never_gets_lost(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    // The agent is still at work, then says what it was.
    let mut fleet = Fleet::new(&app, 2, "0.15.0").await?;
    fleet.answer = answer(true, json!([]));
    for _ in 0..4 {
        fleet.minute(&app, 502).await?;
        assert!(fleet.sent().await?.is_empty());
    }
    fleet.answer = answer(false, json!([record(1, 200, json!({"programs": nginx()}))]));
    fleet.minute(&app, 502).await?;
    fleet.minute(&app, 502).await?;
    assert_eq!(fleet.events().await?, [SiteDown]);

    // It never says it: the ordinary alerts go out, each site once.
    for silence in [None, answer(true, json!([]))] {
        let mut fleet = Fleet::new(&app, 2, "0.15.0").await?;
        fleet.answer = silence;
        for _ in 0..4 {
            fleet.minute(&app, 502).await?;
        }
        assert!(fleet.sent().await?.is_empty());
        for _ in 0..3 {
            fleet.minute(&app, 502).await?;
        }
        assert_eq!(fleet.events().await?, [SiteDown, SiteDown]);
    }

    // Nothing changed, or the agent is too old to say: no wait at all.
    for agent in ["0.15.0", "0.14.0"] {
        let fleet = Fleet::new(&app, 2, agent).await?;
        for _ in 0..3 {
            fleet.minute(&app, 502).await?;
        }
        let sent = fleet.sent().await?;
        assert_eq!(fleet.events().await?, [SiteDown, SiteDown], "{agent}");
        assert!(!sent[0].message.text.contains("right after"));
    }
    Ok(())
}

#[laravel::test]
async fn a_failure_just_before_a_restart_is_not_said_to_come_after_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut fleet = Fleet::new(&app, 1, "0.15.0").await?;
    // The agent is still looking, so the panel asks again after a minute.
    fleet.answer = answer(true, json!([]));
    fleet.minute(&app, 502).await?;
    fleet.answer = answer(false, json!([record(7, 10, json!({"restarted": true}))]));
    for _ in 0..5 {
        fleet.minute(&app, 502).await?;
    }
    let sent = fleet.sent().await?;
    assert_eq!(fleet.events().await?, [SiteDown]);
    assert!(
        sent[0]
            .message
            .text
            .starts_with("shop-0 stopped answering at 06:01 UTC, and web-1 restarted at 06:02 UTC."),
        "{}",
        sent[0].message.text
    );
    Ok(())
}

#[laravel::test]
async fn only_sites_that_began_to_fail_then_are_in_the_message(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut fleet = Fleet::new(&app, 3, "0.15.0").await?;
    // shop-0 fails for another reason, long before.
    let mut before = SiteMonitor::first_where(SiteMonitor::site_id.eq(fleet.sites[0].id))
        .await?
        .unwrap();
    let hours_ago = laravel::now().minus(3.hours()).timestamp();
    update!(before {
        consecutive_failures: 9,
        failing_since: hours_ago,
        down_since: hours_ago,
    })
    .await?;
    let record = record(7, 20, json!({"programs": nginx()}));
    fleet.answer = answer(false, json!([record]));
    for _ in 0..4 {
        fleet.minute_with(&app, &OnlyShop2).await?;
    }
    let sent = fleet.sent().await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].message.title, "shop-1 is down");
    assert!(
        sent[0]
            .message
            .text
            .starts_with("shop-1 stopped answering at 06:01 UTC, right after Nginx")
    );

    // The last one stops a little later, and gets a message of its own.
    for _ in 0..4 {
        fleet.minute(&app, 502).await?;
    }
    let sent = fleet.sent().await?;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].message.title, "shop-2 is down");
    assert_eq!(fleet.changes().await?[0].stopped_sites(), 2);
    Ok(())
}

#[laravel::test]
async fn a_panel_that_was_off_finds_out_from_the_agent(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut fleet = Fleet::new(&app, 2, "0.15.0").await?;
    HealthCheck::query().delete().await?;
    app.travel(1.hour());
    let ids: Vec<u64> = fleet.sites.iter().map(|site| site.id).collect();
    fleet.answer = answer(
        false,
        json!([record(
            7,
            50 * 60,
            json!({"programs": nginx(), "sites": 2, "stopped": ids})
        )]),
    );
    for _ in 0..4 {
        fleet.minute(&app, 502).await?;
    }
    let sent = fleet.sent().await?;
    assert_eq!(fleet.events().await?, [SiteDown]);
    assert!(
        sent[0]
            .message
            .text
            .starts_with("2 sites stopped answering at 06:11 UTC, right after")
    );
    Ok(())
}

#[laravel::test]
async fn a_site_in_an_unknown_language_counts_as_stopped(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let fleet = Fleet::new(&app, 2, "0.15.0").await?;
    let id = fleet.sites[0].id;
    let row = id.cast_signed();
    laravel::db::query!("UPDATE sites SET runtime = 'future' WHERE id = {row}")
        .update()
        .await?;
    let change = record(7, 50 * 60, json!({"programs": nginx(), "sites": 2, "stopped": [id]}));
    let status: UpdatesStatus = serde_json::from_value(answer(false, json!([change])).unwrap())?;
    server_changes::keep(&fleet.server, &status).await?;
    assert_eq!(
        fleet.changes().await?[0].said_sites().as_deref(),
        Some("1 of 2 sites stopped answering")
    );
    Ok(())
}

#[laravel::test]
async fn a_service_that_does_not_come_back_is_named_once(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut fleet = Fleet::new(&app, 1, "0.15.0").await?;
    let services = json!([
        {"unit": "redis-server.service", "site": null},
        {"unit": "app-1-worker@1.service", "site": fleet.sites[0].id},
        // Not a site of this server.
        {"unit": "app-9-worker@1.service", "site": 987_654},
    ]);
    fleet.answer = answer(
        false,
        json!([record(
            7,
            90,
            json!({"restarted": true, "automatic": false, "services": services})
        )]),
    );
    fleet.minute(&app, 502).await?;
    // The site is on its way back, and its own alert would name the services too.
    server_changes::tell().await?;
    assert!(fleet.sent().await?.is_empty());
    fleet.minute(&app, 200).await?;
    app.travel(3.minutes());
    for _ in 0..2 {
        server_changes::tell().await?;
    }
    let sent = fleet.sent().await?;
    assert_eq!(fleet.events().await?, [ServiceStopped]);
    assert_eq!(sent[0].message.title, "3 services did not start again on web-1");
    assert_eq!(
        sent[0].message.text,
        "3 services did not start again after web-1 restarted at 06:00 UTC."
    );
    let named = &sent[0].message.facts.last().unwrap().value;
    assert_eq!(named, "Redis, the queue worker of shop-0, app-9-worker@1");
    Ok(())
}

/// The server says that these services did not come back, `later` seconds after the first step of record 7.
async fn lost(fleet: &Fleet, later: i64, units: &[&str]) -> laravel::Result<()> {
    let services: Vec<Value> = units.iter().map(|unit| json!({"unit": unit, "site": null})).collect();
    let first: Timestamp = "2026-12-22T06:01:00Z".parse().unwrap();
    let ago = laravel::now().timestamp().as_second() - first.as_second();
    let mut record = record(7, ago, json!({"programs": nginx(), "services": services}));
    record["checked_at"] = json!(record["checked_at"].as_i64().unwrap() + later);
    let status = UpdatesStatus::parse(&answer(false, json!([record])).unwrap().to_string());
    server_changes::keep(&fleet.server, &status.unwrap()).await
}

#[laravel::test]
async fn a_database_that_stops_after_another_service_is_told_too(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let fleet = Fleet::new(&app, 2, "0.15.0").await?;
    for mut site in fleet.sites.clone() {
        update!(site {
            database: "local",
            database_kind: "postgresql"
        })
        .await?;
    }
    app.travel(1.minute());
    lost(&fleet, 0, &["redis-server.service"]).await?;
    for _ in 0..5 {
        fleet.minute(&app, 200).await?;
        server_changes::tell().await?;
    }
    assert_eq!(fleet.events().await?, [ServiceStopped]);
    assert_eq!(
        fleet.sent().await?[0].message.title,
        "Redis did not start again on web-1"
    );

    // The next step of the same run.
    lost(&fleet, 300, &["postgresql@18-main.service", "redis-server.service"]).await?;
    for _ in 0..6 {
        fleet.minute(&app, 200).await?;
        support::FakeRemote::new().install(&app).on_key(
            "database.answers",
            FakeResponse::ok().stdout(
                json!({
                    "uptime": 3600, "busy": false,
                    "programs": [{"kind": "postgresql", "answers": false, "state": "failed"}],
                })
                .to_string(),
            ),
        );
        app.job(AskDatabases).await.assert_succeeded();
        server_changes::tell().await?;
    }
    assert_eq!(fleet.events().await?, [ServiceStopped, DatabaseDown]);
    let message = &fleet.sent().await?[1].message;
    assert_eq!(message.title, "PostgreSQL is not running on web-1");
    assert!(
        message
            .facts
            .iter()
            .any(|fact| fact.label == "Sites that use it" && fact.value == "shop-0.example.com, shop-1.example.com")
    );
    Ok(())
}

#[laravel::test]
async fn a_service_that_stops_after_the_message_gets_one_of_its_own(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    // Whether the first message was about a service or about a site.
    for (status, first) in [(200, ServiceStopped), (502, SiteDown)] {
        let fleet = Fleet::new(&app, 1, "0.15.0").await?;
        app.travel(1.minute());
        lost(&fleet, 0, &["redis-server.service"]).await?;
        for _ in 0..5 {
            fleet.minute(&app, status).await?;
            server_changes::tell().await?;
        }
        assert_eq!(fleet.events().await?, [first]);

        lost(&fleet, 300, &["redis-server.service", "supervisor.service"]).await?;
        for _ in 0..8 {
            fleet.minute(&app, status).await?;
            server_changes::tell().await?;
        }
        assert_eq!(fleet.events().await?, [first, ServiceStopped]);
        assert_eq!(
            fleet.sent().await?[1].message.title,
            "Supervisor did not start again on web-1"
        );
    }
    Ok(())
}

/// While the panel is updated, a worker of the version before sends the message. It only knows `told_at`.
#[laravel::test]
async fn what_an_older_worker_told_is_not_told_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let fleet = Fleet::new(&app, 1, "0.15.0").await?;
    app.travel(1.minute());
    // The newer worker saved the record, and looked at it once more.
    lost(&fleet, 0, &["redis-server.service"]).await?;
    lost(&fleet, 60, &["redis-server.service"]).await?;
    db::query!("UPDATE server_changes SET told_at = now()")
        .statement()
        .await?;
    for _ in 0..5 {
        fleet.minute(&app, 200).await?;
        server_changes::tell().await?;
    }
    assert!(fleet.events().await?.is_empty());

    // What joins the record after that is new.
    lost(&fleet, 300, &["redis-server.service", "supervisor.service"]).await?;
    for _ in 0..5 {
        fleet.minute(&app, 200).await?;
        server_changes::tell().await?;
    }
    assert_eq!(fleet.events().await?, [ServiceStopped]);
    let title = &fleet.sent().await?[0].message.title;
    assert_eq!(title, "Supervisor did not start again on web-1");
    Ok(())
}

#[laravel::test]
async fn a_message_about_a_site_shows_the_database_first(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let fleet = Fleet::new(&app, 1, "0.15.0").await?;
    app.travel(1.minute());
    // It counts as told, and a message shows five.
    let workers: Vec<String> = (1..=6).map(|id| format!("app-{id}-worker@1.service")).collect();
    let mut units: Vec<&str> = workers.iter().map(String::as_str).collect();
    units.push("postgresql@18-main.service");
    lost(&fleet, 0, &units).await?;
    for _ in 0..5 {
        fleet.minute(&app, 502).await?;
        server_changes::tell().await?;
    }
    assert_eq!(fleet.events().await?, [SiteDown]);
    let sent = fleet.sent().await?;
    let named = &sent[0].message.facts.last().unwrap().value;
    assert!(
        named.starts_with("PostgreSQL 18, ") && named.ends_with(" and 2 more"),
        "{named}"
    );
    Ok(())
}

#[laravel::test]
async fn nothing_old_wakes_anybody(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let fleet = Fleet::new(&app, 1, "0.15.0").await?;
    let services = json!([{"unit": "redis-server.service", "site": null}]);
    let old = record(7, 3 * 3600, json!({"programs": nginx(), "services": services}));
    let ancient = record(1, 400 * 24 * 3600, json!({"programs": nginx()}));
    let text = answer(false, json!([ancient, old])).unwrap().to_string();
    let status = UpdatesStatus::parse(&text).unwrap();
    server_changes::keep(&fleet.server, &status).await?;
    server_changes::tell().await?;
    assert!(fleet.sent().await?.is_empty());
    assert_eq!(fleet.changes().await?.len(), 1);
    assert_eq!(fleet.diary().await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn a_site_the_agent_missed_can_be_in_the_same_alert(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut fleet = Fleet::new(&app, 3, "0.22.0").await?;
    let mut change = record(
        7,
        20,
        json!({
            "programs": nginx(), "sites": 2, "unchecked": 1,
            "stopped": [fleet.sites[0].id, fleet.sites[1].id],
        }),
    );
    fleet.answer = answer(false, json!([change]));
    for _ in 0..5 {
        fleet.minute(&app, 502).await?;
    }
    let page = server_changes::ServerInstalls::for_server(&fleet.server).await?;
    assert_eq!(json!(page)["list"][0]["unchecked"], 1);
    assert_eq!(page.list[0].stopped.len(), 3);
    assert_eq!(fleet.events().await?, [SiteDown]);
    let sent = fleet.sent().await?;
    assert_eq!(sent[0].message.title, "3 sites on web-1 are down");
    assert!(!sent[0].message.text.contains("missed"));
    assert_eq!(
        fleet.changes().await?[0].said_sites().as_deref(),
        Some("3 sites stopped answering. The check right after it missed 1 site")
    );

    app.travel(11.minutes());
    let status: UpdatesStatus = serde_json::from_value(answer(false, json!([change])).unwrap())?;
    server_changes::keep(&fleet.server, &status).await?;
    assert!(fleet.diary().await?.is_empty());

    // The next look finishes the same check without moving the time of the restart or update.
    change["sites"] = json!(3);
    change["stopped"] = json!(fleet.sites.iter().map(|site| site.id).collect::<Vec<_>>());
    change.as_object_mut().unwrap().remove("unchecked");
    let status: UpdatesStatus = serde_json::from_value(answer(false, json!([change])).unwrap())?;
    server_changes::keep(&fleet.server, &status).await?;
    let page = server_changes::ServerInstalls::for_server(&fleet.server).await?;
    assert!(json!(page)["list"][0].get("unchecked").is_none());
    server_changes::keep(&fleet.server, &status).await?;
    let diary = fleet.diary().await?;
    assert_eq!(diary.len(), 1);
    assert_eq!(
        diary[0].meta.as_ref().unwrap()["answered"],
        "All 3 sites stopped answering"
    );
    assert_eq!(fleet.events().await?, [SiteDown]);
    Ok(())
}

/// Agent 0.21.0 lets a step join within ten minutes of the last check, however long the run takes.
#[laravel::test]
async fn the_diary_waits_for_the_last_step_of_a_long_run(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let fleet = Fleet::new(&app, 3, "0.21.0").await?;
    let now = laravel::now().timestamp().as_second() - BEHIND;
    let mut change = record(7, 65 * 60, json!({"programs": nginx(), "checked_at": now - 60}));
    let keep = async |change: &serde_json::Value| {
        let status: UpdatesStatus = serde_json::from_value(answer(false, json!([change])).unwrap())?;
        server_changes::keep(&fleet.server, &status).await
    };
    keep(&change).await?;
    assert!(fleet.diary().await?.is_empty());

    app.travel(5.minutes());
    change["checked_at"] = json!(now + 240);
    change["stopped"] = json!([fleet.sites[0].id]);
    keep(&change).await?;
    app.travel(11.minutes());
    keep(&change).await?;
    let diary = fleet.diary().await?;
    assert_eq!(diary.len(), 1);
    assert_eq!(
        diary[0].meta.as_ref().unwrap()["answered"],
        "1 of 3 sites stopped answering"
    );
    Ok(())
}

#[laravel::test]
async fn the_diary_records_what_is_known_an_hour_after_the_change(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let fleet = Fleet::new(&app, 1, "0.22.0").await?;
    let change = record(7, 3599, json!({"restarted": true, "sites": 0, "unchecked": 1}));
    let keep = async || {
        let status: UpdatesStatus = serde_json::from_value(answer(false, json!([change])).unwrap())?;
        server_changes::keep(&fleet.server, &status).await
    };
    keep().await?;
    assert!(fleet.diary().await?.is_empty());
    app.travel(1.second());
    keep().await?;
    keep().await?;
    let diary = fleet.diary().await?;
    assert_eq!(diary.len(), 1);
    assert_eq!(
        diary[0].meta.as_ref().unwrap()["answered"],
        "The check right after it missed 1 site"
    );
    assert!(fleet.sent().await?.is_empty());
    Ok(())
}
