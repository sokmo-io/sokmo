//! What a server says about its updates, and what the pages may say about it.
//!
//! "Up to date" needs a fresh answer from the server and a fresh look at every package source.
//! Everything else is "unknown", with the reason.

use std::collections::HashMap;

use laravel::model::row;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;
use sokmo_engine::agent;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::updates::{
    self, Installer, OldFilesKind, REBOOT_PLAN_AGENT, RELOADS_STARTED_AGENT, RebootPlan, SourceKind, SourceProblem,
    UPDATES_AGENT, UpdatesState, UpdatesStatus, WaitingKind, WaitingUpdate,
};

use crate::actions::server_changes;
use crate::models::{Server, ServerUpdate, Site};
use crate::services::commands::{Captured, capture_data};
use crate::services::remote::Connection;

/// A server with hundreds of sites needs far less.
const REPORT_LIMIT: usize = 256 * 1024;

/// Whether the server's agent answers `updates status`.
pub fn supported(server: &Server) -> bool {
    has_agent(server, UPDATES_AGENT)
}

/// Whether the server's agent says when a restart is planned, and cancels the one of its own setting.
pub fn tells_reboot_plan(server: &Server) -> bool {
    has_agent(server, REBOOT_PLAN_AGENT)
}

fn has_agent(server: &Server, first: (u64, u64, u64)) -> bool {
    server.ssh_user == agent::USER
        && server
            .agent_version
            .as_deref()
            .and_then(|version| agent::parse_version(&format!("sokmo-agent {version}")))
            .is_some_and(|version| version >= first)
}

/// Asks the server and keeps the answer. An old agent is not asked.
pub async fn refresh(connection: &Connection, server: &Server) -> laravel::Result<()> {
    if !supported(server) {
        return Ok(());
    }
    let answer = capture_data(&*connection.runner, &updates::status()).await?;
    keep(server, &answer).await
}

/// Restarts what can restart without harm, and keeps what the server says afterwards. Returns how
/// many things still use old files, apart from what only a restart of the server renews.
pub async fn restart_services(connection: &Connection, server: &Server) -> laravel::Result<usize> {
    let answer = capture_data(&*connection.runner, &updates::restart()).await?;
    let busy = [updates::INSTALLING, updates::RESTARTING];
    if !answer.succeeded
        && let Some(said) = busy.into_iter().find(|said| answer.last_line().contains(said))
    {
        return Err(laravel::Error::msg(said));
    }
    keep(server, &answer).await?;
    Ok(UpdatesStatus::parse(&answer.lines.join("\n")).map_or(0, |status| {
        status
            .old_files
            .iter()
            .filter(|old| old.kind != OldFilesKind::Server)
            .count()
    }))
}

async fn keep(server: &Server, answer: &Captured) -> laravel::Result<()> {
    if !answer.succeeded {
        return Err(laravel::Error::msg(format!(
            "The server did not finish ({}): {}",
            answer.exit,
            answer.last_line()
        )));
    }
    let text = answer.lines.join("\n");
    let (status, report): (_, serde_json::Value) = match UpdatesStatus::parse(&text) {
        Some(status) if text.len() <= REPORT_LIMIT => (status, serde_json::from_str(text.trim())?),
        _ => {
            return Err(laravel::Error::msg(
                "The server’s answer about updates was not readable.",
            ));
        }
    };
    // First, so that nobody reads "nothing changed" from an answer whose changes are not saved yet.
    let kept = server_changes::keep(server, &status).await;
    let rows = row!([ServerUpdate {
        server_id: server.id,
        report: laravel::db::Json(report),
        answered_at: laravel::now().timestamp(),
    }]);
    ServerUpdate::upsert(
        rows,
        [ServerUpdate::server_id],
        (ServerUpdate::report, ServerUpdate::answered_at),
    )
    .await?;
    kept
}

/// Why nobody knows whether the server is up to date.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UnknownReason {
    /// The server does not answer.
    Silent,
    /// Its agent cannot say.
    Agent,
    /// It has not answered this question yet.
    NoAnswer,
    /// A package source could not be read, or not for too long.
    Source,
    /// apt could not say what waits.
    Plan,
    /// The answer has parts this panel does not know.
    Newer,
}

