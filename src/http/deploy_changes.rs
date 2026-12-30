//! What the page of a deploy that went live says: what came with it, how long it was live, and whether
//! the site answers as well as before. Everything is in the database already.

use laravel::db;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp};
use serde::Serialize;

use crate::actions::deploy_changes::{Migrations, something_was_live};
use crate::models::{
    CommitSource, DeployCommit, Deployment, DeploymentChange, DeploymentStep, FileCounts, KeyFact, PhpFact, Site,
};
use crate::services::github::compare::compare_page;

/// The list comes a few seconds after the deploy. Later than this it does not come any more.
const LIST_MINUTES: i64 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Source {
    /// GitHub is being asked now.
    Pending,
    /// A deploy from before Sokmo kept the list.
    Unknown,
    /// Something was live before it, and Sokmo did not know which release.
    Unsure,
    #[serde(untagged)]
    Known(CommitSource),
}

#[derive(Debug, Serialize)]
pub struct DeployChanges {
    source: Source,
    commits: Vec<DeployCommit>,
    total: usize,
    files: Option<Files>,
    keys: Vec<KeyFact>,
    more_keys: usize,
    php: Vec<PhpFact>,
    migrations: Migrations,
    /// The same comparison on GitHub.
    compare_url: Option<String>,
    before: Option<Before>,
    /// No release was live before it. Without this and without `before`, Sokmo does not know which one was.
    nothing_before: bool,
    /// Whether visitors get this release now.
    live: bool,
    live_from: Option<Timestamp>,
    /// When another release took its place. `None` for the live one, and when Sokmo does not know it.
    live_until: Option<Timestamp>,
    next: Option<Next>,
    health: Option<Health>,
}

#[derive(Debug, Serialize)]
struct Files {
    total: usize,
    #[serde(flatten)]
    counts: FileCounts,
}

/// The release that was live before.
#[derive(Debug, Serialize)]
struct Before {
    sha: String,
    message: String,
    /// The deploy that put it live.
    deployment: Option<Uuid>,
    live_ms: Option<i64>,
}

/// The deploy that took its place.
#[derive(Debug, Serialize)]
struct Next {
    id: Uuid,
    sha: String,
    message: String,
}

#[derive(Serialize)]
pub(crate) struct ReleaseNews {
    live: bool,
    pending: bool,
}

impl DeployChanges {
    pub(crate) async fn news(deployment: &Deployment) -> laravel::Result<ReleaseNews> {
        let site = deployment.site_id.cast_signed();
        let id = deployment.id.cast_signed();
        let (release, noted) = db::query!(
            "SELECT current_release_id, EXISTS (SELECT 1 FROM deployment_changes WHERE deployment_id = {id})
             FROM sites WHERE id = {site}"
        )
        .select_one_as::<(Option<i64>, bool)>()
        .await?
        .or_abort(404)?;
        let live = deployment.has_worked()
            && release == Some(deployment.release_id.cast_signed())
            && !later(deployment).exists().await?;
        Ok(ReleaseNews {
            live,
            pending: !noted && waits_for_commits(deployment),
        })
    }

    /// `None` for a deploy that did not go live. `deployment` has its release and the one before.
    pub async fn load(
        deployment: &Deployment,
        site: &Site,
        steps: &[DeploymentStep],
        newest: bool,
    ) -> laravel::Result<Option<Self>> {
        if !deployment.has_worked() {
            return Ok(None);
        }
        let noted = DeploymentChange::first_where(DeploymentChange::deployment_id.eq(deployment.id)).await?;
        let next = if newest { None } else { next(deployment).await? };
        let live = next.is_none() && site.current_release_id == Some(deployment.release_id);
        let live_from = deployment.live_at(site.runtime, steps);
        let previous = previous(deployment).await?;
        let ids = previous.iter().chain(&next).map(|one| one.id).collect();
        let adjacent = Deployment::live_steps(ids, site.runtime).await?;
        let switched = |one: &Deployment| one.live_at(site.runtime, &adjacent);
        let live_until = next.as_ref().and_then(switched);
        let put_live = previous.as_ref().and_then(switched);
        let before = deployment.release_before().map(|release| Before {
            sha: release.short_sha().to_owned(),
            message: release.message.clone(),
            deployment: previous.map(|one| one.public_id),
            live_ms: put_live
                .zip(live_from)
                .map(|(from, to)| to.duration_since(from).as_millis() as i64),
        });
        let health = match (deployment.started_at, live_from) {
            (Some(began), Some(from)) if live || live_until.is_some() => {
                let until = live_until.unwrap_or_else(|| laravel::now().timestamp());
                Health::load(site.id, put_live, began, from, until).await?
            }
            _ => None,
        };
        let nothing_before = before.is_none() && !something_was_live(deployment).await?;
        let source = match &noted {
            Some(noted) if noted.source == CommitSource::First && deployment.was_live => {
                Source::Known(CommitSource::Same)
            }
            Some(noted) if noted.source == CommitSource::First && !nothing_before => Source::Unsure,
            Some(noted) => Source::Known(noted.source),
            None if waits_for_commits(deployment) => Source::Pending,
            None => Source::Unknown,
        };
        let compare_url = match (deployment.previous_release.as_ref(), source) {
            (Some(before), Source::Known(source))
                if before.sha != deployment.release.sha
                    && !matches!(source, CommitSource::NotGithub | CommitSource::Rollback) =>
            {
                compare_page(&site.repository, &before.sha, &deployment.release.sha)
            }
            (Some(before), Source::Unknown) if deployment.release.github_run_id.is_some() => {
                compare_page(&site.repository, &before.sha, &deployment.release.sha)
            }
            _ => None,
        };
        let mut changes = Self {
            source,
            commits: Vec::new(),
            total: 0,
            files: None,
            keys: Vec::new(),
            more_keys: 0,
            php: Vec::new(),
            migrations: Migrations::of(steps),
            compare_url,
            before,
            nothing_before,
            live,
            live_from,
            live_until,
            next: next.map(|next| Next {
                id: next.public_id,
                sha: next.release.short_sha().to_owned(),
                message: next.release.message.clone(),
            }),
            health,
        };
        if let Some(noted) = noted {
            let settings = noted.settings.0;
            changes.total = noted.total.and_then(|total| usize::try_from(total).ok()).unwrap_or(0);
            changes.files = noted.files.map(|files| Files {
                total: files.total(),
                counts: files.0,
            });
            changes.commits = noted.commits.0;
            changes.keys = settings.keys;
            changes.more_keys = settings.more_keys;
            changes.php = settings.php;
        }
        Ok(Some(changes))
    }

