//! What a server installed by itself or its restart, and which sites stopped answering then. The agent
//! writes the facts down, and they come with its answer about updates.
//!
//! The panel's own checks decide that a site is down. When that begins next to a change of its server,
//! the sites of that server share one message. It says "right after", never "because of".

use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde::Serialize;
use serde_json::json;
use sokmo_engine::agent;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::updates::UpdatesStatus;
use sokmo_engine::updates::changes::{self, CHANGES_AGENT, ProgramChange};

use super::database_answers;
use crate::models::{
    ActorType, AuditLog, HealthCheck, LostService, Server, ServerChange, ServerStatus, ServerUpdate, Site, SiteStatus,
    StoppedSite,
};
use crate::notifications::{
    NotificationSettings, SiteMonitor, Subject, notify, outage_failed, services_stopped, sites_stopped,
};
use crate::support::writes::once;

/// The Diary keeps its lines as long.
pub const KEPT_YEARS: i64 = 1;
/// The page lists this many.
const LISTED: u64 = 30;
/// It counts this many older ones, and then only says that there are more.
const COUNTED: u64 = 100;
/// A site alert waits this long after the first failed check for what the server says.
const HOLD_MINUTES: i64 = 4;
/// A site that begins to fail this soon after a change is near it.
const NEAR_MINUTES: i64 = 10;
/// The panel checks once a minute, so a site can seem to fail a little before the package was there.
const BEFORE_MINUTES: i64 = 2;
/// A restart ends the sites before it starts them.
const BEFORE_RESTART_MINUTES: i64 = 5;
/// A service that did not come back waits this long for the message about the sites.
const ALONE_MINUTES: i64 = 3;
/// Nobody wants to be woken by what is long over.
const NEWS_HOURS: i64 = 2;

/// Whether the server's agent notes changes.
pub fn supported(server: &Server) -> bool {
    server.ssh_user == agent::USER
        && server
            .agent_version
            .as_deref()
            .and_then(|version| agent::parse_version(&format!("sokmo-agent {version}")))
            .is_some_and(|version| version >= CHANGES_AGENT)
}

/// Text from a server.
fn short(text: &str, most: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(most).collect()
}

fn number(value: u32) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

/// Saves the records of an answer. One that the panel has already costs nothing.
pub async fn keep(server: &Server, status: &UpdatesStatus) -> laravel::Result<()> {
    let Some(found) = &status.changes else { return Ok(()) };
    let oldest = laravel::now().minus(KEPT_YEARS.years()).timestamp();
    let numbers: Vec<u64> = found.records.iter().map(|record| record.id).collect();
    if numbers.is_empty() {
        return Ok(());
    }
    let known = ServerChange::query()
        .filter(ServerChange::server_id.eq(server.id) & ServerChange::record.is_in(numbers))
        .get()
        .await?;
    // The agent keeps 20.
    for record in found.records.iter().take(20) {
        let row = known.iter().find(|row| row.record == record.id);
        let closed = record.closed(status.now);
        if row.is_some_and(|row| {
            row.checked_by_server == record.checked_at
                && row.unchecked == number(record.unchecked)
                && (row.logged_at.is_some() || !closed || !tells(record))
        }) {
            continue;
        }
        let time = |at: u64| {
            let age = status.age(at, 0).and_then(|age| i64::try_from(age).ok()).unwrap_or(0);
            laravel::now().minus(age.seconds()).timestamp()
        };
        if time(record.at) < oldest {
            continue;
        }
        save(server, record, (time(record.at), time(record.checked_at)), closed).await?;
    }
    Ok(())
}

/// A restart has its own place in what Sokmo knows, but the Diary has no other line for it.
fn tells(record: &changes::ServerChange) -> bool {
    record.restarted || !record.programs.is_empty()
}

