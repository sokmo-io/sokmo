use crate::support;
use crate::support::lost_answers::{app_that_loses_answers, ready};

use std::sync::{Arc, Mutex};
use std::time::Duration;

use app::actions::status_report::{self, State};
use app::actions::{health, incidents};
use app::models::{
    DeploymentStatus, DomainChangeState, HealthCheck, Server, Site, SiteDomainChange, SiteIncident, SiteStatus, User,
};
use app::services::remote::{Connection, Remote};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::{Dates, ToSpan};
use laravel::{db, queue};
use serde_json::{Value, json};
use sokmo_engine::error::HealthError;
use sokmo_engine::{FakeHealth, FakeHealthChecker, HealthChecker, HealthResponse};

#[laravel::test]
async fn a_failing_site_is_marked_down_and_recovers(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let checker = FakeHealthChecker::new([
        FakeHealth::Status(503),
        FakeHealth::Error("connection refused".into()),
        FakeHealth::Status(200),
    ]);

    support::FakeRemote::new().with_health(checker.clone()).install(&app);
    Box::pin(app.job(app::jobs::CheckSites).into_future())
        .await
        .assert_succeeded();
    assert_eq!(Site::find_or_fail(site.id).await?.status, SiteStatus::Down);
    health::check_all(&checker).await?;
    health::check_all(&checker).await?;
    assert_eq!(Site::find_or_fail(site.id).await?.status, SiteStatus::Up);

    assert_eq!(checker.requests()[0], format!("https://{}/up", site.domain));
    let codes = HealthCheck::query()
        .filter(HealthCheck::site_id.eq(site.id))
        .order_by(HealthCheck::id)
        .pluck(HealthCheck::status_code)
        .await?;
    assert_eq!(codes, [503, 0, 200]);
    app.assert_database_count("health_checks", 3).await;

    Ok(())
}

/// While this answer is on its way another check can finish first.
struct SlowAnswer<'a> {
    app: &'a Application,
    status: u16,
    newer: Option<u16>,
}

#[async_trait::async_trait]
impl HealthChecker for SlowAnswer<'_> {
    async fn check(&self, _: &str) -> Result<HealthResponse, HealthError> {
        self.app.travel(1.millisecond());
        if let Some(status) = self.newer {
            Box::pin(health::check_all(&FakeHealthChecker::always(status)))
                .await
                .unwrap();
        }
        self.app.travel(1.second());
        Ok(HealthResponse {
            status: self.status,
            elapsed: Duration::from_millis(1001),
        })
    }
}

#[laravel::test]
async fn a_late_good_answer_leaves_the_site_down_and_the_incident_open(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    app.freeze_second();
    let down = FakeHealthChecker::always(500);
    health::check_all(&down).await?;
    health::check_all(&down).await?;
    health::check_all(&SlowAnswer {
        app: &app,
        status: 200,
        newer: Some(500),
    })
    .await?;

    assert_eq!(Site::find_or_fail(site.id).await?.status, SiteStatus::Down);
    let incident = SiteIncident::query().first_or_fail().await?;
    assert_eq!(incident.ended_at, None);
    app.assert_database_count("health_checks", 4).await;
    app.assert_database_has("site_uptime_days", json!({"checks": 4, "passed": 1}))
        .await;
    app.assert_database_has("site_answer_hours", json!({"checks": 4})).await;
    health::check_all(&down).await?;
    app.assert_database_count("site_incidents", 1).await;
    Ok(())
}

#[laravel::test]
async fn a_late_failure_neither_marks_a_site_down_nor_starts_a_run(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    app.freeze_second();
    health::check_all(&FakeHealthChecker::always(200)).await?;
    health::check_all(&SlowAnswer {
        app: &app,
        status: 500,
        newer: Some(200),
    })
    .await?;
    assert_eq!(Site::find_or_fail(site.id).await?.status, SiteStatus::Up);
    assert_eq!(status_report::states(&[site.id]).await?[&site.id], State::Operational);

    let down = FakeHealthChecker::always(500);
    health::check_all(&down).await?;
    health::check_all(&down).await?;
    app.assert_database_count("site_incidents", 0).await;
    Ok(())
}

