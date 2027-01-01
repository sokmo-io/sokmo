//! What a server says about its own safety, and what the pages may say about it.
//!
//! The panel asks once an hour and keeps the answer, so no page waits for a server. The rules run again
//! with each upkeep: a new backup schedule changes the page although nobody asked the server.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use laravel::db::{self, Json};
use laravel::model::{row, update};
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde::{Deserialize, Serialize};
use sokmo_engine::security::{
    self as engine, BackupState, Check, Checked, Finding, KeyMemory, Kind, Needs, Page, SECURITY_AGENT, SecurityFacts,
    SiteBackup, SiteFacts, SiteNeeds, State, UpdateNeeds, Version, judge, ubuntu_until,
};
use sokmo_engine::updates::{UpdatesStatus, WaitingKind};

use crate::actions::backup_coverage::{Coverage, Of, SiteCoverage};
use crate::actions::log_sources::has_agent;
use crate::actions::php_versions::today;
use crate::models::{
    BackupEvery, ProgramState, Runtime, SecurityAcceptance, Server, ServerChange, ServerMetric, ServerSecurity,
    ServerUpdate, SetupStatus, Site, Team,
};
use crate::services::commands::capture_data;
use crate::services::remote::{Connection, private_key};
use crate::services::ssh_keys::{fingerprint, public_key};

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;
/// The first look reads the sign-ins of so long ago.
const FIRST_SIGN_INS: i64 = 30 * DAY;
/// A server with hundreds of sites needs far less.
const ANSWER_LIMIT: usize = 2 * 1024 * 1024;
/// So long without an answer, and nobody can say that a server is fine.
const OLD_HOURS: i64 = 6;
/// A look that a person asked for is over by then, or it failed.
const LOOK_MINUTES: i64 = 4;
/// The same as on the Backups tab of a site.
const TEST_OVERDUE_DAYS: i64 = 21;

/// Whether the server's agent answers `security look`.
pub fn supported(server: &Server) -> bool {
    has_agent(server, SECURITY_AGENT)
}

/// The first agent that can say it.
pub fn agent_needed() -> String {
    let (major, minor, patch) = SECURITY_AGENT;
    format!("{major}.{minor}.{patch}")
}

/// What earlier looks said.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    keys: BTreeMap<String, KeyMemory>,
    updates_wait_since: Option<i64>,
    /// By [`Check::key`].
    checks: BTreeMap<String, Was>,
    /// By [`place`].
    findings: BTreeMap<String, Since>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Was {
    state: State,
    #[serde(flatten)]
    since: Since,
}

/// Since when something is as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Since {
    pub at: i64,
    /// The first look saw it already, so it can be older.
    pub first: bool,
}

fn place(check: Check, finding: &Finding) -> String {
    format!("{}|{}|{}", check.key(), kind_key(finding.kind), finding.subject)
}

impl Memory {
    pub fn check(&self, check: Check) -> Option<Since> {
        self.checks.get(check.key()).map(|was| was.since)
    }

    pub fn finding(&self, check: Check, finding: &Finding) -> Option<Since> {
        match finding.since {
            Some(at) => Some(Since { at, first: false }),
            None => self.findings.get(&place(check, finding)).copied(),
        }
    }

    /// The last sign-in with a key.
    pub fn key_used(&self, fingerprint: &str) -> Option<i64> {
        self.keys.get(fingerprint)?.last_used
    }

    fn see_keys(&mut self, facts: &SecurityFacts, now: i64) {
        if let Some(keys) = &facts.keys {
            let there: BTreeSet<&str> = keys.iter().map(|key| &*key.fingerprint).collect();
            self.keys.retain(|fingerprint, _| there.contains(&**fingerprint));
            for fingerprint in there {
                self.keys.entry(fingerprint.to_owned()).or_insert(KeyMemory {
                    first_seen: now,
                    last_used: None,
                });
            }
        }
        for used in facts.key_uses.iter().flatten() {
            if let Some(key) = self.keys.get_mut(&used.fingerprint) {
                key.last_used = key.last_used.max(Some(used.at));
            }
        }
    }

