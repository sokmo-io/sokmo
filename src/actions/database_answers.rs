//! Whether the database programs that sites use take connections, asked every minute.
//!
//! The check of a site cannot tell: a page without data answers 200 while every other page fails. And
//! the reading of a server comes every five minutes, which is late. So this is one more connection per
//! minute to each server that keeps the data of a site, for one small command. A connection held open would
//! hear it sooner, but then every small server keeps an SSH session in its memory for ever.
//!
//! A program counts as stopped after as many failed checks as a site. Pages and messages both wait for
//! that. Work on the server can excuse failures for up to ten minutes. When the database takes
//! connections again, the pages say so at once, and the message waits until that stayed so.

use std::collections::{HashMap, HashSet};

use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::task;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde::Serialize;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::database_programs::{
    self, CheckFailure, DATABASE_ANSWERS_AGENT, DatabaseAnswer, DatabaseAnswers, DatabaseStart,
};
use sokmo_engine::look::UnitState;

use super::database_programs::{sites_in, work_in};
use super::log_sources::has_agent;
use super::server_changes;
use crate::models::{
    ALMOST_FULL_PERCENT, DatabaseMonitor, METRICS_FRESH_SECONDS, MissedChecks, Server, ServerDatabase, ServerMetric,
    ServerStatus, Site, SiteStatus,
};
use crate::notifications::{
    Answered, NotificationSettings, Outage, SiteMonitor, Subject, database_down, database_recovered,
    database_unchecked, notify, notify_with, outage_answered, outage_ended, outage_failed,
};
use crate::services::commands::{Captured, capture_data};
use crate::services::remote::{Connection, Remote};

/// How many servers are asked at once.
const CONCURRENCY: usize = 16;
/// A server that just started still starts its programs.
const YOUNG_SECONDS: u64 = 3 * 60;
/// Work on the server excuses a silent program for this long. An apt that waits for an answer holds its
/// lock for ever.
const EXCUSED_MINUTES: i64 = 10;
/// An older check says nothing about now.
const FRESH_MINUTES: i64 = 10;
/// How many sites a page names.
const NAMED: u64 = 3;

/// Whether this server says it. An older agent is not asked, and nothing changes for it.
pub fn supported(server: &Server) -> bool {
    server.known_status() == ServerStatus::Ready
        && !server.switch_holds_work()
        && has_agent(server, DATABASE_ANSWERS_AGENT)
}

/// The programs that sites use, by the ID of the server that has them. No site needs any other.
async fn used() -> laravel::Result<HashMap<u64, Vec<DatabaseKind>>> {
    let pairs: Vec<(i64, String)> = db::query!(
        "SELECT DISTINCT CASE database WHEN 'server' THEN database_server_id ELSE server_id END AS keeper, database_kind
         FROM sites
         WHERE removing_at IS NULL AND (database = 'local' OR database = 'server' AND database_server_id IS NOT NULL)
         ORDER BY 1, 2"
    )
    .select_as()
    .await?;
    let mut used: HashMap<u64, Vec<DatabaseKind>> = HashMap::new();
    for (server, kind) in pairs {
        if let (Ok(server), Some(kind)) = (u64::try_from(server), DatabaseKind::from_key(&kind)) {
            used.entry(server).or_default().push(kind);
        }
    }
    let unknown = ServerDatabase::query()
        .filter(!ServerDatabase::known_state())
        .get()
        .await?;
    for row in unknown {
        if let Some(kinds) = used.get_mut(&row.server_id) {
            kinds.retain(|kind| *kind != row.program());
        }
    }
    used.retain(|_, kinds| !kinds.is_empty());
    Ok(used)
}

