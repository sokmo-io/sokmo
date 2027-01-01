//! The database programs of a server, for its Databases page: what each uses, what the server has for
//! them, and what can be added. And the same in short for a new site, which chooses among many servers.

use std::collections::HashMap;

use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;
use sokmo_engine::database::{DatabaseKind, DatabaseProgram};
use sokmo_engine::database_programs::{DatabaseNeed, need};
use sokmo_engine::php::iso;
use sokmo_engine::php::room::database_reserve;

use crate::actions::database_answers;
use crate::actions::database_programs::{self, Bound, OFFERED, Offer, Refusals};
use crate::http::resources::MetricsSnapshot;
use crate::models::{
    PhpLine, ProgramState, Server, ServerDatabase, ServerDatabaseReport, ServerProgram, SetupStatus, Site, second,
};

const MIB: u64 = 1024 * 1024;

#[derive(Serialize)]
pub struct ServerPrograms {
    /// The agent can start one that stopped, and this person may ask for it.
    can_start: bool,
    programs: Vec<Program>,
    /// Nothing before the first reading of the server.
    memory: Option<ServerMemory>,
    /// What can be added. Only for a person who may do that.
    offers: Vec<Offer>,
    /// The last installation, unless it is over and worked.
    installation: Option<Installation>,
}

#[derive(Serialize)]
struct Program {
    kind: DatabaseKind,
    /// The one that somebody chose, such as `9.7`.
    version: String,
    /// The exact one, such as `9.7.4`.
    release: Option<String>,
    state: ProgramState,
    /// `null` when the server did not say.
    running: Option<bool>,
    connections: Option<u32>,
    max_connections: Option<u32>,
    /// The day of its last fixes, such as `2034-04-30`.
    until: Option<String>,
}

/// What stands in the memory of a server, in MB. The rest is free.
#[derive(Serialize)]
pub struct ServerMemory {
    total: u64,
    /// Ubuntu, sites and the panel together.
    kept: u64,
    /// The part of kept used by the panel, when measured.
    panel: Option<u64>,
    sites: bool,
    programs: Vec<ProgramMemory>,
    /// What each program that can be added would take. One server gets one of them.
    offered: Vec<ProgramMemory>,
}

#[derive(Serialize)]
struct ProgramMemory {
    kind: DatabaseKind,
    /// `null` when the server did not say.
    now: Option<u64>,
    /// With a full cache and many connections.
    most: u64,
}

#[derive(Serialize)]
struct Installation {
    kind: DatabaseKind,
    version: String,
    state: ProgramState,
    /// Why it failed, or why the panel waits.
    error: Option<String>,
    log: Vec<PhpLine>,
    started_at: Timestamp,
    finished_at: Option<Timestamp>,
}

impl ServerPrograms {
    pub async fn of(
        server: &Server,
        added: Option<ServerDatabase>,
        latest: Option<&MetricsSnapshot>,
        can_manage: bool,
    ) -> laravel::Result<Self> {
        let programs = server.programs_with(added.as_ref());
        let report = ServerDatabaseReport::first_where(ServerDatabaseReport::server_id.eq(server.id)).await?;
        let report = fresh(report.as_ref());
        let said = |kind| report.iter().find(|program| program.kind == kind);
        let asked = database_answers::supported(server);
        let stopped = database_answers::stopped_kinds(std::slice::from_ref(server)).await?;
        let stopped = stopped.get(&server.id).map_or(&[][..], Vec::as_slice);
        let mut used = Vec::new();
        for program in programs.iter().filter(|_| asked) {
            if database_programs::sites_in(server.id, program.kind).exists().await? {
                used.push(program.kind);
            }
        }
        let offers = if can_manage {
            Offer::all(server, added.as_ref()).await?
        } else {
            Vec::new()
        };
        let possible = || offers.iter().filter(|offer| offer.possible()).map(Offer::kind);
        let memory = latest.and_then(|latest| {
            Some(ServerMemory::of(
                server,
                &programs,
                report,
                (latest.mem_total_bytes?, latest.mem_used_bytes),
                possible(),
            ))
        });
        Ok(Self {
            can_start: asked && can_manage,
            memory,
            offers,
            programs: programs
                .into_iter()
                .map(|program| {
                    let said = said(program.kind);
                    Program {
                        kind: program.kind,
                        release: said.map(|said| said.version.clone()),
                        state: program.state,
                        // One that sites use is asked every minute, which is newer.
                        running: if program.state == ProgramState::Unknown {
                            None
                        } else if stopped.contains(&program.kind) {
                            Some(false)
                        } else {
                            said.map(|said| said.running || used.contains(&program.kind))
                        },
                        connections: said.and_then(|said| said.connections),
                        max_connections: said.and_then(|said| said.max_connections),
                        until: program.kind.until(&program.version).map(iso),
                        version: program.version,
                    }
                })
                .collect(),
            installation: added
                .filter(|added| added.state != ProgramState::Ready)
                .map(Installation::from),
        })
    }
}