/// For the server page.
#[derive(Debug, Serialize)]
pub struct ServerUpdates {
    pub state: UpdatesState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<UnknownReason>,
    /// The oldest of the last good looks at its sources, by the panel's clock.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub looked_at: Option<Timestamp>,
    /// Missing when unknown, null when the server has no restart planned.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reboot_at: Option<Option<Timestamp>>,
    /// Only the sources that have a problem, or a key that ends soon.
    pub sources: Vec<SourceRow>,
    pub waiting: Vec<WaitingRow>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub agent_held: bool,
    pub old_files: Vec<OldFilesRow>,
    /// Parts of the answer this panel does not know.
    pub skipped: usize,
    /// The first agent that can say what waits.
    pub agent_needed: String,
    /// A restart also reloads PHP sites that started during an installation.
    pub reloads_started: bool,
}

#[derive(Debug, Serialize)]
pub struct SourceRow {
    pub kind: SourceKind,
    pub name: String,
    pub read_at: Option<Timestamp>,
    pub problem: Option<SourceProblem>,
    /// Its last good look is recent enough, so the state does not depend on this problem.
    pub current: bool,
    /// When its key ends, if that is near or over.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_ends_at: Option<Timestamp>,
    /// An update of the agent brings the next key.
    pub agent_renews_key: bool,
}

#[derive(Debug, Serialize)]
pub struct WaitingRow {
    pub kind: WaitingKind,
    pub program: Option<String>,
    pub release: Option<String>,
    pub packages: u32,
    /// A server without it is behind.
    pub fix: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub blocked_by_hold: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kept_database: Vec<String>,
    /// Unknown for a new kind or when an older agent did not check for database exclusions.
    pub installer: Option<Installer>,
}

#[derive(Debug, Serialize)]
pub struct OldFilesRow {
    pub kind: OldFilesKind,
    /// The site's name, or the systemd unit.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site_id: Option<Uuid>,
    /// The site runs the older PHP.
    pub php: bool,
}

/// For a server in a list. Missing when nobody has to do anything, so also while updates install by themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdatesNote {
    /// Nobody knows whether they install by themselves.
    Waiting,
    /// At least one of them does not install by itself.
    ByHand,
    OldFiles,
    Unknown,
}

/// The first look of an agent can take a few minutes. An answer that is still empty after this long is a fault.
const FIRST_LOOK_SECONDS: i64 = 3_600;

/// From this version on an agent looks whether the server installs an update by itself.
const SAYS_BY_HAND_AGENT: (u64, u64, u64) = (0, 17, 0);

/// Who installs it, or nobody knows: an agent that does not look at the nightly rules cannot say it.
fn installer(server: &Server, update: &WaitingUpdate) -> Option<Installer> {
    update
        .installer()
        .filter(|who| *who == Installer::Person || has_agent(server, SAYS_BY_HAND_AGENT))
}

/// Its setup is part of this. After it, a server that has said nothing yet is worth a word in a list.
const NEW_SECONDS: i64 = 2 * FIRST_LOOK_SECONDS;

struct Answer {
    status: UpdatesStatus,
    at: Timestamp,
    /// When this server answered for the first time.
    first_at: Timestamp,
}

impl Answer {
    fn read(row: &ServerUpdate) -> Option<Self> {
        Some(Self {
            status: serde_json::from_value(row.report.0.clone()).ok()?,
            at: row.answered_at,
            first_at: row.created_at,
        })
    }

    fn passed(&self) -> u64 {
        u64::try_from(self.at.diff_in_seconds(&laravel::now().timestamp())).unwrap_or(0)
    }

    /// A time by the server's clock as a time by the panel's.
    fn time(&self, at: u64) -> Option<Timestamp> {
        let age = i64::try_from(self.status.age(at, self.passed())?).ok()?;
        Some(laravel::now().minus(age.seconds()).timestamp())
    }