    pub fn is_live(&self) -> bool {
        self.live
    }
}

fn waits_for_commits(deployment: &Deployment) -> bool {
    deployment
        .finished_at
        .is_some_and(|at| at.plus(LIST_MINUTES.minutes()) > laravel::now().timestamp())
}

fn later(deployment: &Deployment) -> db::Builder<Deployment> {
    Deployment::query()
        .filter(Deployment::site_id.eq(deployment.site_id) & Deployment::id.gt(deployment.id))
        .filter(Deployment::worked())
        .order_by(Deployment::id)
}

async fn next(deployment: &Deployment) -> laravel::Result<Option<Deployment>> {
    later(deployment).with(Deployment::release).first().await
}

async fn previous(deployment: &Deployment) -> laravel::Result<Option<Deployment>> {
    let Some(release) = deployment.release_before() else {
        return Ok(None);
    };
    Deployment::query()
        .filter(Deployment::site_id.eq(deployment.site_id) & Deployment::id.lt(deployment.id))
        .filter(Deployment::release_id.eq(release.id) & Deployment::worked())
        .order_by(Deployment::id.desc())
        .first()
        .await
}

/// How the site answered before a deploy and after it.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct Health {
    verdict: Verdict,
    before: Side,
    now: Side,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Verdict {
    Same,
    Slower,
    /// A larger share of the checks fails.
    Failing,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct Side {
    minutes: i64,
    checks: i64,
    failed: i64,
    /// The answer in the middle.
    ms: Option<i64>,
}

#[derive(db::FromRow)]
struct Hour {
    hour: Timestamp,
    checks: i32,
    #[db(json)]
    times: Vec<i16>,
}

#[derive(db::FromRow)]
struct Check {
    checked_at: Timestamp,
    status_code: i32,
    response_ms: Option<i32>,
}

impl Health {
    /// Sokmo keeps each check of the last hour, and before that only whole hours.
    const HOURS: usize = 24;
    /// Fewer checks say nothing.
    const CHECKS: i64 = 5;

    /// `put_live` is when the release before went live: its hours count, and not those before it.
    async fn load(
        site_id: u64,
        put_live: Option<Timestamp>,
        began: Timestamp,
        from: Timestamp,
        until: Timestamp,
    ) -> laravel::Result<Option<Self>> {
        let site_id = i64::try_from(site_id)?;
        let Some(put_live) = put_live else { return Ok(None) };
        let first = began.minus(25.hours()).max(put_live);
        let last = from.plus(26.hours()).min(until);
        let hours: Vec<Hour> = db::query!(
            "SELECT hour, checks, to_jsonb(times) AS times FROM site_answer_hours
             WHERE site_id = {site_id} AND hour >= {first} AND hour <= {last} ORDER BY hour"
        )
        .select_as()
        .await?;
        let checks: Vec<Check> = db::query!(
            "SELECT checked_at, status_code, response_ms FROM health_checks
             WHERE site_id = {site_id} AND checked_at >= {put_live} AND checked_at <= {until}"
        )
        .select_as()
        .await?;
        Ok(Self::compare(&hours, &checks, put_live, (began, from, until)))
    }

    fn compare(
        hours: &[Hour],
        checks: &[Check],
        put_live: Timestamp,
        (began, from, until): (Timestamp, Timestamp, Timestamp),
    ) -> Option<Self> {
        let whole = |start: Timestamp, end: Timestamp| {
            let inside = move |hour: &&Hour| hour.hour >= start && hour.hour.plus(1.hours()) <= end;
            hours.iter().filter(inside).collect::<Vec<_>>()
        };
        let after = whole(from, until);
        let now = if after.len() >= 2 {
            Side::of_hours(&after[..after.len().min(Self::HOURS)])
        } else {
            Side::of_checks(checks, from, until)
        }?;
        let earlier = whole(put_live, began);
        let count = after.len().clamp(1, Self::HOURS).min(earlier.len());
        let before = Side::of_hours(&earlier[earlier.len() - count..])
            .or_else(|| Side::of_checks(checks, put_live.max(began.minus(1.hours())), began))?;
        Some(Self {
            verdict: verdict(&before, &now),
            before,
            now,
        })
    }
}

/// Small differences are noise, so only a clear one is said.
fn verdict(before: &Side, now: &Side) -> Verdict {
    if now.failed * before.checks > before.failed * now.checks {
        return Verdict::Failing;
    }
    match (before.ms, now.ms) {
        (Some(before), Some(now)) if now > before + before / 4 + 10 => Verdict::Slower,
        _ => Verdict::Same,
    }
}

impl Side {
    fn new(minutes: i64, checks: i64, mut times: Vec<i64>) -> Option<Self> {
        times.sort_unstable();
        (checks >= Health::CHECKS).then(|| Self {
            minutes,
            checks,
            failed: (checks - times.len() as i64).max(0),
            ms: times.get(times.len() / 2).copied(),
        })
    }

    fn of_hours(hours: &[&Hour]) -> Option<Self> {
        let checks = hours.iter().map(|hour| i64::from(hour.checks)).sum();
        let times = hours.iter().flat_map(|hour| &hour.times).map(|ms| i64::from(*ms));
        Self::new(hours.len() as i64 * 60, checks, times.collect())
    }

    fn of_checks(checks: &[Check], start: Timestamp, end: Timestamp) -> Option<Self> {
        let inside = |check: &&Check| check.checked_at >= start && check.checked_at < end;
        let first = checks.iter().filter(inside).map(|check| check.checked_at).min()?;
        let passed = checks.iter().filter(inside).filter(|check| check.status_code == 200);
        Self::new(
            end.duration_since(first).as_mins().max(1),
            checks.iter().filter(inside).count() as i64,
            passed.map(|check| i64::from(check.response_ms.unwrap_or(0))).collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minute: i64) -> Timestamp {
        Timestamp::from_second(1_798_000_000 / 3600 * 3600 + minute * 60).unwrap()
    }

    fn checks(minutes: std::ops::Range<i64>, ms: i32) -> Vec<Check> {
        minutes
            .map(|minute| Check {
                checked_at: at(minute),
                status_code: if ms == 0 { 502 } else { 200 },
                response_ms: Some(ms),
            })
            .collect()
    }

    fn hour(place: i64, ms: i16) -> Hour {
        Hour {
            hour: at(place * 60),
            checks: 60,
            times: vec![ms; 60],
        }
    }

    #[test]
    fn a_young_deploy_is_compared_by_its_minutes() {
        let all: Vec<Check> = [checks(100..120, 100), checks(121..141, 105)]
            .into_iter()
            .flatten()
            .collect();
        let health = Health::compare(&[], &all, at(0), (at(120), at(121), at(141))).unwrap();
        assert_eq!(health.verdict, Verdict::Same);
        assert_eq!((health.before.minutes, health.before.ms), (20, Some(100)));
        assert_eq!((health.now.minutes, health.now.ms), (20, Some(105)));

        // Too young to say anything.
        assert_eq!(Health::compare(&[], &all, at(0), (at(120), at(121), at(124))), None);
    }

    #[test]
    fn an_older_one_by_as_many_whole_hours() {
        // It went live in the third hour, which counts for neither side.
        let hours: Vec<Hour> = (0..8)
            .map(|place| hour(place, if place > 2 { 200 } else { 100 }))
            .collect();
        let health = Health::compare(&hours, &[], at(0), (at(130), at(131), at(420))).unwrap();
        assert_eq!(health.verdict, Verdict::Slower);
        assert_eq!((health.before.minutes, health.now.minutes), (120, 240));
        // The release before was live for less than an hour, and its minutes are gone.
        assert_eq!(Health::compare(&hours, &[], at(100), (at(130), at(131), at(420))), None);
    }

    #[test]
    fn more_failed_checks_count_more_than_the_time() {
        let all: Vec<Check> = [checks(100..120, 100), checks(121..131, 90), checks(131..133, 0)]
            .into_iter()
            .flatten()
            .collect();
        let health = Health::compare(&[], &all, at(0), (at(120), at(121), at(133))).unwrap();
        assert_eq!(health.verdict, Verdict::Failing);
        assert_eq!((health.now.checks, health.now.failed), (12, 2));
    }
}