async fn stopped_on(
    server: &Server,
    record: &changes::ServerChange,
) -> laravel::Result<(Vec<StoppedSite>, Vec<LostService>)> {
    let ids: Vec<u64> = record
        .stopped
        .iter()
        .copied()
        .chain(record.services.iter().filter_map(|service| service.site))
        .collect();
    let names: Vec<StoppedSite> = if ids.is_empty() {
        Vec::new()
    } else {
        // The IDs come from the server, so only its own sites may answer to them. The names alone, because a site
        // in a language that this version does not know has stopped all the same.
        let found: Vec<(i64, String)> = Site::query()
            .filter(Site::server_id.eq(server.id) & Site::id.is_in(ids))
            .order_by(Site::name)
            .select_column(Site::id)
            .add_select(["name"])
            .get()
            .await?;
        found
            .into_iter()
            .map(|(id, name)| StoppedSite {
                id: id.cast_unsigned(),
                name,
            })
            .collect()
    };
    let stopped: Vec<StoppedSite> = names
        .iter()
        .filter(|site| record.stopped.contains(&site.id))
        .cloned()
        .collect();
    let services: Vec<LostService> = record
        .services
        .iter()
        .map(|service| LostService {
            unit: short(&service.unit, 120),
            site: names.iter().find(|site| Some(site.id) == service.site).cloned(),
        })
        .collect();
    Ok((stopped, services))
}

async fn save(
    server: &Server,
    record: &changes::ServerChange,
    (happened_at, checked_at): (Timestamp, Timestamp),
    closed: bool,
) -> laravel::Result<()> {
    let (stopped, services) = stopped_on(server, record).await?;
    let programs: Vec<ProgramChange> = record
        .ranked()
        .into_iter()
        .map(|program| ProgramChange {
            source: short(&program.source, 80),
            from: short(&program.from, 80),
            to: short(&program.to, 80),
            packages: program.packages,
        })
        .collect();

    db::transaction(async |_| {
        let row = ServerChange::query()
            .filter(ServerChange::server_id.eq(server.id) & ServerChange::record.eq(record.id))
            .lock_for_update()
            .first()
            .await?;
        let mut row = match row {
            Some(mut row) => {
                // An older worker only sets `told_at`, and then the list has to be missing.
                let told = row.told_at.is_some().then(|| Json(row.told()));
                update!(row {
                    told_services: told,
                    happened_at,
                    checked_at,
                    checked_by_server: record.checked_at,
                    automatic: record.automatic,
                    programs: Json(programs),
                    more_programs: number(record.more_programs),
                    sites: number(record.sites),
                    unchecked: number(record.unchecked),
                    stopped: Json(stopped),
                    more_stopped: number(record.more_stopped),
                    services: Json(services),
                })
                .await?;
                row
            }
            None => {
                create!(ServerChange {
                    server_id: server.id,
                    record: record.id,
                    happened_at,
                    checked_at,
                    checked_by_server: record.checked_at,
                    restarted: record.restarted,
                    automatic: record.automatic,
                    programs: Json(programs),
                    more_programs: number(record.more_programs),
                    sites: number(record.sites),
                    unchecked: number(record.unchecked),
                    stopped: Json(stopped),
                    more_stopped: number(record.more_stopped),
                    services: Json(services),
                    told_services: None,
                    told_sites: Json(Vec::new()),
                })
                .await?
            }
        };
        // Nothing can join it any more, so its line stays true.
        if closed && row.logged_at.is_none() && tells(record) {
            create!(AuditLog {
                team_id: server.team_id,
                actor_type: ActorType::Sokmo,
                actor_name: "Sokmo",
                action: if row.restarted {
                    "server.restarted"
                } else {
                    "server.packages"
                },
                target: &server.name,
                result: "succeeded",
                meta: json!({
                    "server_id": server.id,
                    "installed": row.said_programs(),
                    "answered": row.said_sites(),
                }),
                created_at: row.happened_at,
            })
            .await?;
            update!(row {
                logged_at: laravel::now()
            })
            .await?;
        }
        Ok(())
    })
    .await
}

fn site_count(count: usize) -> String {
    let noun = if count == 1 { "site" } else { "sites" };
    format!("{count} {noun}")
}