/// The later check is saved right after the older one looked for it.
#[laravel::test]
async fn an_older_answer_neither_ends_an_incident_nor_opens_it_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    app.freeze_second();
    for _ in 0..3 {
        app.travel(1.minute());
        health::check_all(&FakeHealthChecker::always(500)).await?;
    }
    let failed = laravel::now();
    app.travel(1.second());
    incidents::observe(site.id, 200, failed.minus(1.millisecond()).timestamp()).await;
    assert_eq!(SiteIncident::query().first_or_fail().await?.ended_at, None);

    app.travel(1.minute());
    health::check_all(&FakeHealthChecker::always(200)).await?;
    assert!(SiteIncident::query().first_or_fail().await?.ended_at.is_some());
    incidents::observe(site.id, 500, failed.plus(1.second()).timestamp()).await;
    app.assert_database_count("site_incidents", 1).await;
    Ok(())
}

#[laravel::test]
async fn a_good_answer_ends_an_incident_from_before_the_clock_was_set_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let first = laravel::now().timestamp();
    app.travel(1.hour());
    for _ in 0..3 {
        health::check_all(&FakeHealthChecker::always(500)).await?;
    }
    app.travel_to(first);
    health::check_all(&FakeHealthChecker::always(200)).await?;
    assert!(SiteIncident::query().first_or_fail().await?.ended_at.is_some());
    assert_eq!(Site::find_or_fail(site.id).await?.status, SiteStatus::Up);
    assert_eq!(status_report::states(&[site.id]).await?[&site.id], State::Operational);
    Ok(())
}

/// With real transactions: the check waits for the site while the deploy takes it.
#[laravel::test(app = app_that_loses_answers)]
async fn a_deploy_that_begins_while_a_check_is_saved_wins(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let taken = tokio::sync::Notify::new();
    let deploy = db::transaction(async |_| {
        update!(Site::query().filter(Site::id.eq(site.id)) { status: SiteStatus::Deploying }).await?;
        taken.notify_one();
        let waiting = async || {
            db::query!(
                "SELECT count(*) FROM pg_locks WHERE NOT granted AND pg_backend_pid() = ANY(pg_blocking_pids(pid))"
            )
            .select_as::<(i64,)>()
            .await
        };
        while waiting().await?[0].0 == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Ok(())
    });
    let down = FakeHealthChecker::always(500);
    let check = async {
        taken.notified().await;
        health::check_all(&down).await
    };
    let both = async { tokio::join!(deploy, check) };
    let (deployed, checked) = tokio::time::timeout(Duration::from_secs(20), both)
        .await
        .expect("both end");
    deployed?;
    checked?;
    assert_eq!(Site::find_or_fail(site.id).await?.status, SiteStatus::Deploying);
    app.assert_database_missing("site_monitors", json!({"site_id": site.id}))
        .await;
    Ok(())
}

#[laravel::test]
async fn after_the_clock_goes_back_incidents_use_the_times_of_the_questions(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    app.freeze_second();
    let first = laravel::now().timestamp();
    let down = FakeHealthChecker::always(500);
    app.travel(1.hour());
    health::check_all(&down).await?;
    app.travel_to(first);
    health::check_all(&down).await?;
    health::check_all(&down).await?;
    app.assert_database_count("site_incidents", 0).await;

    app.travel(1.minute());
    let third = laravel::now().timestamp();
    health::check_all(&SlowAnswer {
        app: &app,
        status: 500,
        newer: None,
    })
    .await?;
    let incident = SiteIncident::query().first_or_fail().await?;
    assert_eq!(incident.started_at, first);
    assert_eq!(incident.last_failed_at, Some(third));

    let last = laravel::now().plus(1.millisecond()).timestamp();
    health::check_all(&SlowAnswer {
        app: &app,
        status: 500,
        newer: Some(500),
    })
    .await?;
    let recovered = laravel::now().timestamp();
    health::check_all(&SlowAnswer {
        app: &app,
        status: 200,
        newer: None,
    })
    .await?;
    assert_eq!(Site::find_or_fail(site.id).await?.status, SiteStatus::Up);
    let ended = SiteIncident::find_or_fail(incident.id).await?;
    assert_eq!(ended.last_failed_at, Some(last));
    assert_eq!(ended.ended_at, Some(recovered));
    Ok(())
}

