//! What happened each night, for the marks on the Backups pages.

use std::collections::HashMap;

use laravel::db;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::time::tz::{TimeZone, TimeZoneDatabase};
use laravel::time::{Dates, Timestamp, ToSpan};
use serde::Serialize;

use crate::actions::backup_coverage::{NightReason, SiteCoverage};
use crate::models::{
    BackupDefault, BackupEvery, BackupPlan, BackupStatus, PANEL_COPY_KEEP_DAYS, PanelCopyPlan, Runtime, Server, Site,
};

const NIGHTS: usize = 14;
/// So long after its minute, a run without a row is not simply on its way.
const LATE_MINUTES: i64 = 15;

const NOT_KEPT: &str = "Copies this old are not kept.";
const NOT_ON: &str = "The schedule was not on that night.";
const BEFORE: &str = "A copy failed that day, before the schedule was turned on.";
const DELETED: &str = "Someone deleted this copy.";
const UNKNOWN: &str = "This version of Sokmo does not know the state of this copy.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NightState {
    Saved,
    /// Saved, and a restore of it had every table.
    Tested,
    Failed,
    /// The schedule was on, and no copy came of it.
    Missed,
    Running,
    /// Later today.
    Due,
    /// Nothing says whether there should be a copy.
    Unknown,
}

impl NightState {
    fn code(self) -> char {
        match self {
            Self::Saved => 's',
            Self::Tested => 't',
            Self::Failed => 'f',
            Self::Missed => 'm',
            Self::Running => 'r',
            Self::Due => 'd',
            Self::Unknown => 'u',
        }
    }
}

/// A calendar day where the schedule runs, with its newest copy.
#[derive(Clone, Debug, Serialize)]
pub struct Night {
    pub date: Date,
    pub state: NightState,
    /// When the copy began, or when it is due.
    pub at: Option<Timestamp>,
    pub bytes: Option<i64>,
    pub seconds: Option<i64>,
    /// How many good copies there are, and how many tries failed.
    pub copies: usize,
    pub failed: usize,
    pub reason: Option<String>,
    pub backup_id: Option<Uuid>,
}

/// What a plan promised.
#[derive(Clone, Copy)]
pub struct Schedule<'a> {
    pub site: Uuid,
    pub every: BackupEvery,
    pub zone: &'a str,
    pub keep_days: i16,
    pub turned_on_at: Option<Timestamp>,
    pub next_run_at: Option<Timestamp>,
}

#[derive(db::FromRow)]
struct Run {
    site: Uuid,
    id: Uuid,
    status: BackupStatus,
    tested: bool,
    bytes: Option<i64>,
    error: Option<String>,
    created_at: Timestamp,
    started_at: Option<Timestamp>,
    finished_at: Option<Timestamp>,
}

#[derive(db::FromRow)]
struct Deleted {
    domain: String,
    backup_at: String,
}

fn zone(name: &str) -> TimeZone {
    TimeZoneDatabase::bundled().get(name).unwrap_or(TimeZone::UTC)
}

fn dates(zone: &TimeZone) -> Vec<Date> {
    let today = laravel::now().timestamp().to_zoned_datetime(zone.clone()).date();
    (0..NIGHTS as i64).rev().map(|back| today.minus(back.days())).collect()
}

/// Whether every night moved by one since then.
pub fn day_began(zone_name: &str, since: Timestamp) -> bool {
    let day = |at: Timestamp| at.to_zoned_datetime(zone(zone_name)).date();
    day(since) != day(laravel::now().timestamp())
}

/// When a run was due that is late from this moment on.
pub fn late_since(moment: Timestamp) -> Timestamp {
    moment.minus(LATE_MINUTES.minutes())
}

/// The sites whose run became late after that moment. Only the time says so: no row changes.
pub fn late_after(plans: &[(Uuid, BackupEvery, String)], moment: Timestamp) -> laravel::Result<Vec<Uuid>> {
    let (from, to) = (late_since(moment), late_since(laravel::now().timestamp()));
    let mut late = Vec::new();
    for (site, every, zone) in plans {
        if BackupPlan::next_run(*every, zone, *site, from)?.is_some_and(|due| due <= to) {
            late.push(*site);
        }
    }
    Ok(late)
}