impl ServerChange {
    /// "Nginx was updated from 1.30.1 to 1.30.2". `None` for a restart without packages.
    pub fn said_programs(&self) -> Option<String> {
        let first = self.programs.0.first()?;
        let (from, to) = first.versions();
        let rest = self.programs.0.len() - 1 + usize::try_from(self.more_programs).unwrap_or(0);
        let first = format!("{} was updated from {from} to {to}", first.name());
        Some(match rest {
            0 => first,
            1 => format!("{first}, with one other program"),
            rest => format!("{first}, with {rest} other programs"),
        })
    }

    pub(crate) fn unchecked_sites(&self) -> Option<String> {
        let count = usize::try_from(self.unchecked).ok()?;
        (count > 0).then(|| format!("The check right after it missed {}", site_count(count)))
    }

    /// "All 12 sites answered". `None` when there was no site to ask.
    pub fn said_sites(&self) -> Option<String> {
        let stopped = self.stopped_sites();
        // A site can be new since the agent counted.
        let sites = usize::try_from(self.sites).unwrap_or(0).max(stopped);
        let mut said = match (sites, stopped) {
            (0, 0) => None,
            (sites, 0) if self.unchecked > 0 => Some(format!("{} answered", site_count(sites))),
            (_, stopped) if self.unchecked > 0 => Some(format!("{} stopped answering", site_count(stopped))),
            (1, 0) => Some("Its site answered".to_owned()),
            (sites, 0) => Some(format!("All {sites} sites answered")),
            (1, _) => Some("Its site stopped answering".to_owned()),
            (sites, stopped) if sites == stopped => Some(format!("All {sites} sites stopped answering")),
            (sites, stopped) => Some(format!("{stopped} of {sites} sites stopped answering")),
        };
        if let Some(missed) = self.unchecked_sites() {
            said = Some(match said {
                Some(text) => format!("{text}. {missed}"),
                None => missed,
            });
        }
        if !self.services.0.is_empty() {
            let lost = match self.services.0.as_slice() {
                [one] => format!("{} did not come back", capital(&one.name())),
                many => format!("{} services did not come back", many.len()),
            };
            said = Some(said.map_or_else(|| lost.clone(), |said| format!("{said}. {lost}")));
        }
        said
    }

    pub fn stopped_sites(&self) -> usize {
        self.stopped_list().len() + usize::try_from(self.more_stopped).unwrap_or(0)
    }

    /// The sites that the agent or the panel's own checks found down after it.
    pub fn stopped_list(&self) -> Vec<&StoppedSite> {
        let agent = self.stopped.0.iter();
        let mut list: Vec<&StoppedSite> = agent.chain(&self.told_sites.0).collect();
        list.sort_by_key(|site| (&site.name, site.id));
        list.dedup_by_key(|site| site.id);
        list
    }

    /// The units that a message has named.
    fn told(&self) -> Vec<String> {
        match &self.told_services {
            Some(told) => told.0.clone(),
            None if self.told_at.is_some() => self.services.0.iter().map(|service| service.unit.clone()).collect(),
            None => Vec::new(),
        }
    }

    /// The services that no message has named yet.
    fn unheard(&self) -> Vec<&LostService> {
        let told = self.told();
        self.services
            .0
            .iter()
            .filter(|service| !told.contains(&service.unit))
            .collect()
    }

    /// Notes that a message names these services. The caller holds the row.
    async fn heard(&mut self, units: Vec<String>) -> laravel::Result<()> {
        let mut told = self.told();
        told.extend(units);
        update!(self {
            told_services: Json(told),
            told_at: laravel::now(),
        })
        .await?;
        Ok(())
    }

    /// Whether checks that began to fail at `since` began next to this change.
    fn near(&self, since: Timestamp) -> bool {
        let before = if self.restarted {
            BEFORE_RESTART_MINUTES
        } else {
            BEFORE_MINUTES
        };
        since >= self.happened_at.minus(before.minutes()) && since <= self.checked_at.plus(NEAR_MINUTES.minutes())
    }
}

/// The newest change that this database program did not come back from, when it stopped next to it.
pub async fn naming(server: &Server, kind: DatabaseKind, since: Timestamp) -> laravel::Result<Option<ServerChange>> {
    let rows = ServerChange::query()
        .filter(ServerChange::server_id.eq(server.id))
        .filter(ServerChange::checked_at.ge(since.minus(NEAR_MINUTES.minutes())))
        .filter(db::raw!("services <> '[]'::jsonb"))
        .order_by(ServerChange::happened_at.desc())
        .limit(10)
        .get()
        .await?;
    Ok(rows
        .into_iter()
        .find(|row| row.near(since) && row.services.0.iter().any(|service| service.is(kind))))
}

