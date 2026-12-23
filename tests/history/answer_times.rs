//! The hourly answer times of a site: kept from the minute check, read for 24 hours, 7 and 30 days.

use crate::support;

use std::time::Duration;

use app::actions::health;
use app::models::{ANSWER_DAYS, Deployment, DeploymentStatus, Release, Site, User};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use sokmo_engine::{FakeHealthChecker, HealthChecker, HealthError, HealthResponse};

/// Answers 200 after this many ms.
struct AnswersIn(u64);

#[async_trait::async_trait]
impl HealthChecker for AnswersIn {
    async fn check(&self, _: &str) -> Result<HealthResponse, HealthError> {
        Ok(HealthResponse {
            status: 200,
            elapsed: Duration::from_millis(self.0),
        })
    }
}

fn at(time: &str) -> Timestamp {
    time.parse().unwrap_or_default()
}

async fn check(app: &Application, time: &str, answers: &[u64]) -> laravel::Result<()> {
    app.travel_to(at(time));
    for ms in answers {
        health::check_all(&AnswersIn(*ms)).await?;
        app.travel(1.seconds());
    }
    Ok(())
}

async fn answers(app: &Application, user: &User, site: &Site, prop: &str) -> Value {
    let response = app.get(format!("/sites/{}", site.public_id)).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    let part = page.reload_only(&[prop]).await;
    part.prop(prop).cloned().unwrap_or(Value::Null)
}

#[laravel::test]
async fn each_hour_keeps_its_answers_long_after_the_pulse_forgot_them(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    check(&app, "2026-12-21T09:10:00Z", &[40, 60, 500]).await?;
    health::check_all(&FakeHealthChecker::always(503)).await?;
    // Nothing between 10:00 and 12:00. Then more than the 60 checks of the pulse.
    let many: Vec<u64> = (1..=101).collect();
    check(&app, "2026-12-21T12:00:00Z", &many).await?;
    app.travel_to(at("2026-12-21T12:30:00Z"));

    let day = answers(&app, &user, &site, "answers_day").await;

    assert_eq!(day["from"], "2026-12-20T13:00:00Z");
    assert_eq!(day["at"], "2026-12-21T12:30:00Z");
    assert_eq!(day["since"], "2026-12-21T09:00:00Z");
    assert_eq!(day["every"], 3600);
    let steps = day["steps"].as_array().cloned().unwrap_or_default();
    assert_eq!(steps.len(), 24);
    // The failed check is counted and has no time. Of three answers nobody can name the slowest 5%.
    assert_eq!(steps[20], json!({ "checks": 4, "failed": 1, "typical": 60 }));
    for empty in [0, 19, 21, 22] {
        assert_eq!(steps[empty], json!({ "checks": 0, "failed": 0 }));
    }
    assert_eq!(
        steps[23],
        json!({ "checks": 101, "failed": 0, "typical": 51, "slowest": 96 })
    );
    Ok(())
}

#[laravel::test]
async fn an_hour_without_a_good_answer_differs_from_an_hour_without_checks(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    app.travel_to(at("2026-12-21T09:10:00Z"));
    health::check_all(&FakeHealthChecker::always(502)).await?;
    app.travel_to(at("2026-12-21T10:10:00Z"));

    let day = answers(&app, &user, &site, "answers_day").await;

    assert_eq!(day["steps"][22], json!({ "checks": 1, "failed": 1 }));
    assert_eq!(day["steps"][23], json!({ "checks": 0, "failed": 0 }));
    Ok(())
}

#[laravel::test]
async fn a_check_is_kept_in_every_table_or_in_none(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    check(&app, "2026-12-21T09:10:00Z", &[40]).await?;
    db::query!("ALTER TABLE site_answer_hours ADD CONSTRAINT stopped CHECK (checks < 2)")
        .statement()
        .await?;

    // As when the panel stops in the middle of a check.
    check(&app, "2026-12-21T09:11:00Z", &[50]).await?;

    app.assert_database_count("health_checks", 1).await;
    app.assert_database_has("site_uptime_days", json!({ "site_id": site.id, "checks": 1 }))
        .await;

    // After the restart the same hour goes on.
    db::query!("ALTER TABLE site_answer_hours DROP CONSTRAINT stopped")
        .statement()
        .await?;
    check(&app, "2026-12-21T09:59:00Z", &[60]).await?;
    check(&app, "2026-12-21T10:00:00Z", &[70]).await?;
    let kept: Vec<(i32, String)> = db::query!("SELECT checks, times::text FROM site_answer_hours ORDER BY hour")
        .select_as()
        .await?;
    assert_eq!(kept, [(2, "{40,60}".to_owned()), (1, "{70}".to_owned())]);
    Ok(())
}