/// Before this no night is shown, in any time zone.
fn since() -> Timestamp {
    laravel::now().minus((NIGHTS as i64 + 1).days()).timestamp()
}

fn reason(run: &Run) -> Option<String> {
    match run.status {
        BackupStatus::Unknown => Some(UNKNOWN.to_owned()),
        _ => run.error.clone(),
    }
}

/// The runs of one site, newest first, as nights.
fn nights(
    zone: &TimeZone,
    schedule: Option<Schedule>,
    runs: &[Run],
    deleted: &[Timestamp],
) -> laravel::Result<Vec<Night>> {
    let now = laravel::now().timestamp();
    let day = |at: Timestamp| at.to_zoned_datetime(zone.clone()).date();
    let mut by_day: HashMap<Date, Vec<&Run>> = HashMap::new();
    for run in runs {
        by_day.entry(day(run.created_at)).or_default().push(run);
    }
    dates(zone)
        .into_iter()
        .map(|date| {
            let runs = by_day.get(&date).map(Vec::as_slice).unwrap_or_default();
            let of = |status: BackupStatus| runs.iter().copied().filter(move |run| run.status == status);
            let mut night = Night {
                date,
                state: NightState::Unknown,
                at: None,
                bytes: None,
                seconds: None,
                copies: of(BackupStatus::Succeeded).count(),
                failed: of(BackupStatus::Failed).count(),
                reason: None,
                backup_id: None,
            };
            let newest = of(BackupStatus::Succeeded)
                .next()
                .map(|run| (NightState::Saved, run))
                .or_else(|| {
                    let active = runs.iter().copied().find(|run| run.status.active());
                    active.map(|run| (NightState::Running, run))
                })
                .or_else(|| of(BackupStatus::Unknown).next().map(|run| (NightState::Unknown, run)))
                .or_else(|| of(BackupStatus::Failed).next().map(|run| (NightState::Failed, run)))
                .or_else(|| of(BackupStatus::Stopped).next().map(|run| (NightState::Missed, run)));
            let before = |run: &Run| {
                let on = schedule.filter(|schedule| schedule.every != BackupEvery::Off);
                on.and_then(|schedule| schedule.turned_on_at)
                    .is_some_and(|on| run.created_at < on)
            };
            if let Some((NightState::Failed | NightState::Missed, run)) = newest
                && before(run)
            {
                night.reason = Some(BEFORE.to_owned());
                return Ok(night);
            }
            if let Some((state, run)) = newest {
                let tested = of(BackupStatus::Succeeded).any(|run| run.tested);
                night.state = if tested { NightState::Tested } else { state };
                night.at = Some(run.started_at.unwrap_or(run.created_at));
                night.bytes = run.bytes.filter(|_| state == NightState::Saved);
                night.seconds = run
                    .started_at
                    .zip(run.finished_at)
                    .map(|(from, to)| from.diff_in_seconds(&to));
                night.reason = reason(run);
                night.backup_id = Some(run.id);
                return Ok(night);
            }

            let due = match schedule {
                Some(schedule) => {
                    let midnight = date.to_zoned_datetime(zone.clone())?.timestamp();
                    BackupPlan::next_run(schedule.every, schedule.zone, schedule.site, midnight.minus(1.second()))?
                        .filter(|at| day(*at) == date)
                        // The plan's own time wins while it is still to come.
                        .map(|at| {
                            schedule
                                .next_run_at
                                .filter(|next| *next > now && day(*next) == date)
                                .unwrap_or(at)
                        })
                        .map(|at| (schedule, at))
                }
                None => None,
            };
            if deleted.iter().any(|at| day(*at) == date) {
                night.reason = Some(DELETED.to_owned());
            } else if let Some((schedule, at)) = due {
                let kept_since = now.minus((i64::from(schedule.keep_days) * 24).hours());
                if at > late_since(now) {
                    night.state = NightState::Due;
                    night.at = Some(at);
                } else if at < kept_since {
                    night.reason = Some(NOT_KEPT.to_owned());
                } else if schedule.turned_on_at.is_some_and(|on| on <= at) {
                    night.state = NightState::Missed;
                } else {
                    night.reason = Some(NOT_ON.to_owned());
                }
            } else {
                night.reason = Some(NOT_ON.to_owned());
            }
            Ok(night)
        })
        .collect()
}