pub async fn ask_all(remote: &dyn Remote) -> laravel::Result<()> {
    let used = used().await?;
    let uses = |monitor: &DatabaseMonitor| {
        used.get(&monitor.server_id)
            .is_some_and(|kinds| kinds.contains(&monitor.program()))
    };
    for monitor in monitors().with(DatabaseMonitor::server).get().await? {
        if !monitor.server.known() {
            continue;
        }
        // Nobody uses it any more, or nobody can ask about it any more.
        if !uses(&monitor) || !has_agent(&monitor.server, DATABASE_ANSWERS_AGENT) {
            forget(&monitor).await?;
        }
    }
    if used.is_empty() {
        return Ok(());
    }
    let servers = Server::query()
        .filter(Server::id.is_in(used.keys().copied().collect::<Vec<_>>()))
        // One that does not answer over SSH has its own alert.
        .filter(Server::with_status(ServerStatus::Ready) & Server::metrics_failures.eq(0))
        .order_by(Server::id)
        .get()
        .await?;
    let servers: Vec<Server> = servers.into_iter().filter(supported).collect();
    let answers = task::map(servers, CONCURRENCY, async |server| {
        let answers = match remote.connect_for_poll(&server).await {
            Ok(connection) => {
                let asked = laravel::now().timestamp();
                read(&connection).await.map(|answers| (asked, answers))
            }
            Err(error) => Err(error),
        };
        Ok::<_, laravel::Error>((server, answers))
    })
    .await?;
    for (server, answers) in answers {
        let result = match answers {
            Ok((asked, answers)) => record_all(&server, &answers, &used[&server.id], asked).await,
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            tracing::warn!(server_id = server.id, %error, "could not tell whether the database programs answer");
        }
    }
    Ok(())
}

pub(super) async fn read(connection: &Connection) -> laravel::Result<DatabaseAnswers> {
    let answer = capture_data(&*connection.runner, &database_programs::answers()).await?;
    if !answer.succeeded {
        return Err(laravel::Error::msg(format!(
            "The agent did not say it ({}): {}",
            answer.exit,
            answer.last_line()
        )));
    }
    Ok(serde_json::from_str(&answer.lines.concat())?)
}

async fn record_all(
    server: &Server,
    answers: &DatabaseAnswers,
    used: &[DatabaseKind],
    asked: Timestamp,
) -> laravel::Result<()> {
    let busy = answers.busy || answers.uptime < YOUNG_SECONDS;
    for answer in answers.programs.iter().filter(|answer| used.contains(&answer.kind)) {
        record(server, answer, busy, asked).await?;
    }
    // Only agents that send this list can account for omitted programs.
    let Some(unchecked) = &answers.unchecked else {
        return Ok(());
    };
    if server.agent_phase.is_some() {
        return Ok(());
    }
    for &kind in used {
        if answers.programs.iter().any(|answer| answer.kind == kind) {
            continue;
        }
        let reason = unchecked
            .iter()
            .find(|one| one.kind == kind)
            .map_or(CheckFailure::UnknownProgram, |one| one.reason);
        if reason != CheckFailure::Installing && server.keeps(kind).await? {
            missed(server, kind, reason, busy, asked).await?;
        }
    }
    Ok(())
}

fn monitor_of(server_id: u64, kind: DatabaseKind) -> db::Builder<DatabaseMonitor> {
    DatabaseMonitor::query().filter(DatabaseMonitor::server_id.eq(server_id) & DatabaseMonitor::kind.eq(kind.key()))
}

async fn locked(server: &Server, kind: DatabaseKind, now: Timestamp) -> laravel::Result<Option<DatabaseMonitor>> {
    if let Some(monitor) = monitor_of(server.id, kind).lock_for_update().first().await? {
        return Ok(Outage::accepts_check(Some(monitor.checked_at), now, laravel::now().timestamp()).then_some(monitor));
    }
    // Recovery removes the monitor. A poll still in flight must not reopen it.
    let last = Outage::query()
        .filter(Outage::server_id.eq(server.id) & Outage::database_kind.eq(kind.key()))
        .filter(Outage::ended_at.is_not_null())
        .order_by(Outage::id.desc())
        .first()
        .await?
        .and_then(|outage| outage.answered_at.or(outage.ended_at));
    if !Outage::accepts_check(last, now, laravel::now().timestamp()) {
        return Ok(None);
    }
    create!(DatabaseMonitor {
        server_id: server.id,
        kind: kind.key(),
        failing_since: now,
        checked_at: now,
    })
    .await
    .map(Some)
}

