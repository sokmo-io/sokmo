//! The minute-by-minute `/up` check of every live site: the pulse on the site page.

use std::collections::HashMap;

use laravel::db;
use laravel::model::update;
use laravel::prelude::*;
use laravel::task;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde::Serialize;
use sokmo_engine::{DeployOptions, HealthChecker, HealthError, HealthResponse, SiteTarget};
use tokio::sync::Mutex;

use crate::actions::domain_way::{Told, Way};
use crate::actions::incidents;
use crate::models::{
    ANSWER_DAYS, Deployment, HealthCheck, OUT_OF_REACH, PULSE_LENGTH, Server, Site, SiteDomainChange, SiteStatus,
};
use crate::notifications;
use crate::services::dns;
use crate::services::remote::Remote;
use crate::support::writes::once;

pub(crate) type Answer = Result<HealthResponse, HealthError>;

/// An answer, and when it was asked for. It can come late, and a newer one before it.
pub(crate) struct Checked {
    asked: Timestamp,
    pub result: Answer,
}

async fn ask(health: &dyn HealthChecker, url: &str) -> Checked {
    let asked = laravel::now().timestamp();
    let result = health.check(url).await;
    Checked { asked, result }
}

/// How many sites are checked at once. A site that says nothing costs 10 seconds, so 400 of them take 40.
/// 100 open requests need about 10 MiB and 100 connections.
const CONCURRENCY: usize = 100;

/// Checks each deployed site that is up or down (not one that is deploying or waiting for its
/// first deploy), stores the result, keeps only the last [`PULSE_LENGTH`] checks per site, and
/// marks the site up on a `200` and down otherwise. A run of failed checks long enough to count
/// as an incident alerts the team once. Three good checks in a row confirm that it is back.
pub async fn check_all(health: &dyn HealthChecker) -> laravel::Result<()> {
    let round = Round {
        online: true,
        held: Vec::new(),
    };
    ask_all(health, round).await?;
    Ok(())
}

/// [`check_all`], but when no site answers at all and the panel itself is offline, the round is left
/// out: that time is unknown, and nobody's site was down.
pub async fn check_all_while_online(remote: &dyn Remote) -> laravel::Result<()> {
    let held = ask_all(&*remote.polling_health(), Round::default()).await?;
    if !held.is_empty() && !remote.panel_online().await {
        tracing::warn!("skipped the site checks: the panel has no network connection");
        return Ok(());
    }
    for (site, answer, way) in held {
        save(&site, answer, way.as_ref()).await;
    }
    Ok(())
}

/// One round of checks. A failure is only believed once the panel is known to be online, and the first
/// site that answers anything shows that.
#[derive(Default)]
struct Round {
    online: bool,
    held: Vec<(Site, Checked, Option<Told>)>,
}

impl Round {
    async fn take(&mut self, site: Site, answer: Checked, way: Option<Told>) {
        self.online |= answer.result.is_ok();
        if !self.online {
            self.held.push((site, answer, way));
            return;
        }
        save(&site, answer, way.as_ref()).await;
        for (site, answer, way) in std::mem::take(&mut self.held) {
            save(&site, answer, way.as_ref()).await;
        }
    }
}

/// Saves each answer as soon as it is there, and returns the failures of a round without any answer.
async fn ask_all(health: &dyn HealthChecker, round: Round) -> laravel::Result<Vec<(Site, Checked, Option<Told>)>> {
    // Between its old and its new main domain a site has no address to judge it by.
    let moving = SiteDomainChange::query()
        .filter(SiteDomainChange::pauses_checks())
        .select_column(SiteDomainChange::site_id);
    let sites = Server::work_sites()
        .filter(Site::known_runtime())
        .filter(Site::status.is_in([SiteStatus::Up, SiteStatus::Down]))
        .filter(Site::current_release_id.is_not_null())
        .filter(Site::id.is_not_in(moving))
        .get()
        .await?;

    // One is saved at a time, so a round needs few of the panel's database connections.
    let round = Mutex::new(round);
    task::map(sites, CONCURRENCY, async |site| {
        let url = format!("https://{}{}", site.domain, site.health_path);
        let answer = ask(health, &url).await;
        // Before its turn: a look can take seconds, and many sites can fail at once.
        let way = way_for_the_alert(&site, &answer.result).await;
        round.lock().await.take(site, answer, way).await;
        Ok::<_, laravel::Error>(())
    })
    .await?;
    Ok(round.into_inner().held)
}