/// The nights of one site.
pub async fn of_site(site: &Site, plan: Option<&BackupPlan>) -> laravel::Result<Vec<Night>> {
    let zone = match plan {
        Some(plan) => zone(&plan.time_zone),
        None => {
            let default = BackupDefault::first_where(BackupDefault::team_id.eq(site.team_id)).await?;
            zone(default.as_ref().map_or("UTC", |default| default.time_zone.as_str()))
        }
    };
    let schedule = plan.map(|plan| Schedule {
        site: site.public_id,
        every: plan.every,
        zone: &plan.time_zone,
        keep_days: plan.keep_days,
        turned_on_at: plan.turned_on_at,
        next_run_at: plan.next_run_at,
    });
    let runs = runs(site.team_id, Whose::Sites(vec![site.public_id])).await?;
    let deleted: Vec<_> = deleted(site.team_id)
        .await?
        .into_iter()
        .filter(|(domain, _)| *domain == site.domain)
        .map(|(_, at)| at)
        .collect();
    nights(&zone, schedule, &runs, &deleted)
}

/// The nights of the panel's own copy. One that went to another storage counts for its night too.
pub async fn of_panel(plan: &PanelCopyPlan) -> laravel::Result<Vec<Night>> {
    let since = since();
    let id = plan.public_id;
    let runs: Vec<Run> = db::query!(
        "SELECT {id}::uuid AS site, public_id AS id, CASE status WHEN 'expired' THEN 'succeeded' ELSE status END AS status,
            false AS tested, bytes, CASE WHEN status = 'failed' THEN error END AS error, created_at, started_at, finished_at
         FROM panel_copies WHERE created_at > {since} ORDER BY created_at DESC, id DESC"
    )
    .select_as()
    .await?;
    let schedule = Schedule {
        site: id,
        every: BackupEvery::Daily,
        zone: &plan.time_zone,
        keep_days: PANEL_COPY_KEEP_DAYS,
        turned_on_at: Some(plan.created_at),
        next_run_at: Some(plan.next_run_at),
    };
    nights(&zone(&plan.time_zone), Some(schedule), &runs, &[])
}

/// Whose runs to read.
enum Whose {
    Team,
    /// Of its sites, and of the sites whose databases it keeps.
    Server(u64),
    Sites(Vec<Uuid>),
}

async fn runs(team_id: u64, whose: Whose) -> laravel::Result<Vec<Run>> {
    let team = i64::try_from(team_id)?;
    let (server, only) = match whose {
        Whose::Team => (None, None),
        Whose::Server(id) => (Some(i64::try_from(id)?), None),
        Whose::Sites(ids) => {
            let ids: Vec<_> = ids.iter().map(ToString::to_string).collect();
            (None, Some(format!("{{{}}}", ids.join(","))))
        }
    };
    let since = since();
    db::query!(
        "SELECT sites.public_id AS site, backups.public_id AS id, backups.status,
            backups.restore_tested_at IS NOT NULL AS tested, backups.bytes,
            CASE WHEN backups.status IN ('failed', 'stopped') THEN backups.error END AS error,
            backups.created_at, backups.started_at, backups.finished_at
         FROM backups JOIN sites ON sites.id = backups.site_id
         WHERE backups.kind = 'database' AND backups.team_id = {team} AND backups.created_at > {since}
            AND ({only}::uuid[] IS NULL OR sites.public_id = ANY({only}::uuid[]))
            AND ({server}::bigint IS NULL OR sites.server_id = {server} OR sites.database_server_id = {server})
         ORDER BY backups.created_at DESC, backups.id DESC"
    )
    .select_as()
    .await
}

/// The copies that people deleted themselves: domain and when they began.
async fn deleted(team_id: u64) -> laravel::Result<Vec<(String, Timestamp)>> {
    let team = i64::try_from(team_id)?;
    let since = since();
    let rows: Vec<Deleted> = db::query!(
        "SELECT target AS domain, meta->>'backup_at' AS backup_at FROM audit_logs
         WHERE team_id = {team} AND created_at > {since} AND action = 'backup.delete' AND meta->>'backup_at' IS NOT NULL"
    )
    .select_as()
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| Some((row.domain, row.backup_at.parse().ok()?)))
        .collect())
}

