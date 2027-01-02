//! What changed on a site and its servers before the site went down, read from the diary. It says
//! what came before and never that it was the cause.

use std::collections::HashMap;

use laravel::db;
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde::Serialize;
use serde_json::Value;

use crate::actions::server_changes;
use crate::models::{
    ActorType, AuditLog, Deployment, DeploymentStatus, DomainChangeState, HealthCheck, MoveState, Server, ServerChange,
    ServerKey, ServerMetric, Site, SiteDomainChange, SiteMove, SiteStatus, short_sha,
};
use crate::notifications::SiteMonitor;

/// How far back it looks.
const HOURS: i64 = 48;
/// How many changes the page lists.
const LISTED: usize = 5;
/// The newest diary entries it reads. Most changes write two.
const READ: u64 = 100;
/// The job that makes a change writes its end after the app has restarted, so the first failed
/// check can come before that entry.
const LATE_MINUTES: i64 = 5;
/// A backup only counts when it ran at that moment.
const BACKUP_MINUTES: i64 = 5;
/// A shorter good time after a deploy says nothing.
const GOOD_MINUTES: i64 = 5;
const NAMED_KEYS: usize = 3;

const ON_THE_SITE: [&str; 26] = [
    "deploy",
    "rollback",
    "env.update",
    "set_env",
    "site.php",
    "site.php_settings",
    "site.php_extensions",
    "site.database_password",
    "site.database_way",
    "site.main_domain",
    "site.domain.add",
    "site.domain.remove",
    "site.domain.update",
    "site.health_path",
    "site.arrival",
    "site.protection",
    "site.protection.allow",
    "site.protection.undo",
    "site.update",
    "site.setup",
    "daemon.restart",
    "restart_daemon",
    "restore.switched",
    "restore.returned",
    "backup.start",
    "backup.finish",
];