impl ServerMemory {
    /// `total` and `used` are bytes of the same reading.
    fn of(
        server: &Server,
        programs: &[ServerProgram],
        report: &[DatabaseProgram],
        (total, used): (i64, Option<i64>),
        offered: impl Iterator<Item = DatabaseKind>,
    ) -> Self {
        let total = mib(total);
        let sites = server.role.can_create_site();
        // One that failed holds nothing that Sokmo knows of.
        let holding = programs.iter().filter(|program| program.state != ProgramState::Failed);
        let holding: Vec<_> = holding.map(|program| program.kind).collect();
        let held: Vec<_> = holding
            .iter()
            .map(|kind| {
                let said = report.iter().find(|program| program.kind == *kind);
                held(said, *kind, need(*kind, total, holding.len() > 1, sites))
            })
            .collect();
        let databases: Option<u64> = held.iter().map(|program| program.now).sum();
        let others = used
            .map(mib)
            .zip(databases)
            .map(|(used, databases)| used.saturating_sub(databases));
        let minimum = database_reserve(sites, server.runs_panel);
        let kept = minimum.max(others.unwrap_or_default()).min(total);
        let panel = report
            .iter()
            .find(|program| program.kind == DatabaseKind::Postgresql)
            .and_then(|program| program.panel_memory_bytes)
            .map(|bytes| bytes / MIB)
            .filter(|&mb| mb > 0 && mb <= kept);
        Self {
            total,
            kept,
            panel,
            sites,
            offered: offered
                .map(|kind| {
                    let need = need(kind, total, !holding.is_empty(), sites);
                    ProgramMemory {
                        kind,
                        now: Some(need.now),
                        most: need.most,
                    }
                })
                .collect(),
            programs: held,
        }
    }
}

/// What a server has for the database of a new site.
#[derive(Default, Serialize)]
pub struct DatabaseHost {
    programs: Vec<HostProgram>,
    /// Nothing before the first reading of the server.
    memory: Option<ServerMemory>,
    /// Why it cannot get a program that Sokmo adds, by the program.
    refusals: Refusals,
    /// The only program and version that it can get for now.
    #[serde(skip_serializing_if = "Option::is_none")]
    reserved: Option<Bound>,
}

#[derive(Serialize)]
struct HostProgram {
    kind: DatabaseKind,
    version: String,
    state: ProgramState,
    until: Option<String>,
    /// The first of the sites whose database is in it.
    sites: Vec<String>,
    /// How many there are in all.
    used_by: usize,
}

/// How many sites a program names.
const NAMED: usize = 3;