/// What the marks of all sites have in common.
#[derive(Default, Serialize)]
pub struct TeamNights {
    /// The time zone of the calendar. A page sends it back when it asks for what changed.
    pub zone: String,
    pub dates: Vec<Date>,
    /// Why nights failed. A site points at these, because many share one.
    pub reasons: Vec<String>,
}

/// Fills in the nights of every site. The page has one calendar: that of most schedules.
pub async fn of_team(team_id: u64, sites: &mut [SiteCoverage]) -> laravel::Result<TeamNights> {
    fill(team_id, Whose::Team, sites).await
}

/// The same for the sites of one server.
pub async fn of_server(server: &Server, sites: &mut [SiteCoverage]) -> laravel::Result<TeamNights> {
    fill(server.team_id, Whose::Server(server.id), sites).await
}

/// The nights of a few sites, in the calendar that the page has. Each reason comes in words.
pub async fn of_changed(team_id: u64, zone_name: &str, sites: &mut [SiteCoverage]) -> laravel::Result<()> {
    if sites.is_empty() {
        return Ok(());
    }
    let whose = Whose::Sites(sites.iter().map(|site| site.id).collect());
    mark(team_id, whose, &zone(zone_name), sites, NightReason::Text).await
}

async fn fill(team_id: u64, whose: Whose, sites: &mut [SiteCoverage]) -> laravel::Result<TeamNights> {
    let mut zones: HashMap<&str, usize> = HashMap::new();
    for site in sites.iter() {
        if let Some(zone) = &site.time_zone {
            *zones.entry(zone).or_default() += 1;
        }
    }
    let most = zones.into_iter().max_by_key(|(name, sites)| (*sites, *name));
    let name = most.map_or("UTC", |(name, _)| name).to_owned();
    let zone = zone(&name);
    let mut reasons: Vec<String> = Vec::new();
    let place = |reason: String| {
        let known = reasons.iter().position(|known| *known == reason);
        NightReason::Place(known.unwrap_or_else(|| {
            reasons.push(reason);
            reasons.len() - 1
        }))
    };
    mark(team_id, whose, &zone, sites, place).await?;
    Ok(TeamNights {
        dates: dates(&zone),
        zone: name,
        reasons,
    })
}

async fn mark(
    team_id: u64,
    whose: Whose,
    zone: &TimeZone,
    sites: &mut [SiteCoverage],
    mut say: impl FnMut(String) -> NightReason,
) -> laravel::Result<()> {
    let mut runs_of: HashMap<Uuid, Vec<Run>> = HashMap::new();
    for run in runs(team_id, whose).await? {
        runs_of.entry(run.site).or_default().push(run);
    }
    let mut deleted_of: HashMap<String, Vec<Timestamp>> = HashMap::new();
    for (domain, at) in deleted(team_id).await? {
        deleted_of.entry(domain).or_default().push(at);
    }
    for site in sites {
        let schedule = site.time_zone.as_deref().map(|zone| Schedule {
            site: site.id,
            every: site.every,
            zone,
            keep_days: site.keep_days.unwrap_or_default(),
            turned_on_at: site.turned_on_at,
            next_run_at: site.next_run_at,
        });
        let runs = runs_of.remove(&site.id).unwrap_or_default();
        let deleted = deleted_of.remove(&site.domain).unwrap_or_default();
        let mut nights = nights(zone, schedule, &runs, &deleted)?;
        if site.runtime == Runtime::Unknown {
            for night in nights.iter_mut().filter(|night| night.state == NightState::Due) {
                night.state = NightState::Unknown;
            }
        }
        site.nights = nights.iter().map(|night| night.state.code()).collect();
        site.night_reasons = nights
            .into_iter()
            .enumerate()
            .filter(|(_, night)| matches!(night.state, NightState::Failed | NightState::Missed))
            .filter_map(|(index, night)| Some((index, say(night.reason?))))
            .collect();
    }
    Ok(())
}