/// Notes that the team hears now that this change stopped the database program. `false` when a message
/// has named the program already. Call it in a transaction.
pub async fn told(change: &ServerChange, kind: DatabaseKind) -> laravel::Result<bool> {
    let Some(mut change) = ServerChange::query().lock_for_update().find(change.id).await? else {
        return Ok(true);
    };
    let of_kind = |services: Vec<&LostService>| -> Vec<String> {
        let units = services.into_iter().filter(|service| service.is(kind));
        units.map(|service| service.unit.clone()).collect()
    };
    let new = of_kind(change.unheard());
    if new.is_empty() {
        return Ok(of_kind(change.services.0.iter().collect()).is_empty());
    }
    change.heard(new).await?;
    Ok(true)
}

impl LostService {
    /// Whether it is this database program.
    pub fn is(&self, kind: DatabaseKind) -> bool {
        self.site.is_none()
            && match kind {
                DatabaseKind::Postgresql => self.unit.starts_with("postgresql@"),
                other => self.unit.strip_suffix(".service") == Some(other.key()),
            }
    }

    /// "Nginx", or "the queue worker of Shop".
    pub fn name(&self) -> String {
        let unit = self.unit.strip_suffix(".service").unwrap_or(&self.unit);
        match (&self.site, unit) {
            (Some(site), unit) if unit.contains("-worker@") => format!("the queue worker of {}", site.name),
            (Some(site), _) => format!("the web process of {}", site.name),
            (None, "nginx") => "Nginx".to_owned(),
            (None, "caddy") => "Caddy".to_owned(),
            (None, "pitu") => "Pitu".to_owned(),
            (None, "redis-server") => "Redis".to_owned(),
            (None, "valkey-server") => "Valkey".to_owned(),
            (None, "mysql") => "MySQL".to_owned(),
            (None, "mariadb") => "MariaDB".to_owned(),
            (None, unit) => match unit
                .strip_prefix("postgresql@")
                .and_then(|cluster| cluster.strip_suffix("-main"))
            {
                Some(version) => format!("PostgreSQL {version}"),
                None => unit.to_owned(),
            },
        }
    }
}

/// For the start of a sentence.
pub fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

/// What a site alert should do.
pub enum Near {
    /// The server has not said yet whether something changed.
    Wait,
    /// It shares one message with the others of this server.
    Change(Box<ServerChange>),
    /// It goes out by itself.
    Nothing,
}

/// The server that runs the site and the one that holds its database.
fn servers_of(site: &Site) -> Vec<u64> {
    [Some(site.server_id), site.database_server_id]
        .into_iter()
        .flatten()
        .collect()
}