    fn see_checks(&mut self, checks: &[Checked], now: i64) {
        let first = self.checks.is_empty();
        let mut findings = BTreeMap::new();
        for checked in checks {
            let key = checked.check.key();
            match self.checks.get_mut(key) {
                Some(was) if was.state == checked.state => {}
                Some(was) => {
                    *was = Was {
                        state: checked.state,
                        since: Since { at: now, first: false },
                    }
                }
                None => {
                    let (state, since) = (checked.state, Since { at: now, first });
                    self.checks.insert(key.to_owned(), Was { state, since });
                }
            }
            if checked.state == State::NotRead {
                let of_check = format!("{key}|");
                let known = self.findings.iter().filter(|(place, _)| place.starts_with(&of_check));
                findings.extend(known.map(|(place, since)| (place.clone(), *since)));
            }
            for finding in &checked.findings {
                let place = place(checked.check, finding);
                let since = self.findings.get(&place).copied();
                findings.insert(place, since.unwrap_or(Since { at: now, first }));
            }
        }
        self.findings = findings;
    }
}

/// The last answer, with what the rules make of it.
pub struct Look {
    pub facts: SecurityFacts,
    pub checks: Vec<Checked>,
    pub memory: Memory,
    pub looked_at: Timestamp,
    /// A person asked for a new one.
    pub looking: bool,
    /// The last try after it got no answer.
    pub failed_at: Option<Timestamp>,
}

impl Look {
    pub fn from_row(row: &ServerSecurity) -> Option<Self> {
        let looked_at = row.looked_at?;
        Some(Self {
            facts: serde_json::from_value(row.facts.as_ref()?.0.clone()).ok()?,
            checks: serde_json::from_value(row.checks.as_ref()?.0.clone()).ok()?,
            memory: serde_json::from_value(row.memory.0.clone()).unwrap_or_default(),
            looked_at,
            looking: looking(row),
            failed_at: row.asked_at.filter(|at| *at > looked_at && !looking(row)),
        })
    }

    /// Too old to call anything fine.
    pub fn old(&self) -> bool {
        too_old(self.looked_at)
    }
}

pub fn too_old(looked_at: Timestamp) -> bool {
    looked_at < laravel::now().minus(OLD_HOURS.hours()).timestamp()
}

pub fn looking(row: &ServerSecurity) -> bool {
    row.requested_at
        .is_some_and(|at| at > laravel::now().minus(LOOK_MINUTES.minutes()).timestamp())
}

pub async fn row_of(server_id: u64) -> laravel::Result<Option<ServerSecurity>> {
    ServerSecurity::first_where(ServerSecurity::server_id.eq(server_id)).await
}

/// Those that still count.
pub async fn accepted(servers: &[u64]) -> laravel::Result<Vec<SecurityAcceptance>> {
    SecurityAcceptance::query()
        .filter(SecurityAcceptance::server_id.is_in(servers.to_vec()))
        .filter(SecurityAcceptance::until.gt(laravel::now().timestamp()) & SecurityAcceptance::ended_at.is_null())
        .order_by(SecurityAcceptance::id.asc())
        .get()
        .await
}

pub fn kind_key(kind: Kind) -> String {
    let kind = serde_json::to_value(kind).unwrap_or_default();
    kind.as_str().unwrap_or_default().to_owned()
}

pub fn covers(accepted: &SecurityAcceptance, finding: &Finding) -> bool {
    accepted.kind == kind_key(finding.kind) && accepted.subjects.contains(&finding.subject)
}

/// Which of the 24 hours' slots it is for this server. The ID moves it, so 400 servers do not answer at
/// the same minute.
fn slot(server_id: u64, at: i64) -> i64 {
    let offset = i64::try_from(server_id.wrapping_mul(2_654_435_761) % 3600).unwrap_or(0);
    (at + offset).div_euclid(HOUR)
}

/// Asks the server when its hour has come, and lets the rules look again otherwise.
pub async fn refresh(connection: &Connection, server: &Server) -> laravel::Result<()> {
    if !supported(server) {
        return Ok(());
    }
    let row = row_of(server.id).await?;
    let now = laravel::now().timestamp().as_second();
    let asked = row.as_ref().and_then(|row| row.asked_at).map(Timestamp::as_second);
    if asked.is_none_or(|asked| slot(server.id, asked) != slot(server.id, now)) {
        return Box::pin(look(connection, server, false)).await;
    }
    match row.filter(|row| row.looked_at.is_some()) {
        Some(_) => Box::pin(judge_again(server)).await,
        None => Ok(()),
    }
}

