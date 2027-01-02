//! What the page Tuning of a server shows.

use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde::Serialize;
use sokmo_engine::php::room::{PhpRoom, database_cache, panel_memory, postgres_connections, sites_memory_beside};

use crate::actions::php_settings::total_memory;
use crate::actions::site_redis;
use crate::actions::tuning::{self, Plan, Stay};
use crate::models::{
    Runtime, Server, ServerRole, ServerTuning, ServerTuningSite, Site, TunedState, TuningDirection, TuningState,
};

/// `ops/templates/site-php-web.service` gives it to each PHP site.
pub const PHP_CODE_CACHE: u64 = 256;

/// How long the page tells how a run ended.
const TOLD_DAYS: i64 = 7;

#[derive(Serialize)]
pub struct TuningReport {
    /// The sites that "Use the plan" changes.
    pub plan: Vec<TuningSite>,
    /// The sites that keep their address, and why.
    pub stay: Vec<StayingSite>,
    /// How many come over the socket already.
    pub direct: usize,
    /// The sites that "Go back" changes.
    pub back: Vec<TuningSite>,
    /// A run changed these as well, and somebody else after it. They stay as they are.
    pub changed_since: Vec<String>,
    /// The last run, while it still says something.
    pub run: Option<RunRow>,
    /// Why nothing can change on this server.
    pub problem: Option<String>,
    pub postgres: bool,
    pub memory: Option<MemoryParts>,
    pub values: TunedValues,
}

#[derive(Serialize)]
pub struct TuningSite {
    pub id: Uuid,
    pub name: String,
    pub runtime: Runtime,
}

#[derive(Serialize)]
pub struct StayingSite {
    pub name: String,
    pub why: Stay,
}

#[derive(Serialize)]
pub struct RunRow {
    pub direction: TuningDirection,
    pub state: TuningState,
    /// Why it ended early, or why it waits.
    pub error: Option<String>,
    pub actor: String,
    pub unfinished: bool,
    pub at: Timestamp,
    pub sites: Vec<RunSite>,
}

#[derive(Serialize)]
pub struct RunSite {
    pub name: String,
    pub state: TunedState,
    pub reason: Option<String>,
}

/// The memory of the server in MiB, and who may use how much of it.
#[derive(Serialize)]
pub struct MemoryParts {
    pub total: u64,
    pub system: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel: Option<u64>,
    pub databases: u64,
    /// MySQL or MariaDB stands beside PostgreSQL.
    pub two: bool,
    pub sites: u64,
}

/// What Sokmo set for this server by its size. A value that is not known is left out.
#[derive(Default, Serialize)]
pub struct TunedValues {
    pub database_memory: Option<u64>,
    pub connections: Option<u64>,
    pub php_processes: Option<u8>,
    pub php_code_cache: Option<u64>,
}

impl From<&Site> for TuningSite {
    fn from(site: &Site) -> Self {
        Self {
            id: site.public_id,
            name: site.name.clone(),
            runtime: site.runtime,
        }
    }
}

impl TuningReport {
    pub async fn of(server: &Server) -> laravel::Result<Self> {
        let plan = Box::pin(Plan::of(server)).await?;
        let postgres = server.role == ServerRole::AppDatabase;
        let (memory, values) = Box::pin(sizes(server)).await?;
        let rows = |sites: &[Site]| sites.iter().map(TuningSite::from).collect();
        Ok(Self {
            plan: rows(&plan.certain),
            back: rows(&plan.back),
            stay: plan
                .stay
                .into_iter()
                .map(|(site, why)| StayingSite { name: site.name, why })
                .collect(),
            direct: plan.direct.len(),
            changed_since: plan.changed_since.into_iter().map(|site| site.name).collect(),
            run: RunRow::latest(server.id).await?,
            problem: tuning::refusal_now(server).await?,
            postgres,
            memory,
            values,
        })
    }
}

impl RunRow {
    async fn latest(server_id: u64) -> laravel::Result<Option<Self>> {
        let Some(run) = ServerTuning::latest(server_id).await? else {
            return Ok(None);
        };
        if run.finished_at.is_some_and(|at| at.plus(TOLD_DAYS.days()).is_past()) {
            return Ok(None);
        }
        let sites = ServerTuningSite::query()
            .filter(ServerTuningSite::tuning_id.eq(run.id))
            .order_by(ServerTuningSite::id)
            .get()
            .await?;
        Ok(Some(Self {
            direction: run.direction,
            state: run.state,
            error: run.error,
            actor: run.actor,
            unfinished: run.finished_at.is_none(),
            at: run.finished_at.unwrap_or(run.created_at),
            sites: sites
                .into_iter()
                .map(|site| RunSite {
                    name: site.name,
                    state: site.state,
                    reason: site.reason,
                })
                .collect(),
        }))
    }
}

/// What the agent sets for a server of this size. Without the agent, or when it could not set everything,
/// nobody knows what applies. While PostgreSQL waits for its restart, its own values are not in use.
async fn sizes(server: &Server) -> laravel::Result<(Option<MemoryParts>, TunedValues)> {
    if !server.on_agent() || server.tuning_error.is_some() || !server.role.can_create_site() {
        return Ok((None, TunedValues::default()));
    }
    let Some(total) = total_memory(server).await? else {
        return Ok((None, TunedValues::default()));
    };
    let (other, redis) = laravel::task::try_join!(server.second_program(), site_redis::kept_free(server.id))?;
    let postgres = server.role == ServerRole::AppDatabase && !server.postgres_restart_pending;
    let php_sites: Vec<Site> = Site::query()
        .filter(Site::server_id.eq(server.id) & Site::runtime.eq(Runtime::Php))
        .get()
        .await?;
    // The rule counts for a site without a number of its own.
    let ruled = php_sites.iter().any(|site| site.chosen_php().processes.is_none());
    let (_, sites) = sites_memory_beside(total, other, server.runs_panel);
    let panel = panel_memory(server.runs_panel).min(total.saturating_sub(sites));
    // With 1 GB the parts do not all fit. The cache of the database is fixed, so the system gets what is left.
    let cache = if postgres {
        database_cache(total, other.is_some())
    } else {
        0
    };
    let system = SYSTEM.min(total.saturating_sub(sites + panel + cache));
    let memory = postgres.then(|| MemoryParts {
        total,
        system,
        panel: server.runs_panel.then_some(panel),
        databases: total.saturating_sub(sites + system + panel),
        two: other.is_some(),
        sites,
    });
    let values = TunedValues {
        database_memory: postgres.then(|| database_cache(total, other.is_some())),
        connections: postgres.then(|| postgres_connections(total)),
        php_processes: ruled.then(|| {
            PhpRoom::beside_redis(total, other, redis, server.runs_panel)
                .pool(php_sites.len() as u64)
                .processes
        }),
        php_code_cache: (!php_sites.is_empty()).then_some(PHP_CODE_CACHE),
    };
    Ok((memory, values))
}

/// What the system always keeps, see [`sites_memory_beside`].
const SYSTEM: u64 = 384;