fn excused(now: Timestamp, since: Timestamp, busy: bool) -> bool {
    busy && since > now.minus(EXCUSED_MINUTES.minutes())
}

async fn missed(
    server: &Server,
    kind: DatabaseKind,
    reason: CheckFailure,
    busy: bool,
    now: Timestamp,
) -> laravel::Result<()> {
    db::transaction(async |_| {
        keep(server).await?;
        let Some(mut monitor) = locked(server, kind, now).await? else {
            return Ok(());
        };
        let down = monitor.down_since.is_some() && monitor.consecutive_failures > 0;
        let continues = down || monitor.continues(now);
        let since = if continues { monitor.failing_since } else { now };
        let previous = monitor.unchecked.as_ref().map(|run| &run.0);
        let mut run = if excused(now, since, busy) {
            previous.cloned()
        } else {
            Some(MissedChecks::next(previous, monitor.missed_last(), now, reason))
        };
        let tell = run.as_ref().is_some_and(|run| run.to_tell(down));
        if let Some(run) = &mut run {
            run.told |= tell;
        }
        let failures = if continues { monitor.consecutive_failures } else { 0 };
        update!(monitor {
            checked_at: now,
            failing_since: since,
            consecutive_failures: failures,
            unchecked: run.map(Json),
        })
        .await?;
        if tell {
            Box::pin(notify(database_unchecked(server, kind, reason))).await?;
        }
        Ok(())
    })
    .await
}

#[derive(Serialize)]
pub struct UncheckedDatabase {
    kind: DatabaseKind,
    reason: &'static str,
    advice: &'static str,
}

pub async fn unchecked_on(server_id: u64) -> laravel::Result<Vec<UncheckedDatabase>> {
    let oldest = laravel::now().minus(FRESH_MINUTES.minutes()).timestamp();
    let rows = monitors()
        .filter(DatabaseMonitor::server_id.eq(server_id) & DatabaseMonitor::unchecked.is_not_null())
        .order_by(DatabaseMonitor::id)
        .get()
        .await?;
    Ok(rows
        .iter()
        .filter_map(|monitor| {
            let run = monitor.unchecked.as_ref()?;
            (run.reported() && run.last >= oldest && monitor.missed_last()).then(|| UncheckedDatabase {
                kind: monitor.program(),
                reason: run.reason.explanation(),
                advice: run.reason.advice(monitor.program()),
            })
        })
        .collect())
}

/// Notes one answer. The state and its message are saved together or not at all, so the next check tries
/// both again.
async fn record(server: &Server, answer: &DatabaseAnswer, busy: bool, now: Timestamp) -> laravel::Result<()> {
    let kind = answer.kind;
    if answer.answers {
        if monitor_of(server.id, kind).exists().await? {
            back(server, kind, false, now).await?;
        }
        return Ok(());
    }
    let unit_state = answer.state.map(|state| word(state).to_owned());
    let threshold = i32::try_from(NotificationSettings::current().down_after_checks.max(1)).unwrap_or(i32::MAX);
    db::transaction(async |_| {
        keep(server).await?;
        let Some(mut monitor) = locked(server, kind, now).await? else {
            return Ok(());
        };
        if monitor.down_since.is_some() {
            return still_silent(server, monitor, unit_state, now).await;
        }
        let goes_on = monitor.continues(now);
        // Checks that failed themselves are no head start for an outage.
        let only_missed = monitor.consecutive_failures == 0 && monitor.missed_last();
        let since = if goes_on && (busy || !only_missed) {
            monitor.failing_since
        } else {
            now
        };
        let failures = match (excused(now, since, busy), goes_on) {
            (true, _) => 0,
            (false, true) => monitor.consecutive_failures.saturating_add(1),
            (false, false) => 1,
        };
        update!(monitor {
            consecutive_failures: failures,
            failing_since: since,
            checked_at: now,
            unit_state,
        })
        .await?;
        if failures < threshold {
            return Ok(());
        }
        update!(monitor { down_since: now }).await?;
        outage_failed(Subject::Database(server, kind), since, now).await?;
        let sites = work_in(server.id, kind).order_by(Site::domain).get().await?;
        // Without it the message still goes out.
        let change = server_changes::naming(server, kind, since).await?;
        if let Some(change) = &change
            && !server_changes::told(change, kind).await?
        {
            return Ok(());
        }
        let disk = almost_full_disk(server, now).await?;
        Box::pin(notify(database_down(server, &monitor, &sites, change.as_ref(), disk))).await?;
        Ok(())
    })
    .await
}