#[laravel::test]
async fn a_good_check_of_a_well_site_costs_seven_questions_and_no_lock(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    support::site_with_releases(&team, 1).await?;
    let up = FakeHealthChecker::always(200);
    health::check_all(&up).await?;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let noted = Arc::clone(&seen);
    db::listen(move |query| noted.lock().unwrap().push(query.sql.to_lowercase()));
    health::check_all(&up).await?;
    let mut asked = seen.lock().unwrap().clone();
    // The test is in a transaction, so that of the check is a savepoint.
    asked.retain(|sql| !sql.contains("savepoint"));
    assert_eq!(asked.len(), 7, "{asked:#?}");
    for lock in ["for update", "for no key update", "for share", "for key share"] {
        assert!(!asked.iter().any(|sql| sql.contains(lock)), "{asked:#?}");
    }
    Ok(())
}

#[laravel::test]
async fn deploying_and_undeployed_sites_are_left_alone(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (mut deploying, _) = support::site_with_releases(&team, 1).await?;
    update!(deploying {
        status: SiteStatus::Deploying
    })
    .await?;
    support::site_with_releases(&team, 0).await?;
    let checker = FakeHealthChecker::always(500);

    health::check_all(&checker).await?;

    assert!(checker.requests().is_empty());
    assert_eq!(Site::find_or_fail(deploying.id).await?.status, SiteStatus::Deploying);
    app.assert_database_count("health_checks", 0).await;

    Ok(())
}

#[laravel::test]
async fn the_calendar_keeps_both_days_when_the_pulse_prunes_yesterday(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let checker = FakeHealthChecker::always(200);

    health::check_all(&checker).await?;
    health::check_all(&FakeHealthChecker::always(503)).await?;
    app.travel(1.days());
    for _ in 0..60 {
        health::check_all(&checker).await?;
    }

    let ids = HealthCheck::query()
        .filter(HealthCheck::site_id.eq(site.id))
        .order_by(HealthCheck::id)
        .pluck(HealthCheck::id)
        .await?;
    assert_eq!(ids.len(), 60);
    assert_eq!(ids[59] - ids[0], 59);
    assert!(
        !site
            .health_checks()
            .filter(HealthCheck::status_code.eq(503))
            .exists()
            .await?
    );

    app.assert_database_count("site_uptime_days", 2).await;
    for (checks, passed) in [(2, 1), (60, 60)] {
        app.assert_database_has(
            "site_uptime_days",
            json!({"site_id":site.id, "checks":checks, "passed":passed}),
        )
        .await;
    }
    let days = app::http::daily::uptime_days(site.id).await?;
    assert_eq!(days[88].percent, Some(50.0));
    assert_eq!(days[89].percent, Some(100.0));

    app.travel(89.days());
    health::prune_uptime_days().await?;
    app.assert_database_count("site_uptime_days", 1).await;
    assert_eq!(app::http::daily::uptime_days(site.id).await?[0].percent, Some(100.0));

    Ok(())
}

#[laravel::test]
async fn a_check_that_cannot_be_saved_does_not_skip_the_next_site(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    support::site_with_releases(&team, 1).await?;
    support::site_with_releases(&team, 1).await?;
    laravel::db::query!("ALTER TABLE health_checks ADD CONSTRAINT reject_first_answer CHECK (status_code <> 503)")
        .statement()
        .await?;
    let checker = FakeHealthChecker::new([FakeHealth::Status(503), FakeHealth::Status(200)]);

    health::check_all(&checker).await?;

    app.assert_database_count("health_checks", 1).await;
    app.assert_database_has("health_checks", json!({"status_code": 200}))
        .await;
    app.assert_database_count("site_uptime_days", 1).await;
    Ok(())
}