const ON_THE_SERVER: [&str; 9] = [
    "agent.update",
    "server.agent",
    "server.address",
    "server.database_install",
    "server.database_restart",
    "server.php_remove",
    "server.postgres_restart",
    "server.provision",
    "server.restart_services",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Deploy,
    Rollback,
    Environment,
    Php,
    Domain,
    Settings,
    Database,
    Restart,
    Backup,
    Server,
    /// Packages that the server installed.
    Packages,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Change {
    pub kind: ChangeKind,
    /// "DB_PASSWORD was changed". Names, never a value.
    pub what: String,
    pub note: Option<String>,
    /// Who did it. `None` when nobody in Sokmo did.
    pub by: Option<String>,
    /// An AI agent did it over MCP.
    pub agent: bool,
    pub at: Timestamp,
    /// For a deploy: how many minutes every check passed between it and the first failed one.
    pub good_minutes: Option<i64>,
    pub deployment: Option<Uuid>,
    /// For a change on a server.
    pub server: Option<Uuid>,
}

/// The changes before a site went down, the nearest first.
#[derive(Debug, Serialize)]
pub struct WhatChanged {
    /// When the checks began to fail.
    pub since: Timestamp,
    pub hours: i64,
    pub changes: Vec<Change>,
    /// Older ones that are not in the list.
    pub more: usize,
    /// Its servers note what they install by themselves.
    pub sees_updates: bool,
}

impl WhatChanged {
    /// `None` for a site that is not down.
    pub async fn load(site: &Site) -> laravel::Result<Option<Self>> {
        if site.status != SiteStatus::Down {
            return Ok(None);
        }
        let since = SiteMonitor::query()
            .filter(SiteMonitor::site_id.eq(site.id))
            .value(SiteMonitor::failing_since)
            .await?
            .flatten();
        match since {
            Some(since) => Ok(Some(Self::before(site, since).await?)),
            None => Ok(None),
        }
    }

    pub async fn before(site: &Site, since: Timestamp) -> laravel::Result<Self> {
        let moves = SiteMove::query()
            .filter(SiteMove::site_id.eq(site.id) & SiteMove::state.eq(MoveState::Done))
            .filter(SiteMove::finished_at.gt(since.minus(HOURS.hours())))
            .order_by(SiteMove::id)
            .get()
            .await?;
        let servers = servers(site, &moves).await?;
        let mut changes = diary(site, &servers, since).await?;
        changes.extend(starts(&servers, since).await?);
        changes.extend(packages(&servers, since).await?);
        changes.retain(|change| {
            let Some(id) = change.server else { return true };
            let next = moves
                .iter()
                .find(|row| row.finished_at.is_some_and(|at| at > change.at));
            let host = next.map_or(Some(site.server_id), |row| row.from_server_id);
            servers.iter().any(|server| {
                server.public_id == id && (Some(server.id) == host || Some(server.id) == site.database_server_id)
            })
        });
        changes.sort_by_key(|change| std::cmp::Reverse(change.at));
        good_times(site, since, &mut changes).await?;
        let more = changes.len().saturating_sub(LISTED);
        changes.truncate(LISTED);
        Ok(Self {
            since,
            hours: HOURS,
            changes,
            more,
            sees_updates: servers.iter().all(server_changes::supported),
        })
    }

    /// The nearest change, when it was at most `minutes` before.
    pub fn nearest(&self, minutes: i64) -> Option<&Change> {
        self.changes
            .first()
            .filter(|change| change.at >= self.since.minus(minutes.minutes()))
    }
}

/// The names that the Diary has for a site: its main domain, now and before.
async fn names_of(site: &Site) -> laravel::Result<Vec<String>> {
    let mut domains = SiteDomainChange::query()
        .filter(SiteDomainChange::site_id.eq(site.id) & SiteDomainChange::state.eq(DomainChangeState::Done))
        .pluck(SiteDomainChange::from_domain)
        .await?;
    domains.push(site.domain.clone());
    Ok(domains)
}

/// The entries of the Diary about a site. Another site can have its former domain today, so the ID counts where an
/// entry has one. The older ones have only the name.
pub(super) async fn entries_of(site: &Site) -> laravel::Result<db::Condition> {
    let id = site.id.to_string();
    Ok(db::raw!("meta->>'site_id' = {id}")
        | (db::raw!("meta->>'site_id' IS NULL") & AuditLog::target.is_in(names_of(site).await?)))
}

/// A name alone counts from the server's creation, while no other server of the team has it.
fn entries_on(server: &Server) -> db::Condition {
    let id = server.id.to_string();
    let public = server.public_id.to_string();
    let other = Server::query()
        .filter(Server::team_id.eq(server.team_id) & Server::name.eq(&server.name) & Server::id.ne(server.id));
    let identified = db::raw!("COALESCE(meta->>'server_id', meta->>'server') IN ({id}, {public})");
    let no_id = db::raw!("meta->>'server_id' IS NULL AND meta->>'server' IS NULL");
    let named = AuditLog::target.eq(&server.name) & AuditLog::created_at.ge(server.created_at);
    identified | (no_id & named & !db::exists(other))
}

fn server_of(entry: &AuditLog, servers: &[Server]) -> Option<Uuid> {
    if !ON_THE_SERVER.contains(&entry.action.as_str()) {
        return None;
    }
    let key = entry.server_key()?;
    let server = servers.iter().find(|server| match key {
        ServerKey::Id(id) => server.id == id,
        ServerKey::PublicId(id) => server.public_id == id,
        ServerKey::Name => server.name == entry.target,
    })?;
    Some(server.public_id)
}

async fn diary(site: &Site, servers: &[Server], since: Timestamp) -> laravel::Result<Vec<Change>> {
    let of_the_site = entries_of(site).await?;
    let on_the_servers = db::any(servers.iter().map(entries_on));
    let mut entries = AuditLog::query()
        .filter(AuditLog::team_id.eq(site.team_id))
        .filter(
            (of_the_site & AuditLog::action.is_in(ON_THE_SITE))
                | (on_the_servers & AuditLog::action.is_in(ON_THE_SERVER)),
        )
        .filter(AuditLog::created_at.ge(since.minus(HOURS.hours())))
        .filter(AuditLog::created_at.le(since.plus(LATE_MINUTES.minutes())))
        .order_by(AuditLog::created_at.desc())
        .order_by(AuditLog::id.desc())
        .limit(READ)
        .get()
        .await?;
    entries.reverse();
    let deployments = deployments(site, &entries).await?;

    // What somebody asked for, until the entry that says how it ended.
    let mut asked = HashMap::new();
    let mut changes = Vec::new();
    for entry in &entries {
        let server = server_of(entry, servers);
        let key = (about(&entry.action), deployment_id(entry), server);
        if matches!(entry.result.as_str(), "queued" | "started") || entry.action == "set_env" {
            // The app may have restarted before the entry of an AI agent's own call was saved.
            if entry.created_at <= since || entry.action == "set_env" {
                asked.insert(key, entry);
            }
            continue;
        }
        let request = asked.remove(&key);
        let at = if entry.created_at <= since {
            entry.created_at
        } else if let Some(request) = request {
            request.created_at.min(since)
        } else {
            continue;
        };
        changes.extend(change(entry, request, at, since, &deployments).map(|change| Change { server, ..change }));
    }
    // Still at work when the checks began to fail.
    for ((_, _, server), entry) in asked.into_iter().filter(|(_, entry)| entry.created_at <= since) {
        changes.extend(under_way(entry, &deployments, server));
    }
    Ok(changes)
}

async fn servers(site: &Site, moves: &[SiteMove]) -> laravel::Result<Vec<Server>> {
    let ids: Vec<u64> = [Some(site.server_id), site.database_server_id]
        .into_iter()
        .flatten()
        .chain(moves.iter().filter_map(|row| row.from_server_id))
        .collect();
    Server::query()
        .filter(Server::team_id.eq(site.team_id) & Server::id.is_in(ids))
        .get()
        .await
}

/// What two entries of one change have in common.
fn about(action: &str) -> &str {
    match action {
        "set_env" => "env.update",
        "restart_daemon" => "daemon.restart",
        "backup.start" => "backup.finish",
        action => action,
    }
}

fn deployment_id(entry: &AuditLog) -> Option<u64> {
    entry.meta.as_ref()?.get("deployment_id")?.as_u64()
}

async fn deployments(site: &Site, entries: &[AuditLog]) -> laravel::Result<HashMap<u64, Deployment>> {
    let ids: Vec<u64> = entries.iter().filter_map(deployment_id).collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let found = Deployment::query()
        .filter(Deployment::site_id.eq(site.id) & Deployment::id.is_in(ids))
        .with(Deployment::release)
        .get()
        .await?;
    Ok(found
        .into_iter()
        .map(|deployment| (deployment.id, deployment))
        .collect())
}

fn text<'a>(entry: &'a AuditLog, key: &str) -> Option<&'a str> {
    entry.meta.as_ref()?.get(key)?.as_str()
}