/// What keeps visitors from the server, when this failed check is the one that tells the team.
async fn way_for_the_alert(site: &Site, answer: &Answer) -> Option<Told> {
    if answer.as_ref().is_ok_and(|answer| answer.is_up()) {
        return None;
    }
    let look = async {
        if !notifications::tells_next(site.id).await? {
            return Ok(None);
        }
        let server = Server::find_or_fail(site.server_id).await?;
        let dns = laravel::resolve::<dyn dns::Resolver>().await?;
        Way::look(site, &server.public_addresses(), &*dns).await
    };
    match look.await {
        Ok(way) => way.map(|way| way.told()),
        // An error here must not cost the alert.
        Err(error) => {
            tracing::warn!(%error, site.id = site.id, "could not look at the way to the site");
            None
        }
    }
}

async fn save(site: &Site, answer: Checked, way: Option<&Told>) {
    if let Err(error) = record_answer(site, answer, way).await {
        tracing::warn!(site_id = site.id, %error, "could not record health check");
    }
}

/// The sites of a team that should be checked, but were not for five minutes.
/// Few teams have one: a healthy panel checks each of them every minute.
#[derive(Clone, Default)]
pub struct Unchecked(HashMap<u64, Silent>);

#[derive(Clone, Copy)]
struct Silent {
    checked_at: Option<Timestamp>,
    /// The last check, or the end of a deploy or domain change after it. The five minutes begin here.
    since: Option<Timestamp>,
}

/// No site of the team is checked any more.
#[derive(Debug, Serialize)]
pub struct ChecksStopped {
    /// `None` when there was no check at all.
    pub since: Option<Timestamp>,
}

impl Unchecked {
    /// A deploy and a change of the main domain stop the checks, and the next one comes a moment after them.
    #[laravel::once]
    pub async fn of_team(team_id: u64) -> laravel::Result<Unchecked> {
        let team_id = i64::try_from(team_id)?;
        let silent = incidents::silent_since(laravel::now().timestamp());
        let unchecked = db::raw!(
            "(SELECT s.id, s.server_id, c.checked_at, GREATEST(c.checked_at, d.finished_at, (
                SELECT max(updated_at) FROM site_domain_changes WHERE site_id = s.id
             )) AS since FROM sites s
             LEFT JOIN LATERAL (
                SELECT checked_at FROM health_checks WHERE site_id = s.id ORDER BY checked_at DESC, id DESC LIMIT 1
             ) c ON true
             -- Only the last few deploys of a site without a check: every page asks this. By time, see newest.rs.
             LEFT JOIN LATERAL (
                SELECT max(finished_at) AS finished_at,
                    bool_or(status NOT IN ('succeeded', 'failed', 'rolled_back')
                        AND (finished_at IS NULL OR status IN ('queued', 'running'))) AS active FROM (
                    SELECT finished_at, status FROM deployments
                    WHERE site_id = s.id AND (c.checked_at IS NULL OR c.checked_at < {silent})
                    ORDER BY created_at DESC, id DESC LIMIT 5
                ) AS last
             ) d ON true
             WHERE s.team_id = {team_id} AND s.status IN ('up', 'down') AND s.current_release_id IS NOT NULL
                AND (c.checked_at < {silent} OR c.checked_at IS NULL AND d.finished_at < {silent})
                AND NOT COALESCE(d.active OR d.finished_at >= {silent}, false)) AS unchecked"
        );
        let moving = SiteDomainChange::query()
            .filter(db::raw!("site_id = unchecked.id"))
            .filter(SiteDomainChange::pauses_checks() | SiteDomainChange::updated_at.ge(silent));
        let sites: Vec<(i64, Option<Timestamp>, Option<Timestamp>)> = db::table(unchecked)
            .select(["id", "checked_at", "since"])
            .filter(!db::exists(moving))
            .filter(db::col("server_id").is_in(Server::known_ids()))
            .get()
            .await?;
        Ok(Self(
            sites
                .into_iter()
                .map(|(id, checked_at, since)| (id.cast_unsigned(), Silent { checked_at, since }))
                .collect(),
        ))
    }

    /// What people see of a site with this saved status. One that was down stays down.
    pub fn status(&self, site_id: u64, status: SiteStatus) -> SiteStatus {
        if status == SiteStatus::Up && self.0.contains_key(&site_id) {
            SiteStatus::Unchecked
        } else {
            status
        }
    }

    /// When a site that is shown as unchecked was checked last.
    pub fn last_check(&self, site_id: u64, status: SiteStatus) -> Option<Timestamp> {
        (status == SiteStatus::Unchecked).then(|| self.0.get(&site_id)?.checked_at)?
    }

    /// The sites that became unchecked after this moment.
    pub fn after(&self, moment: Timestamp) -> Vec<u64> {
        let silent = incidents::silent_since(moment);
        self.0
            .iter()
            .filter(|(_, site)| site.since.is_some_and(|at| at >= silent))
            .map(|(id, _)| *id)
            .collect()
    }

    /// For `= ANY({ids}::bigint[])`.
    pub fn ids(&self) -> String {
        let ids: Vec<String> = self.0.keys().map(ToString::to_string).collect();
        format!("{{{}}}", ids.join(","))
    }

    pub async fn stopped(&self, team_id: u64) -> laravel::Result<Option<ChecksStopped>> {
        if self.0.is_empty() {
            return Ok(None);
        }
        let silent = incidents::silent_since(laravel::now().timestamp());
        let goes_on = Server::work_sites()
            .filter(Site::team_id.eq(team_id))
            .filter(Site::health_checks.exists_where(HealthCheck::checked_at.ge(silent)))
            .exists()
            .await?;
        Ok((!goes_on).then(|| ChecksStopped {
            since: self.0.values().filter_map(|site| site.checked_at).max(),
        }))
    }
}

