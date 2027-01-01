use std::collections::HashMap;
use std::net::IpAddr;

use laravel::db::Json;
use laravel::model::model;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sokmo_engine::database::{DatabaseKind, DatabaseProgram};
use sokmo_engine::database_programs::UnfinishedProgram;
use sokmo_engine::known::Known;

use crate::models::{PhpLine, Server};

/// MySQL or MariaDB on a server, from the moment somebody asks for it. The server's PostgreSQL has no
/// row: ask [`Server::programs`] for all of them.
#[model]
pub struct ServerDatabase {
    pub id: u64,
    pub server_id: u64,
    /// The key of a [`DatabaseKind`]. Read it with [`ServerDatabase::program`].
    pub kind: String,
    /// Such as `9.7`. Updates within it arrive on their own.
    pub version: String,
    #[default]
    pub state: ProgramState,
    /// Why it failed, or why the panel waits.
    pub error: Option<String>,
    /// Settings wait for a restart, as the agent said last.
    #[default]
    pub restart_pending: bool,
    /// Who asked for the job.
    pub actor: String,
    /// Who asked to try again, in case the server needs a new job.
    pub retry_actor: Option<String>,
    /// The job on the server. Saved before it is sent, so a lost connection never loses it. Without a
    /// `sent_at` it is the lost job of the try before this one, which is asked about first.
    pub job_id: Option<Uuid>,
    /// What happened, for the page: our own words, and between them what apt said on the server.
    #[default]
    pub log: Json<Vec<PhpLine>>,
    /// How many lines of the job's output are in `log` by now.
    pub output_seen: Option<i32>,
    pub sent_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ProgramState {
    Installing,
    Ready,
    Failed,
    /// The panel lost the server during the job, or right after a failure. The program can be there, also
    /// partly, so it stays the only choice until the server says what it has. Pages read "failed".
    Unclear,
    #[serde(other)]
    Unknown,
}

impl ProgramState {
    pub(crate) const UPDATE: &str = "Unknown database program state. Update Sokmo to continue.";
}

/// What each program of a server uses, from the agent's last answer.
#[model]
pub struct ServerDatabaseReport {
    pub id: u64,
    pub server_id: u64,
    pub programs: Json<Known<DatabaseProgram>>,
    /// The one that is only partly installed. The server takes no other before it is complete.
    pub unfinished: Option<Json<UnfinishedProgram>>,
    /// When the panel asked, by its own clock.
    pub answered_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A database program of a server, whichever place it is written down in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ServerProgram {
    pub kind: DatabaseKind,
    /// The version that a person chose, such as `18` or `9.7`.
    pub version: String,
    pub state: ProgramState,
    /// New settings wait for its restart.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub restart_pending: bool,
    /// Sites on other servers use these addresses, and it does not listen there until its restart.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unreachable_on: Vec<IpAddr>,
}

impl ServerDatabase {
    pub(crate) fn known_state() -> laravel::db::Condition {
        Self::state.is_in(
            ProgramState::VARIANTS
                .iter()
                .copied()
                .filter(|state| *state != ProgramState::Unknown),
        )
    }

    pub async fn on(server_id: u64) -> laravel::Result<Option<Self>> {
        Self::first_where(Self::server_id.eq(server_id)).await
    }

    pub fn program(&self) -> DatabaseKind {
        // The table takes no other word.
        DatabaseKind::from_key(&self.kind).unwrap_or(DatabaseKind::Mysql)
    }

    pub fn installing(&self) -> bool {
        self.state == ProgramState::Installing
    }

    /// The last try ended without the program, as far as the panel knows.
    pub fn failed(&self) -> bool {
        self.shown() == ProgramState::Failed
    }

    /// The state for a person.
    pub fn shown(&self) -> ProgramState {
        match self.state {
            ProgramState::Unclear => ProgramState::Failed,
            state => state,
        }
    }
}

impl Server {
    /// Every database program that this server has or is getting, PostgreSQL first.
    pub async fn programs(&self) -> laravel::Result<Vec<ServerProgram>> {
        let added = ServerDatabase::on(self.id).await?;
        Ok(self.programs_with(added.as_ref()))
    }

    /// Whether a site can have its database in this program here.
    pub async fn keeps(&self, kind: DatabaseKind) -> laravel::Result<bool> {
        let programs = self.programs().await?;
        Ok(programs
            .iter()
            .any(|program| program.kind == kind && program.state == ProgramState::Ready))
    }

    /// MySQL or MariaDB, when this server has it or is getting it. It takes memory from the sites.
    pub async fn second_program(&self) -> laravel::Result<Option<DatabaseKind>> {
        Ok(second(&self.programs().await?))
    }

    /// All programs of many servers, by the ID of the server.
    pub async fn programs_of(servers: &[Self]) -> laravel::Result<HashMap<u64, Vec<ServerProgram>>> {
        let ids: Vec<u64> = servers.iter().map(|server| server.id).collect();
        let added = ServerDatabase::query()
            .filter(ServerDatabase::server_id.is_in(ids))
            .get()
            .await?;
        let added: HashMap<u64, ServerDatabase> = added.into_iter().map(|one| (one.server_id, one)).collect();
        Ok(servers
            .iter()
            .map(|server| (server.id, server.programs_with(added.get(&server.id))))
            .collect())
    }

    /// The same when the row of this server is known.
    pub(crate) fn programs_with(&self, added: Option<&ServerDatabase>) -> Vec<ServerProgram> {
        let unreachable_on = |kind| {
            let all = self.database_unreachable.iter();
            all.filter(|(one, _)| *one == kind)
                .map(|(_, address)| *address)
                .collect()
        };
        let own = self
            .role
            .provisioning()
            .is_ok_and(|role| role.needs("postgresql"))
            .then(|| ServerProgram {
                kind: DatabaseKind::Postgresql,
                version: self.postgres_version.to_string(),
                state: ProgramState::Ready,
                restart_pending: self.postgres_restart_pending,
                unreachable_on: unreachable_on(DatabaseKind::Postgresql),
            });
        let added = added.map(|added| ServerProgram {
            kind: added.program(),
            version: added.version.clone(),
            state: added.shown(),
            restart_pending: added.state != ProgramState::Unknown && added.restart_pending,
            unreachable_on: if added.state == ProgramState::Unknown {
                Vec::new()
            } else {
                unreachable_on(added.program())
            },
        });
        own.into_iter().chain(added).collect()
    }
}

/// The one beside PostgreSQL. One that failed holds nothing.
pub fn second(programs: &[ServerProgram]) -> Option<DatabaseKind> {
    programs
        .iter()
        .find(|program| program.kind != DatabaseKind::Postgresql && program.state != ProgramState::Failed)
        .map(|program| program.kind)
}