/// Looks for a change next to the first failed check of `site`.
pub async fn near(site: &Site, failing_since: Timestamp) -> laravel::Result<Near> {
    let ids = servers_of(site);
    let rows = ServerChange::query()
        .filter(ServerChange::server_id.is_in(ids.clone()))
        .filter(ServerChange::checked_at.ge(failing_since.minus(NEAR_MINUTES.minutes())))
        .order_by(ServerChange::happened_at.desc())
        .order_by(ServerChange::id.desc())
        .limit(10)
        .get()
        .await?;
    if let Some(row) = rows.into_iter().find(|row| row.near(failing_since)) {
        return Ok(Near::Change(Box::new(row)));
    }
    // The panel was off when it happened, and its first check since then already failed.
    let named = ServerChange::query()
        .filter(ServerChange::server_id.is_in(ids.clone()))
        .filter(ServerChange::happened_at.ge(failing_since.minus(NEWS_HOURS.hours())))
        .filter(ServerChange::happened_at.le(failing_since))
        .order_by(ServerChange::happened_at.desc())
        .limit(10)
        .get()
        .await?
        .into_iter()
        .find(|row| row.stopped.0.iter().any(|stopped| stopped.id == site.id));
    if let Some(row) = named
        && HealthCheck::query()
            .filter(HealthCheck::site_id.eq(site.id) & HealthCheck::checked_at.ge(row.checked_at))
            .filter(HealthCheck::status_code.eq(200))
            .order_by(HealthCheck::checked_at)
            .value(HealthCheck::id)
            .await?
            .is_none()
    {
        return Ok(Near::Change(Box::new(row)));
    }

    if failing_since < laravel::now().minus(HOLD_MINUTES.minutes()).timestamp() {
        return Ok(Near::Nothing);
    }
    let servers = Server::query()
        .filter(Server::id.is_in(ids))
        .filter(Server::with_status(ServerStatus::Ready) & Server::metrics_failures.eq(0))
        .get()
        .await?;
    for server in servers.iter().filter(|server| supported(server)) {
        let answer = ServerUpdate::query()
            .filter(ServerUpdate::server_id.eq(server.id))
            .first()
            .await?;
        if answer.is_none_or(|answer| answer.answered_at < failing_since || checking(&answer.report.0)) {
            return Ok(Near::Wait);
        }
    }
    Ok(Near::Nothing)
}

fn checking(report: &serde_json::Value) -> bool {
    report["changes"]["checking"] == true
}

/// Whether a site of this server fails and nobody was told yet, so what the server says is news. A site
/// whose database program stopped has its reason.
pub async fn wanted(server: &Server) -> laravel::Result<bool> {
    if !supported(server) {
        return Ok(false);
    }
    let failing = SiteMonitor::query()
        .filter(SiteMonitor::consecutive_failures.gt(0) & SiteMonitor::down_since.is_null())
        .select_column(SiteMonitor::site_id);
    let sites = Site::for_work()
        .filter(Site::server_id.eq(server.id) | Site::database_server_id.eq(server.id))
        .filter(Site::id.is_in(failing))
        .get()
        .await?;
    Ok(!sites.is_empty() && database_answers::explained(&sites).await?.len() < sites.len())
}

/// Whether the last answer says that the server is still at work. Then it is asked again soon.
pub async fn at_work(server: &Server) -> laravel::Result<bool> {
    Ok(ServerUpdate::query()
        .filter(ServerUpdate::server_id.eq(server.id))
        .first()
        .await?
        .is_some_and(|answer| checking(&answer.report.0)))
}