/// How full the disk of a server is, in percent, when that can be why its database stopped.
async fn almost_full_disk(server: &Server, now: Timestamp) -> laravel::Result<Option<i16>> {
    let fresh = now.minus(METRICS_FRESH_SECONDS.seconds());
    let reading = ServerMetric::query()
        .filter(ServerMetric::server_id.eq(server.id) & ServerMetric::captured_at.ge(fresh))
        .order_by(ServerMetric::captured_at.desc())
        .order_by(ServerMetric::id.desc())
        .first()
        .await?;
    Ok(reading
        .and_then(|reading| reading.disk_used_percent())
        .filter(|used| *used >= ALMOST_FULL_PERCENT))
}

/// One more failed check of a program that the team was told about. Call it in a transaction, with `monitor` locked.
async fn still_silent(
    server: &Server,
    mut monitor: DatabaseMonitor,
    unit_state: Option<String>,
    now: Timestamp,
) -> laravel::Result<()> {
    let before = monitor.failing_since;
    let failures = monitor.consecutive_failures.saturating_add(1);
    update!(monitor {
        consecutive_failures: failures,
        // For the pages, the run of now: it took connections until then.
        failing_since: if failures == 1 { now } else { before },
        checked_at: now,
        unit_state,
    })
    .await?;
    outage_failed(Subject::Database(server, monitor.program()), before, now).await?;
    Ok(())
}

fn word(state: UnitState) -> &'static str {
    match state {
        UnitState::Running => "running",
        UnitState::Restarting => "restarting",
        UnitState::Failed => "failed",
        UnitState::Stopped => "stopped",
    }
}

/// The program takes connections again. The team hears it when it heard of the end, and that stayed so. When a person
/// has started it, that is `sure`.
async fn back(server: &Server, kind: DatabaseKind, sure: bool, now: Timestamp) -> laravel::Result<()> {
    db::transaction(async |_| {
        keep(server).await?;
        let Some(mut monitor) = monitor_of(server.id, kind).lock_for_update().first().await? else {
            return Ok(());
        };
        if !Outage::accepts_check(Some(monitor.checked_at), now, laravel::now().timestamp()) {
            return Ok(());
        }
        let warned = monitor.unchecked.as_ref().and_then(|run| run.0.after_answer(now));
        // After a short stumble nobody was told, so its sites keep their count.
        if monitor.down_since.is_none() {
            if warned.is_none() {
                monitor_of(server.id, kind).delete().await?;
                return Ok(());
            }
            update!(monitor {
                consecutive_failures: 0,
                failing_since: now,
                unchecked: warned.map(Json),
                checked_at: now,
            })
            .await?;
            return Ok(());
        }
        let subject = Subject::Database(server, kind);
        let ended = if sure {
            outage_ended(subject, now).await?
        } else {
            match outage_answered(subject, now).await? {
                Answered::NotYet => {
                    update!(monitor {
                        consecutive_failures: 0,
                        unchecked: warned.map(Json),
                        checked_at: now,
                    })
                    .await?;
                    return Ok(());
                }
                Answered::Over(ended) => Some(*ended),
                Answered::Nothing => None,
            }
        };
        match warned {
            // The same warning does not come twice within ten good minutes.
            Some(warned) => {
                update!(monitor_of(server.id, kind) {
                    consecutive_failures: 0,
                    down_since: None::<Timestamp>,
                    unit_state: None::<String>,
                    failing_since: now,
                    unchecked: Some(Json(warned)),
                    checked_at: now,
                })
                .await?;
            }
            None => {
                monitor_of(server.id, kind).delete().await?;
            }
        }
        // The checks of its sites failed with it. Those that still fail get a fresh run, then their own alert. What began
        // to fail while it took connections has another reason, and keeps its count.
        let answers_since = ended.as_ref().map_or(now, |ended| ended.at);
        update!(SiteMonitor::query()
            .filter(SiteMonitor::site_id.is_in(work_in(server.id, kind).select_column(Site::id)))
            .filter(SiteMonitor::down_since.is_null() & SiteMonitor::failing_since.lt(answers_since)) {
            consecutive_failures: 0,
            failing_since: None::<Timestamp>,
        })
        .await?;
        let sites = work_in(server.id, kind).order_by(Site::domain).get().await?;
        let notice = database_recovered(server, &monitor, ended.as_ref(), &sites);
        let told = ended.map(|ended| ended.told).unwrap_or_default();
        Box::pin(notify_with(notice, &told)).await?;
        Ok(())
    })
    .await
}