fn change(
    entry: &AuditLog,
    request: Option<&AuditLog>,
    at: Timestamp,
    since: Timestamp,
    deployments: &HashMap<u64, Deployment>,
) -> Option<Change> {
    let deployment = deployment_id(entry).and_then(|id| deployments.get(&id));
    let (kind, what, note) = match entry.action.as_str() {
        "deploy" | "rollback" => went_live(entry, deployment?)?,
        "env.update" => environment(entry, request),
        // The rest leaves everything as it was when it fails.
        "daemon.restart" | "restart_daemon" => (ChangeKind::Restart, restarted(entry), None),
        _ if entry.result != "succeeded" => return None,
        "backup.finish" if at < since.minus(BACKUP_MINUTES.minutes()) => return None,
        _ => other(entry)?,
    };
    let late_installation = entry.action == "server.database_install"
        && entry.meta.as_ref().is_some_and(|meta| meta["confirmed_late"] == true);
    let who = request.filter(|_| !late_installation).unwrap_or(entry);
    Some(Change {
        kind,
        what,
        note,
        by: deployment
            .map(|deployment| deployment.actor.clone())
            .or_else(|| Some(who.actor_name.clone())),
        agent: who.actor_type == ActorType::Agent,
        at,
        good_minutes: None,
        deployment: deployment.map(|deployment| deployment.public_id),
        server: None,
    })
}