    fn reboot_at(&self, passed: u64, reason: Option<UnknownReason>) -> Option<Option<Timestamp>> {
        if matches!(reason, Some(UnknownReason::Silent | UnknownReason::Agent)) {
            return None;
        }
        match self.status.reboot_plan? {
            RebootPlan::None => Some(None),
            RebootPlan::At(at) => {
                let delay = at.checked_sub(self.status.now)?;
                if delay <= passed {
                    return None;
                }
                let at = self.at.as_second().checked_add(i64::try_from(delay).ok()?)?;
                // The clocks differ by some seconds, and a restart is planned for a full minute.
                let at = at.checked_add(30)? / 60 * 60;
                Some(Some(Timestamp::from_second(at).ok()?))
            }
        }
    }

    fn reason(&self) -> UnknownReason {
        let (status, passed) = (&self.status, self.passed());
        // Such an answer is from before the first look.
        let empty = status.waiting.is_none() && status.sources.is_empty() && status.sources.skipped() == 0;
        if empty && self.first_at.diff_in_seconds(&laravel::now().timestamp()) < FIRST_LOOK_SECONDS {
            UnknownReason::NoAnswer
        } else if status.waiting.is_none() {
            UnknownReason::Plan
        } else if status.sources.iter().any(|source| !status.current(source, passed)) || status.sources.is_empty() {
            UnknownReason::Source
        } else {
            UnknownReason::Newer
        }
    }
}

fn state(server: &Server, answer: Option<&Answer>) -> (UpdatesState, Option<UnknownReason>) {
    let unknown = |reason| (UpdatesState::Unknown, Some(reason));
    if server.unreachable_since().is_some() {
        return unknown(UnknownReason::Silent);
    }
    if !supported(server) {
        return unknown(UnknownReason::Agent);
    }
    match answer {
        None => unknown(UnknownReason::NoAnswer),
        Some(answer) => match answer.status.state(answer.passed()) {
            UpdatesState::Unknown => unknown(answer.reason()),
            state => (state, None),
        },
    }
}

/// Text from a server, for a page.
fn short(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(80).collect()
}

impl ServerUpdates {
    pub async fn for_server(server: &Server) -> laravel::Result<Self> {
        let row = ServerUpdate::query()
            .filter(ServerUpdate::server_id.eq(server.id))
            .first()
            .await?;
        let answer = row.as_ref().and_then(Answer::read);
        let (state, reason) = state(server, answer.as_ref());
        let (major, minor, patch) = UPDATES_AGENT;
        let mut updates = Self {
            state,
            reason,
            looked_at: None,
            reboot_at: None,
            sources: Vec::new(),
            waiting: Vec::new(),
            agent_held: false,
            old_files: Vec::new(),
            skipped: 0,
            agent_needed: format!("{major}.{minor}.{patch}"),
            reloads_started: has_agent(server, RELOADS_STARTED_AGENT),
        };
        let Some(answer) = answer else { return Ok(updates) };
        let (status, passed) = (&answer.status, answer.passed());
        updates.reboot_at = answer.reboot_at(passed, reason);
        updates.skipped = status.skipped();
        updates.agent_held = status.agent_held;
        // The age of the oldest look, as a time.
        updates.looked_at = status
            .looked(passed)
            .and_then(|age| i64::try_from(age).ok())
            .map(|age| laravel::now().minus(age.seconds()).timestamp());
        updates.sources = status
            .sources
            .iter()
            .map(|source| SourceRow {
                kind: source.kind,
                name: short(&source.name),
                read_at: source.read_at.and_then(|at| answer.time(at)),
                problem: source.problem,
                current: status.current(source, passed),
                key_ends_at: status
                    .key_ends(source, passed)
                    .and_then(|at| Timestamp::from_second(i64::try_from(at).ok()?).ok()),
                agent_renews_key: source.agent_renews_key,
            })
            .filter(|row| row.problem.is_some() || !row.current || row.key_ends_at.is_some())
            .collect();
        updates.waiting = status
            .waiting
            .iter()
            .flat_map(|waiting| waiting.iter())
            .map(|update| WaitingRow {
                kind: update.kind,
                program: update.program.as_deref().map(short),
                release: update.release.as_deref().map(short),
                packages: update.packages,
                fix: update.kind.is_fix(),
                installer: installer(server, update),
                held: update.held.clone(),
                blocked_by_hold: update.blocked_by_hold,
                kept_database: update.kept_database.iter().flatten().map(|name| short(name)).collect(),
            })
            .collect();

        let ids: Vec<u64> = status.old_files.iter().filter_map(|old| old.site).collect();
        let sites: HashMap<u64, (Uuid, String)> = if ids.is_empty() {
            HashMap::new()
        } else {
            // The IDs come from the server, so only its own sites may answer to them.
            Site::query()
                .filter(Site::server_id.eq(server.id) & Site::id.is_in(ids))
                .get()
                .await?
                .into_iter()
                .map(|site| (site.id, (site.public_id, site.name)))
                .collect()
        };
        updates.old_files = status
            .old_files
            .iter()
            .filter_map(|old| {
                let site = old.site.map(|id| sites.get(&id));
                // A site that was just removed.
                if site == Some(None) {
                    return None;
                }
                let site = site.flatten();
                Some(OldFilesRow {
                    kind: old.kind,
                    name: site.map_or_else(
                        || short(old.unit.as_deref().unwrap_or_default()),
                        |(_, name)| name.clone(),
                    ),
                    site_id: site.map(|(id, _)| *id),
                    php: old.php,
                })
            })
            .collect();
        Ok(updates)
    }
}