/// Asks the server now.
pub async fn look(connection: &Connection, server: &Server, all: bool) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    ServerSecurity::upsert(
        row!([ServerSecurity {
            server_id: server.id,
            memory: Json(serde_json::json!({})),
            asked_at: Some(now),
        }]),
        [ServerSecurity::server_id],
        (ServerSecurity::asked_at,),
    )
    .await?;
    let row = row_of(server.id).await?;
    let before = row.as_ref().and_then(Look::from_row);
    let since = before.as_ref().map_or(now.as_second() - FIRST_SIGN_INS, |before| {
        // The clock of the server can differ.
        before.looked_at.as_second() - HOUR
    });
    let certificates = all
        || row
            .and_then(|row| row.certificates_at)
            .is_none_or(|at| now.as_second() - at.as_second() >= DAY)
        || before.is_none_or(|before| {
            before
                .checks
                .iter()
                .any(|checked| checked.check == Check::Certificates && checked.state != State::Fine)
        });
    let asked = async {
        let answer = capture_data(&*connection.runner, &engine::look(since, certificates)).await?;
        if !answer.succeeded {
            return Err(laravel::Error::msg(format!(
                "The server did not finish ({}): {}",
                answer.exit,
                answer.last_line()
            )));
        }
        let text = answer.lines.join("\n");
        SecurityFacts::parse(&text)
            .filter(|_| text.len() <= ANSWER_LIMIT)
            .ok_or_else(|| laravel::Error::msg("The server’s answer about its security was not readable."))
    };
    let done = match asked.await {
        Ok(facts) => Box::pin(keep(server, Some((facts, certificates.then_some(now))))).await,
        Err(error) => Err(error),
    };
    update!(ServerSecurity::query().filter(ServerSecurity::server_id.eq(server.id)) {
        requested_at: None::<Timestamp>,
    })
    .await?;
    done
}

/// Notes that the server could not be asked.
pub async fn note_silence(server: &Server) -> laravel::Result<()> {
    update!(ServerSecurity::query().filter(ServerSecurity::server_id.eq(server.id)) {
        requested_at: None::<Timestamp>,
        asked_at: laravel::now(),
    })
    .await?;
    Ok(())
}

/// Puts the times of the server on the panel's clock.
fn on_our_clock(facts: &mut SecurityFacts, now: i64) {
    let ahead = now - facts.now;
    facts.now = now;
    for used in facts.key_uses.iter_mut().flatten() {
        used.at += ahead;
    }
    if let Some(since) = facts.restart.as_mut().and_then(|restart| restart.since.as_mut()) {
        *since += ahead;
    }
}

/// Lets the rules look at the last answer again.
pub async fn judge_again(server: &Server) -> laravel::Result<()> {
    keep(server, None).await
}

/// Lets the rules look at a new answer, or at the last one again. The time beside an answer says when the
/// certificates were asked for, if they were.
async fn keep(server: &Server, answer: Option<(SecurityFacts, Option<Timestamp>)>) -> laravel::Result<()> {
    let now = super::claims::time();
    let needs = Box::pin(needs(server, true)).await?;
    let certificates = db::transaction(async |_| {
        let Some(mut row) = ServerSecurity::query()
            .filter(ServerSecurity::server_id.eq(server.id))
            .lock_for_update()
            .first()
            .await?
        else {
            return Ok(None);
        };
        let mut memory: Memory = serde_json::from_value(row.memory.0.clone()).unwrap_or_default();
        let old: Option<SecurityFacts> = row
            .facts
            .as_ref()
            .and_then(|facts| serde_json::from_value(facts.0.clone()).ok());
        let (facts, looked_at, certificates_at) = match answer.clone() {
            Some((mut facts, asked)) => {
                on_our_clock(&mut facts, now.as_second());
                // Two looks can overlap, and the one that asked first can answer last.
                let is_newest = asked.is_some_and(|asked| row.certificates_at.is_none_or(|at| at <= asked));
                if !is_newest {
                    facts.certificates = old.and_then(|old| old.certificates);
                }
                memory.see_keys(&facts, now.as_second());
                let read = is_newest && facts.certificates.is_some();
                (facts, Some(now), if read { Some(now) } else { row.certificates_at })
            }
            None => match old {
                Some(facts) => (facts, row.looked_at, row.certificates_at),
                None => return Ok(None),
            },
        };
        let checks = judged(&facts, &mut needs.clone(), &mut memory, now.as_second());
        memory.see_checks(&checks, now.as_second());
        update!(row {
            facts: Some(Json(serde_json::to_value(&facts)?)),
            checks: Some(Json(serde_json::to_value(&checks)?)),
            memory: Json(serde_json::to_value(&memory)?),
            looked_at,
            certificates_at,
        })
        .await?;
        Ok(facts
            .certificates
            .filter(|_| answer.is_some() && certificates_at == Some(now)))
    })
    .await?;
    if let Some(readings) = certificates
        && let Err(error) = Box::pin(super::certificate_alerts::check(server, now, &readings)).await
    {
        tracing::warn!(%error, server_id = server.id, "could not check certificate alerts");
    }
    Ok(())
}