/// A deploy that failed before its release went live changed nothing for visitors.
fn went_live(entry: &AuditLog, deployment: &Deployment) -> Option<(ChangeKind, String, Option<String>)> {
    let sha = short_sha(&deployment.release.sha);
    let message = deployment.release.message.lines().next().unwrap_or_default().trim();
    let went = |what: String| {
        if message.is_empty() {
            what
        } else {
            format!("{what}: {message}")
        }
    };
    let back = deployment.status == DeploymentStatus::RolledBack || deployment.restored_healthy.is_some();
    match (entry.action.as_str(), entry.result.as_str()) {
        ("rollback", "succeeded") => Some((ChangeKind::Rollback, went(format!("The site went back to {sha}")), None)),
        ("deploy", "succeeded") => Some((ChangeKind::Deploy, went(format!("{sha} went live")), None)),
        _ if back => Some((
            ChangeKind::Deploy,
            went(format!("{sha} went live")),
            Some("It failed, and Sokmo put the release before it back.".to_owned()),
        )),
        _ => None,
    }
}

fn environment(entry: &AuditLog, request: Option<&AuditLog>) -> (ChangeKind, String, Option<String>) {
    let says = |key: &str| {
        let meta = entry.meta.as_ref();
        meta.is_some_and(|meta| meta[key] == true)
    };
    let removed = [Some(entry), request]
        .into_iter()
        .flatten()
        .any(|entry| entry.meta.as_ref().is_some_and(|meta| meta["removed"] == true));
    let keys: Vec<&str> = entry
        .meta
        .as_ref()
        .and_then(|meta| meta.get("keys")?.as_array())
        .map(|keys| keys.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let (names, many) = match keys.as_slice() {
        [] => (text(entry, "key").unwrap_or("The environment").to_owned(), false),
        [one] => ((*one).to_owned(), false),
        keys if keys.len() > NAMED_KEYS => {
            let rest = keys.len() - (NAMED_KEYS - 1);
            (
                format!("{} and {rest} more keys", keys[..NAMED_KEYS - 1].join(", ")),
                true,
            )
        }
        [first @ .., last] => (format!("{} and {last}", first.join(", ")), true),
    };
    let what = if removed { "removed" } else { "changed" };
    let health = entry
        .meta
        .as_ref()
        .and_then(|meta| meta.get("health")?.as_i64())
        .unwrap_or_default();
    let note = match (says("restarted"), entry.result == "failed") {
        (true, false) => "The app was restarted at once.".to_owned(),
        (true, true) if health > 0 => {
            format!("The app was restarted at once, and its health check answered {health}.")
        }
        (true, true) => "The app was restarted at once, and its health check got no answer.".to_owned(),
        (false, true) => "It did not reach the app.".to_owned(),
        (false, false) => "The app was not restarted after it.".to_owned(),
    };
    (
        ChangeKind::Environment,
        format!("{names} {} {what}", if many { "were" } else { "was" }),
        Some(note.to_owned()),
    )
}

fn restarted(entry: &AuditLog) -> String {
    let what = match text(entry, "daemon") {
        Some("web") => "The web process",
        Some("worker") => "The queue worker",
        Some("scheduler") => "The scheduler",
        _ => "The app",
    };
    if entry.result == "succeeded" {
        format!("{what} was restarted")
    } else {
        format!("{what} could not be restarted")
    }
}

fn other(entry: &AuditLog) -> Option<(ChangeKind, String, Option<String>)> {
    let (from, to) = (text(entry, "from"), text(entry, "to"));
    let moved = |what: &str| match (from, to) {
        (Some(from), Some(to)) => format!("{what} changed from {from} to {to}"),
        _ => format!("{what} changed"),
    };
    let domain = text(entry, "domain").unwrap_or("A domain");
    let target = &entry.target;
    let (kind, what) = match entry.action.as_str() {
        "site.php" => (ChangeKind::Php, moved("PHP")),
        "site.php_extensions" => (ChangeKind::Php, "The PHP extensions changed".to_owned()),
        "site.php_settings" => {
            let changed: Vec<&str> = entry
                .meta
                .as_ref()
                .and_then(|meta| meta.get("changed")?.as_array())
                .map(|list| list.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let mut note = changed.join(", ") + ".";
            if let Some(first) = note.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            let note = (!changed.is_empty()).then_some(note);
            return Some((ChangeKind::Php, "The PHP settings changed".to_owned(), note));
        }
        "site.database_password" => (ChangeKind::Database, "The database got a new password".to_owned()),
        "site.database_way" if to == Some("network") => (
            ChangeKind::Database,
            "The site reaches its database over the network again".to_owned(),
        ),
        "site.database_way" => (
            ChangeKind::Database,
            "The site reaches its database directly".to_owned(),
        ),
        "restore.switched" => (
            ChangeKind::Database,
            "The site changed to the restored database".to_owned(),
        ),
        "restore.returned" => (
            ChangeKind::Database,
            "The site went back to the database from before".to_owned(),
        ),
        "site.main_domain" => (ChangeKind::Domain, moved("The main domain")),
        "site.domain.add" => (ChangeKind::Domain, format!("{domain} was added")),
        "site.domain.remove" => (ChangeKind::Domain, format!("{domain} was removed")),
        "site.domain.update" => (ChangeKind::Domain, format!("{domain} was changed")),
        "site.health_path" => (ChangeKind::Settings, moved("The address of the health check")),
        "site.arrival" => (
            ChangeKind::Settings,
            format!("Visitors were set to arrive {}", to.unwrap_or("another way")),
        ),
        "site.protection" => (
            ChangeKind::Settings,
            match to {
                Some("on") => "Protection was turned on",
                Some("off") => "Protection was turned off",
                Some(_) => "Protection began to watch",
                None => "The protection changed",
            }
            .to_owned(),
        ),
        "site.protection.allow" | "site.protection.undo" => {
            (ChangeKind::Settings, "What the protection allows changed".to_owned())
        }
        "site.update" => (ChangeKind::Settings, "The settings of the site changed".to_owned()),
        "site.setup" => (ChangeKind::Settings, "The site was set up on its server".to_owned()),
        "backup.finish" => (ChangeKind::Backup, "The database was backed up".to_owned()),
        "agent.update" => (ChangeKind::Server, moved(&format!("The Sokmo agent on {target}"))),
        "server.agent" => (ChangeKind::Server, format!("The Sokmo agent was installed on {target}")),
        "server.provision" => (ChangeKind::Server, format!("{target} was set up")),
        "server.address" => (ChangeKind::Server, format!("The second address of {target} changed")),
        "server.postgres_restart" => (ChangeKind::Server, format!("PostgreSQL was restarted on {target}")),
        "server.database_restart" => (
            ChangeKind::Server,
            format!(
                "{} was restarted on {target}",
                text(entry, "program").unwrap_or("A database program")
            ),
        ),
        "server.restart_services" => (
            ChangeKind::Server,
            format!("Services were restarted on {target} after updates"),
        ),
        "server.database_install" => (
            ChangeKind::Server,
            format!(
                "{} {} was {} on {target}",
                text(entry, "program").unwrap_or_default(),
                text(entry, "version").unwrap_or_default(),
                // Another version than the one that was asked for: nobody knows who installed it.
                text(entry, "requested_version").map_or("installed", |_| "found")
            ),
        ),
        "server.php_remove" => (
            ChangeKind::Server,
            format!(
                "PHP {} was removed from {target}",
                text(entry, "version").unwrap_or_default()
            ),
        ),
        _ => return None,
    };
    Some((kind, what, None))
}

/// A change somebody asked for that had not ended when the checks began to fail.
fn under_way(entry: &AuditLog, deployments: &HashMap<u64, Deployment>, server: Option<Uuid>) -> Option<Change> {
    let deployment = deployment_id(entry).and_then(|id| deployments.get(&id));
    let (kind, what) = match entry.action.as_str() {
        "deploy" | "rollback" => {
            let sha = short_sha(&deployment?.release.sha);
            (ChangeKind::Deploy, format!("A deploy of {sha} began"))
        }
        "env.update" => (ChangeKind::Environment, "A change of the environment began".to_owned()),
        "site.php" | "site.php_settings" | "site.php_extensions" => {
            (ChangeKind::Php, "A change of PHP began".to_owned())
        }
        "site.main_domain" => (ChangeKind::Domain, "A change of the main domain began".to_owned()),
        "site.database_password" => (ChangeKind::Database, "A new database password was asked for".to_owned()),
        "site.setup" => (ChangeKind::Settings, "A set-up of the site began".to_owned()),
        "server.provision" => (ChangeKind::Server, format!("A set-up of {} began", entry.target)),
        "server.database_install" => (
            ChangeKind::Server,
            format!("A database installation on {} began", entry.target),
        ),
        _ => return None,
    };
    Some(Change {
        kind,
        what,
        note: None,
        by: Some(entry.actor_name.clone()),
        agent: entry.actor_type == ActorType::Agent,
        at: entry.created_at,
        good_minutes: None,
        deployment: deployment.map(|deployment| deployment.public_id),
        server,
    })
}

/// The servers that started again, from how long they say they run.
async fn starts(servers: &[Server], since: Timestamp) -> laravel::Result<Vec<Change>> {
    let mut starts = Vec::new();
    for server in servers {
        let last = ServerMetric::query()
            .filter(ServerMetric::server_id.eq(server.id) & ServerMetric::uptime_seconds.is_not_null())
            .order_by(ServerMetric::captured_at.desc())
            .first()
            .await?;
        let Some((metric, uptime)) = last.and_then(|metric| Some((metric.captured_at, metric.uptime_seconds?))) else {
            continue;
        };
        let started = metric.minus(uptime.seconds());
        // The checks fail while it is off, so it may be on again a little later.
        if started < since.minus(HOURS.hours()) || started > since.plus(LATE_MINUTES.minutes()) {
            continue;
        }
        starts.push(Change {
            kind: ChangeKind::Server,
            what: format!("{} was started again", server.name),
            note: Some("Seen from how long it has been running.".to_owned()),
            by: None,
            agent: false,
            at: started.min(since),
            good_minutes: None,
            deployment: None,
            server: Some(server.public_id),
        });
    }
    Ok(starts)
}

/// What the servers installed, as their agents noted it.
async fn packages(servers: &[Server], since: Timestamp) -> laravel::Result<Vec<Change>> {
    let rows = ServerChange::query()
        .filter(ServerChange::server_id.is_in(servers.iter().map(|server| server.id).collect::<Vec<_>>()))
        .filter(ServerChange::happened_at.ge(since.minus(HOURS.hours())))
        // The checks can fail while the packages are being unpacked.
        .filter(ServerChange::happened_at.le(since.plus(LATE_MINUTES.minutes())))
        .order_by(ServerChange::happened_at.desc())
        .limit(READ)
        .get()
        .await?;
    Ok(rows
        .into_iter()
        // An update of the agent that Sokmo made is in the diary.
        .filter(|row| row.automatic || row.programs.0.iter().any(|program| program.source != "sokmo-agent"))
        .filter_map(|row| {
            let server = servers.iter().find(|server| server.id == row.server_id)?;
            Some(Change {
                kind: ChangeKind::Packages,
                what: row.said_programs()?,
                note: Some(if row.automatic {
                    format!("{} installed it by itself.", server.name)
                } else {
                    format!("On {}.", server.name)
                }),
                by: None,
                agent: false,
                at: row.happened_at.min(since),
                good_minutes: None,
                deployment: None,
                server: Some(server.public_id),
            })
        })
        .collect())
}

/// Sokmo keeps the checks of one hour, so an older deploy says nothing about them.
async fn good_times(site: &Site, since: Timestamp, changes: &mut [Change]) -> laravel::Result<()> {
    if !changes.iter().any(|change| change.kind == ChangeKind::Deploy) {
        return Ok(());
    }
    let checks = HealthCheck::query()
        .filter(HealthCheck::site_id.eq(site.id) & HealthCheck::checked_at.lt(since))
        .order_by(HealthCheck::checked_at)
        .get()
        .await?;
    for change in changes.iter_mut().filter(|change| change.kind == ChangeKind::Deploy) {
        let minutes = since.duration_since(change.at).as_mins();
        let covered = checks.first().is_some_and(|first| first.checked_at <= change.at);
        let passed = checks
            .iter()
            .all(|check| check.checked_at < change.at || check.status_code == 200);
        if change.note.is_none() && minutes >= GOOD_MINUTES && covered && passed {
            change.good_minutes = Some(minutes);
        }
    }
    Ok(())
}
