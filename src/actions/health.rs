//! The minute-by-minute `/up` check of every live site: the pulse on the site page.

use laravel::db;
use laravel::model::update;
use laravel::task;
use laravel::time::{Dates, ToSpan};
use sokmo_engine::{DeployOptions, HealthChecker, HealthError, HealthResponse, SiteTarget};

use crate::actions::incidents;
use crate::models::{ANSWER_DAYS, DomainChangeState, HealthCheck, PULSE_LENGTH, Site, SiteDomainChange, SiteStatus};
use crate::notifications;
use crate::services::remote::Remote;
use crate::support::writes::once;

pub(crate) type Answer = Result<HealthResponse, HealthError>;

/// How many sites are checked at once.
const CONCURRENCY: usize = 16;

/// Checks each deployed site that is up or down (not one that is deploying or waiting for its
/// first deploy), stores the result, keeps only the last [`PULSE_LENGTH`] checks per site, and
/// marks the site up on a `200` and down otherwise. A run of failed checks long enough to count
/// as an incident alerts the team once, and the first `200` after it says the site is back.
pub async fn check_all(health: &dyn HealthChecker) -> laravel::Result<()> {
    record_all(ask_all(health).await?).await;
    Ok(())
}

/// [`check_all`], but when no site answers at all and the panel itself is offline, the round is left
/// out: that time is unknown, and nobody's site was down.
pub async fn check_all_while_online(remote: &dyn Remote) -> laravel::Result<()> {
    let answers = ask_all(&*remote.polling_health()).await?;
    let silent = !answers.is_empty() && answers.iter().all(|(_, answer)| answer.is_err());
    if silent && !remote.panel_online().await {
        tracing::warn!("skipped the site checks: the panel has no network connection");
        return Ok(());
    }
    record_all(answers).await;
    Ok(())
}

async fn ask_all(health: &dyn HealthChecker) -> laravel::Result<Vec<(Site, Answer)>> {
    // Between its old and its new main domain a site has no address to judge it by.
    let moving = SiteDomainChange::query()
        .filter(SiteDomainChange::state.eq(DomainChangeState::Running))
        .select_column(SiteDomainChange::site_id);
    let sites = Site::query()
        .filter(Site::status.is_in([SiteStatus::Up, SiteStatus::Down]))
        .filter(Site::current_release_id.is_not_null())
        .filter(Site::id.is_not_in(moving))
        .get()
        .await?;

    task::map(sites, CONCURRENCY, async |site| {
        let url = format!("https://{}{}", site.domain, site.health_path);
        let answer = health.check(&url).await;
        Ok::<_, laravel::Error>((site, answer))
    })
    .await
}

async fn record_all(answers: Vec<(Site, Answer)>) {
    for (site, answer) in answers {
        if let Err(error) = record_answer(&site, answer).await {
            tracing::warn!(site_id = site.id, %error, "could not record health check");
        }
    }
}

pub(crate) async fn check_once(site: &Site, health: &dyn HealthChecker) -> laravel::Result<i32> {
    let answer = health.check(&site.target()?.health_url()).await;
    record_answer(site, answer).await
}

/// The first 200 after a restart, or the last answer when the time is over. Nothing is recorded.
pub(crate) async fn wait_for_app(target: &SiteTarget, health: &dyn HealthChecker, options: &DeployOptions) -> Answer {
    let url = target.health_url();
    let started = std::time::Instant::now();
    loop {
        let answer = health.check(&url).await;
        let up = answer.as_ref().is_ok_and(|answer| answer.is_up());
        if up || started.elapsed() >= options.health_timeout {
            return answer;
        }
        tokio::time::sleep(options.health_interval).await;
    }
}