async fn forget(monitor: &DatabaseMonitor) -> laravel::Result<()> {
    db::transaction(async |_| {
        keep(&monitor.server).await?;
        monitor_of(monitor.server_id, monitor.program()).delete().await?;
        outage_ended(
            Subject::Database(&monitor.server, monitor.program()),
            laravel::now().timestamp(),
        )
        .await?;
        Ok(())
    })
    .await
}

/// Takes the server before what hangs on it, as a removal does, so the two cannot wait for each other.
async fn keep(server: &Server) -> laravel::Result<()> {
    let id = i64::try_from(server.id)?;
    db::query!("SELECT id FROM servers WHERE id = {id} FOR KEY SHARE")
        .statement()
        .await?;
    Ok(())
}

/// Those of these sites whose own alert waits, because the program with their data does not answer: the message
/// about the program names them all.
pub async fn explained(sites: &[Site]) -> laravel::Result<HashSet<u64>> {
    let of = |site: &Site| {
        site.uses_program().then(|| {
            (
                site.database_server_id.unwrap_or(site.server_id),
                site.database_program(),
            )
        })
    };
    let servers: Vec<u64> = sites.iter().filter_map(of).map(|(server, _)| server).collect();
    if servers.is_empty() {
        return Ok(HashSet::new());
    }
    let silent: HashSet<(u64, DatabaseKind)> = in_trouble()
        .filter(DatabaseMonitor::server_id.is_in(servers))
        .get()
        .await?
        .iter()
        .filter(|monitor| monitor.speaks_for_sites())
        .map(|monitor| (monitor.server_id, monitor.program()))
        .collect();
    Ok(sites
        .iter()
        .filter(|site| of(site).is_some_and(|program| silent.contains(&program)))
        .map(|site| site.id)
        .collect())
}

fn monitors() -> db::Builder<DatabaseMonitor> {
    let unknown = ServerDatabase::query()
        .filter(
            ServerDatabase::server_id.eq(DatabaseMonitor::server_id) & ServerDatabase::kind.eq(DatabaseMonitor::kind),
        )
        .filter(!ServerDatabase::known_state());
    DatabaseMonitor::query().filter(!db::exists(unknown))
}

fn fresh() -> db::Builder<DatabaseMonitor> {
    let oldest = laravel::now().minus(FRESH_MINUTES.minutes()).timestamp();
    monitors().filter(DatabaseMonitor::checked_at.ge(oldest))
}