/// Tells the team once about every site that began to fail next to this change. Each one is down from
/// now on, as with an alert of its own, so its return is news too. `false` when `asked` is not one of
/// them, so that its own alert goes out.
pub async fn tell_sites(change: &ServerChange, asked: &Site) -> laravel::Result<bool> {
    let threshold = NotificationSettings::current().down_after_checks.max(1);
    // All sites are checked in one round, and this may be the first of them.
    let failures = i32::try_from(threshold).unwrap_or(i32::MAX).saturating_sub(1).max(1);
    let id = i64::try_from(change.server_id)?;
    db::transaction(async |_| {
        // Before the sites, as a removal does. Two sites that come at once wait for each other here.
        db::query!("SELECT id FROM servers WHERE id = {id} FOR KEY SHARE")
            .statement()
            .await?;
        let Some(mut change) = ServerChange::query().lock_for_update().find(change.id).await? else {
            return Ok(false);
        };
        let server = Server::find_or_fail(change.server_id).await?;
        db::query!(
            "SELECT id FROM sites WHERE server_id = {id} OR database_server_id = {id} ORDER BY id FOR KEY SHARE"
        )
        .statement()
        .await?;
        let sites = Site::for_work()
            .filter(Site::server_id.eq(server.id) | Site::database_server_id.eq(server.id))
            .filter(Site::team_id.eq(server.team_id) & Site::status.eq(SiteStatus::Down))
            .order_by(Site::domain)
            .get()
            .await?;
        let monitors = SiteMonitor::query()
            .filter(SiteMonitor::site_id.is_in(sites.iter().map(|site| site.id).collect::<Vec<_>>()))
            .filter(SiteMonitor::down_since.is_null() & SiteMonitor::consecutive_failures.ge(failures))
            .get()
            .await?;
        // The message about a stopped database program names those that use it.
        let explained = database_answers::explained(&sites).await?;
        let mut down = Vec::new();
        for site in sites.iter().filter(|site| !explained.contains(&site.id)) {
            let Some((since, checked_at)) = monitors
                .iter()
                .find(|monitor| monitor.site_id == site.id)
                .and_then(|monitor| Some((monitor.failing_since?, monitor.last_check())))
            else {
                continue;
            };
            if !change.near(since) && !change.stopped.0.iter().any(|stopped| stopped.id == site.id) {
                continue;
            }
            let opened = update!(SiteMonitor::query()
                .filter(SiteMonitor::site_id.eq(site.id) & SiteMonitor::down_since.is_null())
                .filter(SiteMonitor::consecutive_failures.ge(failures)) {
                down_since: laravel::now(),
            })
            .await?;
            if opened == 1 {
                outage_failed(Subject::Site(site), since, checked_at).await?;
                // For the panel, a change that it slept through began with its own first check.
                down.push((site, if change.near(since) { since } else { change.happened_at }));
            }
        }
        if down.is_empty() {
            return Ok(false);
        }
        let mut told = change.told_sites.0.clone();
        for (site, _) in &down {
            if told.iter().all(|known| known.id != site.id) {
                told.push(StoppedSite {
                    id: site.id,
                    name: site.name.clone(),
                });
            }
        }
        update!(change { told_sites: Json(told) }).await?;
        // This message names them all.
        let services = change.unheard().iter().map(|service| service.unit.clone()).collect();
        change.heard(services).await?;
        Box::pin(notify(sites_stopped(&server, &change, &down))).await?;
        Ok(down.iter().any(|(site, _)| site.id == asked.id))
    })
    .await
}

/// Tells the team about services that did not come back while every site answers. A site that fails
/// brings them along in its own message, so this waits a moment for that. A service that stopped in a
/// later step, after a message, gets one more.
pub async fn tell() -> laravel::Result<()> {
    let now = laravel::now();
    let due = || {
        ServerChange::query()
            .filter(db::raw!("services <> '[]'::jsonb"))
            .filter(ServerChange::checked_at.ge(now.minus(NEWS_HOURS.hours()).timestamp()))
            .filter(ServerChange::checked_at.le(now.minus(ALONE_MINUTES.minutes()).timestamp()))
    };
    let waiting = due()
        .order_by(ServerChange::id)
        .with(ServerChange::server)
        .get()
        .await?;
    for found in waiting.iter().filter(|change| !change.unheard().is_empty()) {
        if wanted(&found.server).await? {
            continue;
        }
        // A database program that stopped has an alert of its own, which names its sites.
        let silent = database_answers::silent_on(found.server_id).await?;
        let of = |service: &LostService| silent.iter().find(|monitor| service.is(monitor.program()));
        let told = db::transaction(async |_| {
            // It can have grown, or another message has named them.
            let Some(mut change) = due().lock_for_update().find(found.id).await? else {
                return Ok(());
            };
            let new: Vec<LostService> = change.unheard().into_iter().cloned().collect();
            if new.iter().filter_map(of).any(|monitor| monitor.down_since.is_none()) {
                return Ok(());
            }
            change
                .heard(new.iter().map(|service| service.unit.clone()).collect())
                .await?;
            change.services = Json(new.into_iter().filter(|service| of(service).is_none()).collect());
            if !change.services.0.is_empty() {
                Box::pin(notify(services_stopped(&found.server, &change))).await?;
            }
            Ok(())
        })
        .await;
        if let Err(error) = told {
            tracing::error!(change_id = found.id, %error, "could not tell about services that did not come back");
        }
    }
    Ok(())
}

/// For the server page.
#[derive(Debug, Serialize)]
pub struct ServerInstalls {
    /// The first agent that notes them, when this server has an older one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_needed: Option<String>,
    /// The newest first.
    pub list: Vec<Installed>,
    /// Older ones that are not in the list. One above `COUNTED` stands for any number above it.
    pub more: u64,
}