#[laravel::test]
async fn a_missing_site_list_fails_the_health_check(_app: Application) -> laravel::Result<()> {
    laravel::db::query!("ALTER TABLE sites RENAME TO unavailable_sites")
        .statement()
        .await?;
    let checker = FakeHealthChecker::always(200);
    assert!(health::check_all(&checker).await.is_err());
    assert!(checker.requests().is_empty());
    Ok(())
}

/// One site answers, some refuse at once, and the others take the connection and say nothing.
struct Outage {
    answers: String,
    refuses: Vec<String>,
}

#[async_trait::async_trait]
impl HealthChecker for Outage {
    async fn check(&self, url: &str) -> Result<HealthResponse, HealthError> {
        if self.refuses.iter().any(|domain| url.contains(domain.as_str())) {
            return Err(HealthError::Request("connection refused".into()));
        }
        // After the refusals, so that they come before anybody knows that the panel is online.
        tokio::time::sleep(Duration::from_millis(50)).await;
        if url.contains(&self.answers) {
            return Ok(HealthResponse {
                status: 200,
                elapsed: Duration::from_millis(3),
            });
        }
        std::future::pending().await
    }
}

struct OutageRemote(support::FakeRemote, Arc<Outage>);

#[async_trait::async_trait]
impl Remote for OutageRemote {
    async fn scan_host_key(&self, server: &Server) -> Option<String> {
        self.0.scan_host_key(server).await
    }

    async fn connect_with_timeout(&self, server: &Server, limit: Option<Duration>) -> laravel::Result<Connection> {
        self.0.connect_with_timeout(server, limit).await
    }

    fn health(&self) -> Arc<dyn HealthChecker> {
        self.1.clone()
    }

    async fn panel_online(&self) -> bool {
        panic!("a site answered, so nobody has to ask")
    }

    async fn answers_outside(&self, _: std::net::IpAddr) -> Option<bool> {
        None
    }

    async fn reaches(&self, _: std::net::SocketAddr) -> bool {
        true
    }
}

#[laravel::test]
async fn silent_sites_do_not_hold_back_the_answers_of_the_others(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let mut sites = Vec::new();
    for _ in 0..40 {
        sites.push(support::site_with_releases(&team, 1).await?.0);
    }
    let (last, refusing) = (&sites[39], &sites[..3]);
    let outage = Outage {
        answers: last.domain.clone(),
        refuses: refusing.iter().map(|site| site.domain.clone()).collect(),
    };
    let remote = OutageRemote(support::FakeRemote::new(), Arc::new(outage));

    // The silent ones never end, so the round does not either.
    let round = tokio::time::timeout(Duration::from_secs(3), health::check_all_while_online(&remote)).await;
    assert!(round.is_err());

    let saved = async |site: &Site| {
        HealthCheck::query()
            .filter(HealthCheck::site_id.eq(site.id))
            .pluck(HealthCheck::status_code)
            .await
    };
    assert_eq!(saved(last).await?, [200]);
    for site in refusing {
        assert_eq!(saved(site).await?, [0]);
        assert_eq!(Site::find_or_fail(site.id).await?.status, SiteStatus::Down);
    }
    assert_eq!(saved(&sites[10]).await?, Vec::<i32>::new());
    Ok(())
}