/// Those whose checks fail, and those that just began to answer after the team was told: what fails with them most
/// likely still has the same reason.
fn in_trouble() -> db::Builder<DatabaseMonitor> {
    fresh().filter(DatabaseMonitor::consecutive_failures.gt(0) | DatabaseMonitor::down_since.is_not_null())
}

/// Those that count as stopped, and took no connections at the last answer. Leave out what Sokmo
/// [lost sight of](DatabaseMonitor::lost_sight).
fn stopped() -> db::Builder<DatabaseMonitor> {
    fresh().filter(DatabaseMonitor::down_since.is_not_null() & DatabaseMonitor::consecutive_failures.gt(0))
}

/// The programs of this server in trouble, whether they count as stopped yet or not.
pub async fn silent_on(server_id: u64) -> laravel::Result<Vec<DatabaseMonitor>> {
    let mut monitors = in_trouble()
        .filter(DatabaseMonitor::server_id.eq(server_id))
        .get()
        .await?;
    monitors.retain(DatabaseMonitor::speaks_for_sites);
    Ok(monitors)
}

/// The programs that count as stopped, by the ID of the server.
pub async fn stopped_on(servers: &[u64]) -> laravel::Result<HashMap<u64, Vec<DatabaseMonitor>>> {
    let mut found: HashMap<u64, Vec<DatabaseMonitor>> = HashMap::new();
    if servers.is_empty() {
        return Ok(found);
    }
    let rows = stopped()
        .filter(DatabaseMonitor::server_id.is_in(servers))
        .order_by(DatabaseMonitor::id)
        .get()
        .await?;
    for row in rows.into_iter().filter(|row| !row.lost_sight()) {
        found.entry(row.server_id).or_default().push(row);
    }
    Ok(found)
}

/// The same, only which programs.
pub async fn stopped_kinds(servers: &[Server]) -> laravel::Result<HashMap<u64, Vec<DatabaseKind>>> {
    let ids: Vec<u64> = servers.iter().map(|server| server.id).collect();
    Ok(stopped_on(&ids)
        .await?
        .into_iter()
        .map(|(id, monitors)| (id, monitors.iter().map(DatabaseMonitor::program).collect()))
        .collect())
}

/// How many sites use this program, and how many of them are down.
pub async fn uses(server_id: u64, kind: DatabaseKind) -> laravel::Result<(i64, i64)> {
    let down = sites_in(server_id, kind).filter(Site::status.eq(SiteStatus::Down));
    let (all, down) = task::try_join!(sites_in(server_id, kind).count(), down.count())?;
    Ok((i64::try_from(all)?, i64::try_from(down)?))
}