impl DatabaseHost {
    /// By the ID of the server. The newest metric of each has to be loaded.
    pub async fn of_all(
        servers: &[Server],
        programs: &HashMap<u64, Vec<ServerProgram>>,
    ) -> laravel::Result<HashMap<u64, Self>> {
        let ids: Vec<u64> = servers.iter().map(|server| server.id).collect();
        let mut refusals = database_programs::refusals(servers, programs).await?;
        let reports = ServerDatabaseReport::query()
            .filter(ServerDatabaseReport::server_id.is_in(&ids))
            .get()
            .await?;
        let own = Site::server_id.is_in(&ids) & Site::database.eq("local");
        let sites = Site::query()
            .filter(Site::database_server_id.is_in(&ids) | own)
            .filter(Site::removing_at.is_null())
            .order_by(Site::name)
            .get()
            .await?;
        let host = |server: &Server| {
            let programs = programs.get(&server.id).cloned().unwrap_or_default();
            let (refusals, reserved) = refusals.remove(&server.id).unwrap_or_default();
            let there = second(&programs).is_some();
            let report = reports.iter().find(|report| report.server_id == server.id);
            let reading = server.latest_metric.as_ref();
            let memory = reading.and_then(|reading| {
                let bytes = (reading.mem_total_bytes?, reading.mem_used_bytes);
                let possible = |kind: &DatabaseKind| !there && !refusals.contains_key(kind.key());
                let offered = OFFERED.into_iter().filter(possible);
                Some(ServerMemory::of(server, &programs, fresh(report), bytes, offered))
            });
            let programs = programs.into_iter().map(|program| {
                let here = |site: &&Site| {
                    site.database_server_id.unwrap_or(site.server_id) == server.id
                        && site.database_program() == program.kind
                };
                let names: Vec<&str> = sites.iter().filter(here).map(|site| site.name.as_str()).collect();
                HostProgram {
                    kind: program.kind,
                    until: program.kind.until(&program.version).map(iso),
                    version: program.version,
                    state: program.state,
                    used_by: names.len(),
                    sites: names.into_iter().take(NAMED).map(str::to_owned).collect(),
                }
            });
            let host = Self {
                programs: programs.collect(),
                memory,
                refusals,
                reserved,
            };
            (server.id, host)
        };
        Ok(servers.iter().map(host).collect())
    }
}

/// The installation that the setup of a new site waits for, or that it failed on.
#[derive(Serialize)]
pub struct SetupDatabase {
    server_id: laravel::str::Uuid,
    server_name: String,
    #[serde(flatten)]
    installation: Installation,
}

impl SetupDatabase {
    pub async fn load(site: &Site) -> laravel::Result<Option<Self>> {
        let waits = matches!(site.setup_status, SetupStatus::Pending | SetupStatus::Failed);
        if !site.uses_program() || site.database_program() == DatabaseKind::Postgresql {
            return Ok(None);
        }
        let server_id = site.database_server_id.unwrap_or(site.server_id);
        let added = ServerDatabase::on(server_id).await?;
        let Some(added) = added.filter(|added| added.program() == site.database_program()) else {
            return Ok(None);
        };
        if added.state == ProgramState::Ready || (!waits && added.state != ProgramState::Unknown) {
            return Ok(None);
        }
        let server = Server::find_or_fail(server_id).await?;
        Ok(Some(Self {
            server_id: server.public_id,
            server_name: server.name,
            installation: Installation::from(added),
        }))
    }
}

impl From<ServerDatabase> for Installation {
    fn from(added: ServerDatabase) -> Self {
        Self {
            kind: added.program(),
            started_at: added.log.first().map_or(added.created_at, |line| line.at),
            state: added.shown(),
            version: added.version,
            error: added.error,
            log: added.log.0,
            finished_at: added.finished_at,
        }
    }
}

/// The server is asked every five minutes. A missed answer or two is no reason to hide the last one.
const FRESH_MINUTES: i64 = 30;

/// What the server said last. An old answer says nothing about now.
fn fresh(report: Option<&ServerDatabaseReport>) -> &[DatabaseProgram] {
    let since = laravel::now().minus(FRESH_MINUTES.minutes()).timestamp();
    report
        .filter(|report| report.answered_at > since)
        .map_or(&[], |report| &report.programs.0)
}

fn held(said: Option<&DatabaseProgram>, kind: DatabaseKind, need: DatabaseNeed) -> ProgramMemory {
    let now = said.and_then(|said| said.memory_bytes).map(|bytes| bytes / MIB);
    let limit = said.and_then(|said| said.memory_limit_bytes).map(|bytes| bytes / MIB);
    let most = limit.unwrap_or(need.most);
    ProgramMemory {
        kind,
        now,
        most: most.max(now.unwrap_or_default()),
    }
}

fn mib(bytes: i64) -> u64 {
    u64::try_from(bytes).unwrap_or_default() / MIB
}