pub(crate) async fn check_once(site: &Site, health: &dyn HealthChecker) -> laravel::Result<i32> {
    let answer = ask(health, &site.target()?.health_url()).await;
    record_one(site, answer).await
}

/// Records an answer that came outside a round of checks. It can be the one that tells the team.
pub(crate) async fn record_one(site: &Site, answer: Checked) -> laravel::Result<i32> {
    let way = way_for_the_alert(site, &answer.result).await;
    record_answer(site, answer, way.as_ref()).await
}

/// The first 200 after a restart, or the last answer when the time is over. Nothing is recorded.
pub(crate) async fn wait_for_app(target: &SiteTarget, health: &dyn HealthChecker, options: &DeployOptions) -> Checked {
    let url = target.health_url();
    let started = std::time::Instant::now();
    loop {
        let answer = ask(health, &url).await;
        let up = answer.result.as_ref().is_ok_and(|answer| answer.is_up());
        if up || started.elapsed() >= options.health_timeout {
            return answer;
        }
        tokio::time::sleep(options.health_interval).await;
    }
}

/// `way` is for the alert, should this answer send one.
async fn record_answer(site: &Site, check: Checked, way: Option<&Told>) -> laravel::Result<i32> {
    let Checked { asked, result: answer } = check;
    let (status_code, response_ms) = match &answer {
        Ok(response) => (
            i32::from(response.status),
            Some(i32::try_from(response.elapsed.as_millis()).unwrap_or(i32::MAX)),
        ),
        // No answer at all is stored as status 0.
        Err(_) => (0, None),
    };

    record(site.id, status_code, response_ms, asked).await?;

    let status = if status_code == 200 {
        SiteStatus::Up
    } else {
        SiteStatus::Down
    };
    // A later check wins, unless it is from before the clock was set back. This is SQL because a relation would turn
    // the update into one by a list of IDs. That one overwrites a deploy that began while it waited for the row.
    let now = laravel::now().timestamp();
    let current = Site::query()
        .filter(Site::id.eq(site.id))
        .filter(Site::current_release_id.eq(site.current_release_id))
        .filter(db::raw!(
            "NOT EXISTS (
                SELECT FROM health_checks
                WHERE site_id = sites.id AND checked_at > {asked} AND checked_at <= {now}
            )"
        ));
    // A deploy may have started since the list was read; its status wins.
    let changed = update!(current.clone()
        .filter(Site::status.is_in([SiteStatus::Up, SiteStatus::Down]))
        .filter(Site::status.ne(status)) {
        status,
    })
    .await?;
    if changed > 0 && status == SiteStatus::Up {
        visitors_came(site.id).await?;
    }
    // Repeated failures still count towards an incident.
    if changed > 0 || current.filter(Site::status.eq(status)).exists().await? {
        incidents::observe(site.id, status_code, asked).await;
        notifications::observe_way(site, status_code, way, asked).await;
    }

    prune(site.id).await?;
    Ok(status_code)
}

/// What kept visitors away from the release is over.
async fn visitors_came(site_id: u64) -> laravel::Result<()> {
    update!(Deployment::query()
        .filter(Deployment::site_id.eq(site_id) & Deployment::cause.eq(OUT_OF_REACH))
        .filter(Deployment::reached_at.is_null()) {
        reached_at: laravel::now(),
    })
    .await?;
    Ok(())
}

/// Keeps the pulse, the calendar and the hours in step: one statement, so a restart leaves all of them or none.
/// It adds to counters, so it must not be sent twice.
async fn record(
    site_id: u64,
    status_code: i32,
    response_ms: Option<i32>,
    checked_at: Timestamp,
) -> laravel::Result<()> {
    let site_id = i64::try_from(site_id)?;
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