/// A stopped program, for the page of its server.
#[derive(Clone, Debug, Serialize)]
pub struct StoppedDatabase {
    pub kind: DatabaseKind,
    pub since: Timestamp,
    /// systemd says that it runs, and it takes no connections all the same.
    pub runs: bool,
    /// The first sites that use it, those that are down before the others.
    pub sites: Vec<NamedSite>,
    pub used_by: i64,
    /// How many of them are down.
    pub down: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct NamedSite {
    pub id: Uuid,
    pub name: String,
}

impl StoppedDatabase {
    pub async fn on(server_id: u64) -> laravel::Result<Vec<Self>> {
        let mut list = Vec::new();
        for monitor in stopped_on(&[server_id]).await?.remove(&server_id).unwrap_or_default() {
            let sites = || sites_in(server_id, monitor.program());
            let (used_by, down) = uses(server_id, monitor.program()).await?;
            let named = sites()
                .order_by(db::raw!("status <> 'down'"))
                .order_by(Site::name)
                .limit(NAMED)
                .get()
                .await?;
            list.push(Self {
                kind: monitor.program(),
                since: monitor.failing_since,
                runs: monitor.runs(),
                used_by,
                down,
                sites: named
                    .into_iter()
                    .map(|site| NamedSite {
                        id: site.public_id,
                        name: site.name,
                    })
                    .collect(),
            });
        }
        Ok(list)
    }
}

/// The stopped program of one site, for its own page.
#[derive(Clone, Debug, Serialize)]
pub struct SiteDatabaseStopped {
    pub kind: DatabaseKind,
    pub since: Timestamp,
    pub runs: bool,
    pub server_id: Uuid,
    pub server_name: String,
}

impl SiteDatabaseStopped {
    pub async fn of(site: &Site) -> laravel::Result<Option<Self>> {
        if !site.uses_program() {
            return Ok(None);
        }
        let server_id = site.database_server_id.unwrap_or(site.server_id);
        let monitor = stopped()
            .filter(DatabaseMonitor::server_id.eq(server_id) & DatabaseMonitor::kind.eq(site.database_program().key()))
            .with(DatabaseMonitor::server)
            .first()
            .await?
            .filter(|monitor| !monitor.lost_sight());
        Ok(monitor.map(|monitor| Self {
            kind: monitor.program(),
            since: monitor.failing_since,
            runs: monitor.runs(),
            server_id: monitor.server.public_id,
            server_name: monitor.server.name.clone(),
        }))
    }
}

/// Starts a program that a person asked for, and notes at once whether it takes connections again.
pub async fn start(remote: &dyn Remote, server: &Server, kind: DatabaseKind) -> laravel::Result<DatabaseStart> {
    let connection = remote.connect(server).await?;
    let command = database_programs::start(kind);
    let answer = capture_data(&*connection.runner, &command).await?;
    // The agent asks the program last. A check of the minute that came while it waited is older.
    let asked = laravel::now().timestamp();
    let start = start_result(&answer)?;
    if !monitor_of(server.id, kind).exists().await? {
        return Ok(start);
    }
    if start.answers {
        back(server, kind, true, asked).await?;
    } else {
        // The good checks before it say nothing any more.
        db::transaction(async |_| {
            keep(server).await?;
            let told = monitor_of(server.id, kind).filter(DatabaseMonitor::down_since.is_not_null());
            let Some(monitor) = told.lock_for_update().first().await? else {
                return Ok(());
            };
            let unit_state = monitor.unit_state.clone();
            still_silent(server, monitor, unit_state, asked).await
        })
        .await?;
    }
    Ok(start)
}

fn start_result(answer: &Captured) -> laravel::Result<DatabaseStart> {
    if !answer.succeeded {
        let reason = match answer.code {
            Some(255) => "The SSH connection was lost or could not be opened.".to_owned(),
            Some(124) => "The start command timed out.".to_owned(),
            None => "A signal stopped the SSH command.".to_owned(),
            Some(code) => [database_programs::RUNNING_UNCHECKED, database_programs::START_UNCHECKED]
                .into_iter()
                .find(|reason| answer.last_line().ends_with(reason))
                .map_or_else(|| format!("The start command exited with code {code}."), str::to_owned),
        };
        return Err(laravel::Error::msg(reason));
    }
    serde_json::from_str(&answer.lines.concat())
        .map_err(|_| laravel::Error::msg("The server returned an unreadable start result."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_failed_connection_check_points_to_the_database_log() {
        let reason = |code: i32, line: &str| {
            start_result(&Captured {
                succeeded: code == 0,
                lines: vec![line.to_owned()],
                exit: code.to_string(),
                code: Some(code),
                disconnected: code == 255,
                timed_out: code == 124,
            })
            .unwrap_err()
            .to_string()
        };
        for check in [database_programs::RUNNING_UNCHECKED, database_programs::START_UNCHECKED] {
            assert_eq!(reason(1, &format!("Error: {check}")), check);
            assert!(reason(255, check).contains("SSH"));
        }
        for (code, expected) in [(0, "unreadable"), (1, "code 1"), (124, "timed out"), (255, "SSH")] {
            let message = reason(code, r#"{"answers":"private output"}"#);
            assert!(message.contains(expected), "{message}");
            assert!(!message.contains("private") && !message.contains("log"), "{message}");
        }
    }
}