#[laravel::test]
async fn the_hour_that_comes_twice_when_clocks_change_is_two_hours(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    // In New York both are 1:30 in the night, before and after the clocks go back.
    check(&app, "2026-11-01T05:30:00Z", &[40]).await?;
    check(&app, "2026-11-01T06:30:00Z", &[90]).await?;
    app.travel_to(at("2026-11-01T07:30:00Z"));

    let response = app
        .get(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .header("cookie", "sokmo_timezone=America%2FNew_York")
        .await;
    let page = response.assert_ok().assert_inertia();

    page.equals("answers_day.steps.21.typical", 40)
        .equals("answers_day.steps.22.typical", 90)
        .equals("answers_day.steps.23.checks", 0)
        .equals("answers_day.from", "2026-10-31T08:00:00Z");
    Ok(())
}

#[laravel::test]
async fn a_longer_range_is_sent_only_when_asked_for_and_counts_every_answer(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let (neighbour, _) = support::site_with_releases(&team, 1).await?;
    // One hour with many quick answers, one with a single slow answer: typical is 10, not 505.
    check(&app, "2026-12-21T06:00:00Z", &[10; 30]).await?;
    check(&app, "2026-12-21T07:00:00Z", &[1000]).await?;
    let quiet = neighbour.id.cast_signed();
    db::query!("DELETE FROM site_answer_hours WHERE site_id = {quiet}")
        .statement()
        .await?;
    app.travel_to(at("2026-12-21T13:00:00Z"));

    let response = app.get(format!("/sites/{}", site.public_id)).acting_as(&user).await;
    response
        .assert_ok()
        .assert_inertia()
        .has("answers_day")
        .missing("answers_week")
        .missing("answers_month");

    let week = answers(&app, &user, &site, "answers_week").await;
    assert_eq!(week["from"], "2026-12-14T14:00:00Z");
    assert_eq!(week["steps"].as_array().map(Vec::len), Some(168));
    assert_eq!(week["steps"][160]["typical"], 10);
    assert_eq!(week["steps"][161]["typical"], 1000);

    let month = answers(&app, &user, &site, "answers_month").await;
    assert_eq!(month["every"], 6 * 3600);
    assert_eq!(month["steps"].as_array().map(Vec::len), Some(120));
    assert_eq!(
        month["steps"][118],
        json!({ "checks": 31, "failed": 0, "typical": 10, "slowest": 10 })
    );

    let other = answers(&app, &user, &neighbour, "answers_month").await;
    assert_eq!(other["since"], json!(null));
    assert!(
        other["steps"]
            .as_array()
            .into_iter()
            .flatten()
            .all(|step| step["checks"] == 0)
    );

    let (stranger, _) = support::owner().await?;
    let refused = app.get(format!("/sites/{}", site.public_id)).acting_as(&stranger).await;
    assert_ne!(refused.status().as_u16(), 200);
    Ok(())
}

async fn deploy(site: &Site, release: &Release, status: DeploymentStatus, time: &str) -> laravel::Result<()> {
    create!(Deployment {
        team_id: site.team_id,
        site_id: site.id,
        release_id: release.id,
        trigger: app::models::Trigger::Push,
        actor: "GitHub",
        status,
        created_at: at(time),
    })
    .await?;
    Ok(())
}

#[laravel::test]
async fn deploys_that_reached_the_site_are_marked_once_for_each_hour(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 2).await?;
    app.travel_to(at("2026-12-21T12:30:00Z"));
    for (release, status, time) in [
        (0, DeploymentStatus::Succeeded, "2026-12-20T12:59:00Z"),
        (0, DeploymentStatus::Succeeded, "2026-12-21T09:05:00Z"),
        (1, DeploymentStatus::RolledBack, "2026-12-21T09:55:00Z"),
        (1, DeploymentStatus::Failed, "2026-12-21T10:05:00Z"),
        (1, DeploymentStatus::Running, "2026-12-21T12:29:00Z"),
        (0, DeploymentStatus::Succeeded, "2026-12-21T11:00:00Z"),
    ] {
        deploy(&site, &releases[release], status, time).await?;
    }

    let day = answers(&app, &user, &site, "answers_day").await;

    assert_eq!(
        day["deploys"],
        json!([
            { "at": "2026-12-21T09:55:00Z", "sha": releases[1].sha, "count": 2, "went_back": true },
            { "at": "2026-12-21T11:00:00Z", "sha": releases[0].sha, "count": 1, "went_back": false },
        ])
    );
    Ok(())
}

#[laravel::test]
async fn answer_times_are_kept_for_thirty_days(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    support::site_with_releases(&team, 1).await?;
    check(&app, "2026-11-01T09:10:00Z", &[40]).await?;
    check(&app, "2026-11-01T10:10:00Z", &[40]).await?;

    app.travel_to(at("2026-11-01T10:00:00Z").plus(ANSWER_DAYS.days()));
    for _ in 0..2 {
        health::prune_answer_hours().await?;
        app.assert_database_count("site_answer_hours", 1).await;
    }
    Ok(())
}