pub(crate) async fn record_answer(site: &Site, answer: Answer) -> laravel::Result<i32> {
    let (status_code, response_ms) = match &answer {
        Ok(response) => (
            i32::from(response.status),
            Some(i32::try_from(response.elapsed.as_millis()).unwrap_or(i32::MAX)),
        ),
        // No answer at all is stored as status 0.
        Err(_) => (0, None),
    };

    record(site.id, status_code, response_ms).await?;

    let status = if status_code == 200 {
        SiteStatus::Up
    } else {
        SiteStatus::Down
    };
    // A deploy may have started since the list was read; its status wins.
    let changed = update!(Site::query()
        .filter(Site::id.eq(site.id))
        .filter(Site::status.is_in([SiteStatus::Up, SiteStatus::Down]))
        .filter(Site::current_release_id.eq(site.current_release_id))
        .filter(Site::status.ne(status)) {
        status,
    })
    .await?;
    // Repeated failures still count towards an incident.
    if changed > 0
        || Site::query()
            .filter(Site::id.eq(site.id) & Site::status.eq(status))
            .filter(Site::current_release_id.eq(site.current_release_id))
            .exists()
            .await?
    {
        incidents::observe(site.id, status_code).await;
        notifications::observe(site, status_code).await;
    }

    prune(site.id).await?;
    Ok(status_code)
}

/// Keeps the pulse, the calendar and the hours in step: one statement, so a restart leaves all of them or none.
/// It adds to counters, so it must not be sent twice.
async fn record(site_id: u64, status_code: i32, response_ms: Option<i32>) -> laravel::Result<()> {
    let site_id = i64::try_from(site_id)?;
    let checked_at = laravel::now().timestamp();
    let query = db::query!(
        "WITH recorded AS (
            INSERT INTO health_checks (site_id, status_code, response_ms, checked_at)
            VALUES ({site_id}, {status_code}, {response_ms}, {checked_at})
            RETURNING site_id, checked_at, status_code, response_ms
        ), calendar AS (
            INSERT INTO site_uptime_days (site_id, day, checks, passed)
            SELECT site_id, checked_at::date, 1, (status_code = 200)::int FROM recorded
            ON CONFLICT (site_id, day) DO UPDATE SET
                checks = site_uptime_days.checks + 1,
                passed = site_uptime_days.passed + EXCLUDED.passed
        )
        INSERT INTO site_answer_hours (site_id, hour, checks, times)
        SELECT site_id, date_trunc('hour', checked_at), 1,
            CASE WHEN status_code = 200 AND response_ms IS NOT NULL
                THEN ARRAY[LEAST(response_ms, 32767)::smallint] ELSE '{{}}' END
        FROM recorded
        ON CONFLICT (site_id, hour) DO UPDATE SET
            checks = site_answer_hours.checks + 1,
            times = site_answer_hours.times || EXCLUDED.times"
    );
    once(query.statement()).await?;
    Ok(())
}

pub async fn prune_uptime_days() -> laravel::Result<()> {
    let first = laravel::now().minus((crate::models::UPTIME_DAYS - 1).days()).date();
    db::query!("DELETE FROM site_uptime_days WHERE day < {first}")
        .statement()
        .await?;
    Ok(())
}

pub async fn prune_answer_hours() -> laravel::Result<()> {
    let first = laravel::now().minus(ANSWER_DAYS.days()).timestamp();
    db::query!("DELETE FROM site_answer_hours WHERE hour < {first}")
        .statement()
        .await?;
    Ok(())
}

async fn prune(site_id: u64) -> laravel::Result<()> {
    let oldest_kept: Option<u64> = HealthCheck::query()
        .filter(HealthCheck::site_id.eq(site_id))
        .order_by(HealthCheck::id.desc())
        .offset(PULSE_LENGTH - 1)
        .value(HealthCheck::id)
        .await?;

    if let Some(oldest_kept) = oldest_kept {
        HealthCheck::query()
            .filter(HealthCheck::site_id.eq(site_id) & HealthCheck::id.lt(oldest_kept))
            .delete()
            .await?;
    }

    Ok(())
}