#[derive(Debug, Serialize)]
pub struct Installed {
    pub id: u64,
    pub at: Timestamp,
    pub restarted: bool,
    pub automatic: bool,
    pub programs: Vec<InstalledProgram>,
    pub more_programs: i32,
    pub sites: i32,
    pub stopped: Vec<InstalledSite>,
    pub more_stopped: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unchecked: Option<i32>,
    /// The services that did not come back.
    pub services: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct InstalledProgram {
    pub name: String,
    pub from: String,
    pub to: String,
    pub packages: u32,
}

#[derive(Debug, Serialize)]
pub struct InstalledSite {
    pub name: String,
    /// Missing for a site that is gone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
}

impl ServerInstalls {
    pub async fn for_server(server: &Server) -> laravel::Result<Self> {
        let rows = newest(server.id, LISTED + 1).await?;
        let more = if rows.len() as u64 > LISTED {
            older(server.id).await?
        } else {
            0
        };
        let ids: Vec<u64> = rows
            .iter()
            .flat_map(|row| row.stopped_list().into_iter().map(|site| site.id))
            .collect();
        let sites: Vec<Site> = if ids.is_empty() {
            Vec::new()
        } else {
            Site::query()
                .filter(Site::server_id.eq(server.id) & Site::id.is_in(ids))
                .get()
                .await?
        };
        let (major, minor, patch) = CHANGES_AGENT;
        Ok(Self {
            agent_needed: (!supported(server)).then(|| format!("{major}.{minor}.{patch}")),
            more,
            list: rows
                .into_iter()
                .take(usize::try_from(LISTED)?)
                .map(|row| Installed {
                    id: row.id,
                    at: row.happened_at,
                    restarted: row.restarted,
                    automatic: row.automatic,
                    programs: row
                        .programs
                        .0
                        .iter()
                        .map(|program| {
                            let (from, to) = program.versions();
                            InstalledProgram {
                                name: program.name(),
                                from: from.to_owned(),
                                to: to.to_owned(),
                                packages: program.packages,
                            }
                        })
                        .collect(),
                    more_programs: row.more_programs,
                    sites: row.sites,
                    unchecked: (row.unchecked > 0).then_some(row.unchecked),
                    stopped: row
                        .stopped_list()
                        .into_iter()
                        .map(|stopped| InstalledSite {
                            name: stopped.name.clone(),
                            id: sites
                                .iter()
                                .find(|site| site.id == stopped.id)
                                .map(|site| site.public_id),
                        })
                        .collect(),
                    more_stopped: row.more_stopped,
                    services: row.services.0.iter().map(LostService::name).collect(),
                })
                .collect(),
        })
    }
}

/// In the order of an index and with an end, so the history of other servers is never read for it.
async fn older(server_id: u64) -> laravel::Result<u64> {
    let (server_id, listed, most) = (server_id as i64, LISTED as i64, COUNTED as i64 + 1);
    let counted = db::query!(
        "SELECT count(*) FROM (
            SELECT 1 FROM server_changes WHERE server_id = {server_id}
            ORDER BY happened_at DESC, id DESC OFFSET {listed} LIMIT {most}
         ) AS older"
    )
    .select_as::<i64>()
    .await?;
    Ok(counted.first().copied().unwrap_or_default().unsigned_abs())
}

pub async fn newest(server_id: u64, most: u64) -> laravel::Result<Vec<ServerChange>> {
    ServerChange::query()
        .filter(ServerChange::server_id.eq(server_id))
        .order_by(ServerChange::happened_at.desc())
        .order_by(ServerChange::id.desc())
        .limit(most)
        .get()
        .await
}

/// Asks this server again in a minute.
pub async fn ask_again(server: &Server) -> laravel::Result<()> {
    let soon = laravel::now()
        .with()
        .second(0)
        .subsec_nanosecond(0)
        .build()?
        .plus(1.minute())
        .timestamp();
    once(update!(Server::query()
        .filter(Server::id.eq(server.id) & Server::metrics_failures.eq(0))
        .filter(Server::next_metrics_at.gt(soon)) {
        next_metrics_at: soon,
    }))
    .await?;
    Ok(())
}