#[laravel::test]
async fn a_site_without_checks_is_not_healthy(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let at = laravel::now().timestamp();
    create!(HealthCheck {
        site: &site,
        status_code: 200,
        response_ms: 42,
        checked_at: at
    })
    .await?;
    let get = async |path: String| -> Value {
        let page = app.get(path).acting_as(&user).await;
        page.assert_ok();
        json!(page.assert_inertia().page().props)
    };
    let status = async || get(format!("/servers/{}", server.public_id)).await["sites"][0]["status"].clone();

    app.travel(4.minutes());
    assert_eq!(status().await, "up");
    app.travel(2.minutes());
    assert_eq!(status().await, "unchecked");

    let tab = get("/sites".to_owned()).await;
    assert_eq!(tab["sites"][0]["status"], "unchecked");
    assert_eq!(tab["sites"][0]["response_ms"], Value::Null);
    assert_eq!(tab["sites"][0]["checked_at"], json!(at));
    assert_eq!(tab["fleet"]["counts"]["sites_up"], 0);
    assert_eq!(tab["fleet"]["counts"]["sites_unchecked"], 1);
    assert_eq!(tab["fleet"]["overall"], "unchecked");
    assert_eq!(tab["fleet"]["checks_stopped"], json!({ "since": at }));
    assert_eq!(get("/servers".to_owned()).await["sites"][0]["status"], "unchecked");
    assert_eq!(
        get(format!("/sites/{}", site.public_id)).await["site"]["status"],
        "unchecked"
    );
    let overview = get("/".to_owned()).await;
    assert_eq!(overview["summary"]["sites"]["up"], 0);
    assert_eq!(overview["summary"]["sites"]["unchecked"], 1);

    // Nobody checks a site in these times, and the first check after them takes a minute.
    let mut deploy = support::deployed(&site, &releases[0], DeploymentStatus::Running).await?;
    assert_eq!(status().await, "deploying");
    update!(deploy {
        status: DeploymentStatus::Succeeded,
        finished_at: laravel::now()
    })
    .await?;
    assert_eq!(status().await, "up");
    app.travel(6.minutes());
    assert_eq!(status().await, "unchecked");
    let mut change = create!(SiteDomainChange {
        site: &site,
        from_domain: "shop.example.com",
        to_domain: "shop.example.org",
        old_role: app::models::DomainRole::Redirect,
        new_role: app::models::DomainRole::Serve,
    })
    .await?;
    update!(change {
        state: DomainChangeState::Running
    })
    .await?;
    assert_eq!(status().await, "up");
    Ok(())
}

/// What an open list of sites asks for after 15 seconds.
async fn changed_sites(app: &Application, user: &User) -> laravel::Result<Value> {
    let first = app.get("/sites").acting_as(user).await;
    let version = first.assert_inertia().page().version.clone();
    let since = laravel::now().minus(15.seconds()).timestamp().to_string();
    let answer = app
        .get("/sites")
        .acting_as(user)
        .header("x-inertia", "true")
        .header("x-inertia-version", version.as_str())
        .header("x-inertia-partial-component", "Sites/Index")
        .header("x-inertia-partial-data", "sites")
        .header("x-sokmo-since", since.as_str())
        .await;
    answer.assert_ok();
    Ok(answer.json()["props"]["sites"].clone())
}

/// The page is open while the checks stop: no row of the site changes.
#[laravel::test]
async fn an_open_list_hears_that_the_checks_stopped(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    app.travel(1.hours());
    create!(HealthCheck {
        site: &site,
        status_code: 200,
        response_ms: 42,
        checked_at: laravel::now().timestamp()
    })
    .await?;
    let poll = async || changed_sites(&app, &user).await;
    app.travel(4.minutes());
    assert_eq!(poll().await?, json!([]));
    app.travel(65.seconds());
    assert_eq!(poll().await?[0]["status"], "unchecked");
    app.travel(5.minutes());
    assert_eq!(poll().await?, json!([]));
    Ok(())
}

/// A deploy or a new domain stops the checks for a while. The five minutes begin after that.
#[laravel::test]
async fn an_open_list_hears_that_no_check_came_after_a_deploy_or_a_new_domain(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    let quiet_then_unchecked = async || -> laravel::Result<()> {
        app.travel(290.seconds());
        assert_eq!(changed_sites(&app, &user).await?, json!([]));
        app.travel(15.seconds());
        assert_eq!(changed_sites(&app, &user).await?[0]["status"], "unchecked");
        app.travel(5.minutes());
        assert_eq!(changed_sites(&app, &user).await?, json!([]));
        Ok(())
    };

    let mut deploy = support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
    update!(deploy {
        finished_at: laravel::now()
    })
    .await?;
    quiet_then_unchecked().await?;

    create!(SiteDomainChange {
        site: &site,
        from_domain: "shop.example.com",
        to_domain: "shop.example.org",
        old_role: app::models::DomainRole::Redirect,
        new_role: app::models::DomainRole::Serve,
        state: DomainChangeState::Done,
    })
    .await?;
    quiet_then_unchecked().await
}
