//! The database programs of a server, for its Databases page: what each uses, what the server has for
//! them, and what can be added.

use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;
use sokmo_engine::database::{DatabaseKind, DatabaseProgram};
use sokmo_engine::database_programs::{DatabaseNeed, kept, need};
use sokmo_engine::php::iso;

use crate::actions::database_programs::{self, Offer};
use crate::http::resources::MetricsSnapshot;
use crate::models::{PhpLine, ProgramState, Server, ServerDatabase};

const MIB: u64 = 1024 * 1024;

#[derive(Serialize)]
pub struct ServerPrograms {
    programs: Vec<Program>,
    /// Nothing before the first reading of the server.
    memory: Option<ServerMemory>,
    /// Only for a person who may add it.
    offer: Option<Offer>,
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
    /// Ubuntu, and the sites when the server has them.
    kept: u64,
    sites: bool,
    programs: Vec<ProgramMemory>,
    /// What the offered program would add.
    offered: Option<ProgramMemory>,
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
        let report = database_programs::report(server.id).await?;
        // An old answer says nothing about now.
        let fresh = report.filter(|(_, at)| *at > laravel::now().minus(FRESH_MINUTES.minutes()).timestamp());
        let said = |kind| {
            let programs = fresh.as_ref().map(|(programs, _)| programs)?;
            programs.iter().find(|program| program.kind == kind)
        };
        let offer = if can_manage {
            Offer::of(server, added.as_ref()).await?
        } else {
            None
        };
        let memory = latest.and_then(|latest| {
            let total = mib(latest.mem_total_bytes?);
            let sites = server.role.can_create_site();
            // One that failed holds nothing that Sokmo knows of.
            let holding = programs.iter().filter(|program| program.state != ProgramState::Failed);
            let holding: Vec<_> = holding.map(|program| program.kind).collect();
            let held: Vec<_> = holding
                .iter()
                .map(|kind| held(said(*kind), *kind, need(*kind, total, holding.len() > 1, sites)))
                .collect();
            let used = latest.mem_used_bytes.map(mib);
            let databases: Option<u64> = held.iter().map(|program| program.now).sum();
            let others = used
                .zip(databases)
                .map(|(used, databases)| used.saturating_sub(databases));
            Some(ServerMemory {
                total,
                kept: kept(sites).max(others.unwrap_or_default()).min(total),
                sites,
                offered: offer.as_ref().map(|offer| {
                    let need = need(offer.kind(), total, !holding.is_empty(), sites);
                    ProgramMemory {
                        kind: offer.kind(),
                        now: Some(need.now),
                        most: need.most,
                    }
                }),
                programs: held,
            })
        });
        Ok(Self {
            memory,
            offer,
            programs: programs
                .into_iter()
                .map(|program| {
                    let said = said(program.kind);
                    Program {
                        kind: program.kind,
                        release: said.map(|said| said.version.clone()),
                        state: program.state,
                        running: said.map(|said| said.running),
                        connections: said.and_then(|said| said.connections),
                        max_connections: said.and_then(|said| said.max_connections),
                        until: program.kind.until(&program.version).map(iso),
                        version: program.version,
                    }
                })
                .collect(),
            installation: added
                .filter(|added| added.state != ProgramState::Ready)
                .map(|added| Installation {
                    kind: added.program(),
                    started_at: added.log.first().map_or(added.created_at, |line| line.at),
                    version: added.version,
                    state: added.state,
                    error: added.error,
                    log: added.log.0,
                    finished_at: added.finished_at,
                }),
        })
    }
}

/// The server is asked every five minutes. A missed answer or two is no reason to hide the last one.
const FRESH_MINUTES: i64 = 30;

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