/// What the lists say about these servers. One that has nothing to say is left out.
pub async fn notes(servers: &[Server]) -> laravel::Result<HashMap<u64, UpdatesNote>> {
    let ready: Vec<&Server> = servers
        .iter()
        // The card already says that a server does not answer.
        .filter(|server| server.status == crate::models::ServerStatus::Ready && server.unreachable_since().is_none())
        .collect();
    if ready.is_empty() {
        return Ok(HashMap::new());
    }
    let rows: HashMap<u64, ServerUpdate> = ServerUpdate::query()
        .filter(ServerUpdate::server_id.is_in(ready.iter().map(|server| server.id).collect::<Vec<_>>()))
        .get()
        .await?
        .into_iter()
        .map(|row| (row.server_id, row))
        .collect();
    Ok(ready
        .into_iter()
        .filter_map(|server| {
            let answer = rows.get(&server.id).and_then(Answer::read);
            let (state, reason) = state(server, answer.as_ref());
            let new = server.created_at.diff_in_seconds(&laravel::now().timestamp()) < NEW_SECONDS;
            let note = match state {
                UpdatesState::Unknown if new && reason == Some(UnknownReason::NoAnswer) => return None,
                UpdatesState::Unknown => UpdatesNote::Unknown,
                UpdatesState::UpToDate => return None,
                UpdatesState::Behind => {
                    let fixes: Vec<_> = answer
                        .iter()
                        .flat_map(|answer| answer.status.waiting.iter())
                        .flat_map(|waiting| waiting.iter())
                        .filter(|update| update.kind.is_fix())
                        .collect();
                    let restart = answer
                        .iter()
                        .flat_map(|answer| answer.status.old_files.iter())
                        .any(|old| old.kind != OldFilesKind::Server);
                    if fixes
                        .iter()
                        .any(|update| installer(server, update) == Some(Installer::Person))
                    {
                        UpdatesNote::ByHand
                    } else if restart {
                        UpdatesNote::OldFiles
                    } else if fixes.iter().any(|update| installer(server, update).is_none()) {
                        UpdatesNote::Waiting
                    } else {
                        return None;
                    }
                }
            };
            Some((server.id, note))
        })
        .collect())
}

/// Whether a database program runs files that an update replaced. Its restart then has a purpose.
pub async fn is_old(server: &Server, program: DatabaseKind) -> laravel::Result<bool> {
    // A server can also have one that Sokmo does not manage, such as MariaDB beside our MySQL.
    Ok(ServerUpdates::for_server(server).await?.old_files.iter().any(|old| {
        matches!(old.kind, OldFilesKind::Postgresql | OldFilesKind::Mysql) && old.name.starts_with(program.key())
    }))
}