fn judged(facts: &SecurityFacts, needs: &mut Needs, memory: &mut Memory, now: i64) -> Vec<Checked> {
    memory.updates_wait_since = needs
        .updates
        .waiting_since
        .map(|since| memory.updates_wait_since.unwrap_or(since));
    needs.updates.waiting_since = memory.updates_wait_since;
    needs.key_memory.clone_from(&memory.keys);
    needs.now = now;
    for site in &mut needs.sites {
        let said = |facts: &SiteFacts| facts.id == site.id && facts.debug.or(facts.cached_debug).is_some();
        site.laravel |= facts.sites.iter().flatten().any(said);
    }
    judge(facts, needs)
}

/// The last answer, judged with what the panel knows at this moment. It saves nothing.
pub async fn fresh(server: &Server, row: &ServerSecurity) -> laravel::Result<Option<(Look, Needs)>> {
    let Some(mut look) = Look::from_row(row) else {
        return Ok(None);
    };
    let now = laravel::now().timestamp().as_second();
    let mut needs = Box::pin(needs(server, false)).await?;
    look.checks = judged(&look.facts, &mut needs, &mut look.memory, now);
    look.memory.see_checks(&look.checks, now);
    Ok(Some((look, needs)))
}

/// What the panel knows about the server. What earlier looks said is not in it yet.
async fn needs(server: &Server, upkeep: bool) -> laravel::Result<Needs> {
    let (sites, coverage) = if upkeep {
        (Site::for_work(), Of::Upkeep(server))
    } else {
        (Site::query(), Of::Server(server))
    };
    let sites = sites
        .filter(Site::server_id.eq(server.id))
        .filter(Site::setup_status.eq(SetupStatus::Ok) & Site::removing_at.is_null())
        .order_by(Site::id.asc())
        .get()
        .await?;
    let programs = server.programs().await?;
    Ok(Needs {
        now: laravel::now().timestamp().as_second(),
        today: today(),
        web: server.role.can_create_site(),
        ssh_port: u16::try_from(server.ssh_port).unwrap_or(22),
        keys: known_keys(server).await?,
        own_key: private_key(server)
            .and_then(public_key)
            .ok()
            .as_deref()
            .and_then(fingerprint),
        key_memory: BTreeMap::new(),
        updates: updates(server).await?,
        started_at: started_at(server).await?,
        versions: server
            .os_version
            .iter()
            .filter_map(|version| {
                Some(Version {
                    name: format!("Ubuntu {version}"),
                    until: ubuntu_until(version)?,
                    page: Page::NewServer,
                    site: None,
                })
            })
            .chain(sites.iter().filter_map(|site| {
                let version = site.php()?;
                Some(Version {
                    name: format!("PHP {}", version.as_str()),
                    until: version.support().security_until,
                    page: Page::SitePhp,
                    site: Some(site.id),
                })
            }))
            .chain(programs.iter().filter_map(|program| {
                (program.state == ProgramState::Ready).then_some(())?;
                Some(Version {
                    name: format!("{} {}", program.kind.name(), program.version),
                    until: program.kind.until(&program.version)?,
                    page: Page::Databases,
                    site: None,
                })
            }))
            .collect(),
        backups: Box::pin(backups(server, coverage)).await?,
        sites: sites
            .into_iter()
            .map(|site| SiteNeeds {
                id: site.id,
                laravel: site.runtime == Runtime::Php,
                name: site.name,
            })
            .collect(),
    })
}

/// Whose each key is: the keys of the team's members.
async fn known_keys(server: &Server) -> laravel::Result<BTreeMap<String, String>> {
    let team_id = i64::try_from(server.team_id)?;
    let keys: Vec<(String, String)> = db::query!(
        "SELECT ssh_keys.fingerprint, users.name FROM ssh_keys
         JOIN users ON users.id = ssh_keys.user_id
         JOIN team_user ON team_user.user_id = users.id AND team_user.team_id = {team_id}
         ORDER BY ssh_keys.id DESC"
    )
    .select_as()
    .await?;
    let people: HashMap<u64, String> = Team::find_or_fail(server.team_id)
        .await?
        .users()
        .get()
        .await?
        .into_iter()
        .map(|user| (user.id, user.name))
        .collect();
    let claims = &server.claimed_root_keys;
    let picked = claims.iter().filter_map(|claim| {
        let name = people.get(&claim.user_id)?;
        Some((claim.fingerprint.clone(), name.clone()))
    });
    // A key that somebody picked who left the team is nobody's here.
    let verified = server.verified_root_keys.iter();
    let verified = verified.filter(|key| !claims.iter().any(|claim| claim.fingerprint == **key));
    let verified = verified.map(|key| (key.clone(), "Owner".to_owned()));
    Ok(verified.chain(picked).chain(keys).collect())
}

async fn updates(server: &Server) -> laravel::Result<UpdateNeeds> {
    let answer = ServerUpdate::first_where(ServerUpdate::server_id.eq(server.id)).await?;
    let waits = answer.as_ref().is_some_and(|answer| {
        let status: Option<UpdatesStatus> = serde_json::from_value(answer.report.0.clone()).ok();
        status.and_then(|status| status.waiting).is_some_and(|waiting| {
            waiting
                .iter()
                .any(|update| update.kind.is_fix() && update.kind != WaitingKind::Unknown)
        })
    });
    let last = ServerChange::query()
        .filter(ServerChange::server_id.eq(server.id))
        .filter(ServerChange::automatic.eq(true) & ServerChange::restarted.eq(false))
        .order_by(ServerChange::happened_at.desc())
        .first()
        .await?;
    Ok(UpdateNeeds {
        waiting_since: answer.filter(|_| waits).map(|_| laravel::now().timestamp().as_second()),
        last: last.map(|last| last.happened_at.as_second()),
    })
}

async fn started_at(server: &Server) -> laravel::Result<Option<i64>> {
    let metric = ServerMetric::query()
        .filter(ServerMetric::server_id.eq(server.id) & ServerMetric::uptime_seconds.is_not_null())
        .order_by(ServerMetric::captured_at.desc())
        .order_by(ServerMetric::id.desc())
        .first()
        .await?;
    Ok(metric.and_then(|metric| Some(metric.captured_at.as_second() - metric.uptime_seconds?)))
}

#[derive(db::FromRow)]
struct Tested {
    site: Uuid,
    site_id: i64,
    passed: Option<Timestamp>,
}

async fn backups(server: &Server, coverage: Of<'_>) -> laravel::Result<Vec<SiteBackup>> {
    let sites = Box::pin(SiteCoverage::load(coverage)).await?;
    if sites.is_empty() {
        return Ok(Vec::new());
    }
    let server_id = i64::try_from(server.id)?;
    let tests: Vec<Tested> = db::query!(
        "SELECT sites.public_id AS site, sites.id AS site_id, max(tests.ready_at) AS passed
         FROM sites LEFT JOIN backup_restores tests ON tests.site_id = sites.id
             AND (tests.backup_id IS NULL OR EXISTS (
                 SELECT FROM backups WHERE id = tests.backup_id AND kind = 'database' AND status IN ('succeeded', 'expired')
             ))
         WHERE sites.server_id = {server_id} OR sites.database_server_id = {server_id}
         GROUP BY sites.id"
    )
    .select_as()
    .await?;
    let tests: HashMap<Uuid, Tested> = tests.into_iter().map(|row| (row.site, row)).collect();
    let long_ago = laravel::now().minus(TEST_OVERDUE_DAYS.days()).timestamp();
    Ok(sites
        .into_iter()
        .filter_map(|site| {
            let tested = tests.get(&site.id)?;
            let waits_since = tested.passed.max(site.turned_on_at);
            Some(SiteBackup {
                site: u64::try_from(tested.site_id).ok()?,
                state: match site.state {
                    _ if site.other_database => BackupState::Elsewhere,
                    Coverage::Problem => BackupState::Late,
                    Coverage::Unplanned => BackupState::Unplanned,
                    Coverage::Pending => BackupState::Pending,
                    Coverage::Good => BackupState::Good,
                },
                last: site.last_good_at.map(|at| at.as_second()),
                tested: tested.passed.map(|at| at.as_second()),
                test_overdue: site.every != BackupEvery::Off && waits_since.is_some_and(|at| at <= long_ago),
                test_failed: site.test_failed,
                name: site.name,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hours_of_400_servers_begin_all_over_the_hour() {
        let mut minutes = [0; 60];
        for server in 1..=400 {
            let starts = (0..HOUR).find(|second| slot(server, *second) != slot(server, second - 1));
            minutes[usize::try_from(starts.unwrap() / 60).unwrap()] += 1;
            let changes = (1..=24 * HOUR).filter(|second| slot(server, *second) != slot(server, second - 1));
            assert_eq!(changes.count(), 24);
        }
        assert!(minutes.iter().all(|servers| (1..=12).contains(servers)), "{minutes:?}");
    }
}
