//! How the backups of each site are doing, for every page and check that asks.

use std::net::{IpAddr, Ipv4Addr};

use laravel::crypt::Encrypted;
use laravel::db;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;
use sokmo_engine::database::DatabaseKind;

use crate::actions::backup_plans::MISSING_AFTER_DAYS;
use crate::actions::database_logins::OwnDatabase;
use crate::models::{
    AgentPhase, BackupEvery, BackupStatus, Provider, RestorePurpose, RestoreStatus, Runtime, Server, ServerRole,
    StopCause,
};

/// How a site's backups are doing, worst first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Coverage {
    /// They fail, there is no good one for two days, or the app uses another database.
    Problem,
    /// Nothing is planned.
    Unplanned,
    /// The first one is still to come.
    Pending,
    Good,
}

/// Whose sites to look at.
#[derive(Clone, Copy)]
pub enum Of<'a> {
    Team(u64),
    /// Those of a team with news about their backups since then, and the `late` ones.
    Changed {
        team_id: u64,
        since: Timestamp,
        late: &'a [Uuid],
    },
    Project(u64),
    /// Its sites. Of a server that only keeps databases: the sites that these belong to.
    Server(&'a Server),
    Upkeep(&'a Server),
    Site(u64),
}

/// A server that Sokmo still reaches as root.
#[derive(Clone, Debug, Serialize)]
pub struct OldServer {
    pub id: Uuid,
    pub name: String,
    /// The switch to the agent is on its way.
    pub switching: bool,
    #[serde(skip_serializing_if = "crate::models::AgentPhase::known")]
    pub agent_phase: Option<AgentPhase>,
}

impl OldServer {
    /// `server` holds the database, and may keep its sites from having backups.
    pub fn from_server(server: &Server) -> Option<Self> {
        (!server.on_agent()).then(|| Self {
            id: server.public_id,
            switching: server.switching_agent,
            agent_phase: server.agent_phase,
            name: server.name.clone(),
        })
    }
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum NightReason {
    /// Its place in the page's list, because many sites share one.
    Place(usize),
    Text(String),
}

/// One site and its backups.
#[derive(Serialize)]
pub struct SiteCoverage {
    pub runtime: Runtime,
    pub id: Uuid,
    pub name: String,
    pub domain: String,
    pub server_id: Uuid,
    pub server: String,
    pub project_id: Uuid,
    pub project: String,
    pub state: Coverage,
    pub every: BackupEvery,
    pub keep_days: Option<i16>,
    pub storage: Option<Uuid>,
    pub next_run_at: Option<Timestamp>,
    /// When the last good one began, which is how old its data is.
    pub last_good_at: Option<Timestamp>,
    /// The size of the last good one.
    pub bytes: Option<i64>,
    pub active: Option<BackupStatus>,
    /// The database's server, when it is not on the Sokmo agent: then no backup can run.
    pub needs_agent: Option<OldServer>,
    /// Why the last one failed, while there is a problem, or that the app uses another database.
    pub reason: Option<String>,
    /// The app uses another database than the one in the backups.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub other_database: bool,
    /// Why the last restore test failed, until one passes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test_failed: Option<String>,
    /// On the day its schedule was turned on: how far its first copy is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first: Option<FirstCopy>,
    /// When that was. The sites of one choice have the same moment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_since: Option<Timestamp>,
    /// The server that makes it: the one of the database.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_on: Option<CopyServer>,
    /// One letter for each of the last nights, only on the Backups page.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub nights: String,
    /// The place of a night, and why it has no copy.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub night_reasons: Vec<(usize, NightReason)>,
    #[serde(skip)]
    pub time_zone: Option<String>,
    #[serde(skip)]
    pub turned_on_at: Option<Timestamp>,
}

#[derive(Clone, Serialize)]
pub struct CopyServer {
    pub id: Uuid,
    pub name: String,
    pub provider: Provider,
}

/// How far the first copy of a site is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FirstCopy {
    Waiting,
    Copying,
    /// It is in storage, and its test comes, perhaps after that of an older one.
    Sent,
    Opening,
    /// It was restored, and every table was there.
    Opened,
    /// It could not be made, or somebody stopped it.
    Failed,
    /// It is in storage, but its test did not pass, or there will be none.
    Unopened,
}

impl FirstCopy {
    fn of(copy: BackupStatus, tested: bool, test: Option<RestoreStatus>, sent: bool) -> Self {
        match (copy, test) {
            (BackupStatus::Queued, _) => Self::Waiting,
            (BackupStatus::Running, _) => Self::Copying,
            (BackupStatus::Failed | BackupStatus::Stopped, _) => Self::Failed,
            _ if tested => Self::Opened,
            (_, Some(RestoreStatus::Queued | RestoreStatus::Restoring)) if sent => Self::Opening,
            (_, Some(RestoreStatus::Queued | RestoreStatus::Restoring)) => Self::Sent,
            _ => Self::Unopened,
        }
    }
}

/// For so long after it was turned on, a page shows the first copies.
const FIRST_HOURS: i64 = 24;

#[derive(Default, db::FromRow)]
pub struct TeamCount {
    /// Those that [`Of::Team`] has.
    pub covered: i64,
    pub others: i64,
    pub next_run_at: Option<Timestamp>,
    /// The plans of which a run can be late: site, how often and time zone.
    pub plans: db::Json<Vec<(Uuid, BackupEvery, String)>>,
}

#[derive(db::FromRow)]
struct CoverageRow {
    id: Uuid,
    name: String,
    domain: String,
    server_id: Uuid,
    server: String,
    project_id: Uuid,
    project: String,
    every: Option<BackupEvery>,
    keep_days: Option<i16>,
    storage: Option<Uuid>,
    next_run_at: Option<Timestamp>,
    time_zone: Option<String>,
    turned_on_at: Option<Timestamp>,
    failing_since: Option<Timestamp>,
    last_good_at: Option<Timestamp>,
    bytes: Option<i64>,
    active: Option<BackupStatus>,
    old_server_id: Option<Uuid>,
    old_server: Option<String>,
    old_server_switching: bool,
    old_agent_phase: Option<AgentPhase>,
    reason: Option<String>,
    test_failed: Option<String>,
    first_status: Option<BackupStatus>,
    first_tested: Option<bool>,
    first_test: Option<db::Json<serde_json::Value>>,
    first_test_sent: Option<bool>,
    keeper_id: Uuid,
    keeper: String,
    keeper_provider: Provider,
    environment: Option<Encrypted<String>>,
    runtime: Runtime,
    database_kind: String,
    database_name: String,
    database_here: bool,
    database_ip: IpAddr,
    database_private_ip: Option<IpAddr>,
}

impl CoverageRow {
    /// Only what `.env` in the panel says: the code of an app can hold another address.
    fn uses_another(&self) -> bool {
        let Some(environment) = &self.environment else {
            return false;
        };
        let own = OwnDatabase {
            kind: DatabaseKind::from_key(&self.database_kind).unwrap_or_default(),
            name: self.database_name.clone(),
            addresses: self
                .database_here
                .then_some(Ipv4Addr::LOCALHOST.into())
                .into_iter()
                .chain([self.database_ip])
                .chain(self.database_private_ip)
                .collect(),
        };
        own.is_used(environment, self.runtime) == Some(false)
    }
}

/// The sites with a backup that changed since then. A question of its own: PostgreSQL may keep one plan of a
/// question for any values, and inside the large one below that plan took a third of all backups for changed and
/// read the whole table. This one is so cheap with its values that it never gets such a plan.
async fn sites_with_news(team_id: u64, since: Timestamp) -> laravel::Result<String> {
    let team = i64::try_from(team_id)?;
    let ids: Vec<i64> = db::query!(
        "SELECT DISTINCT site_id FROM backups WHERE team_id = {team} AND updated_at >= {since} AND site_id IS NOT NULL"
    )
    .select_as()
    .await?;
    let ids: Vec<_> = ids.iter().map(ToString::to_string).collect();
    Ok(format!("{{{}}}", ids.join(",")))
}

impl SiteCoverage {
    /// The sites that have a database which Sokmo can back up.
    pub async fn load(of: Of<'_>) -> laravel::Result<Vec<Self>> {
        let (mut team, mut project, mut site) = (None, None, None);
        let (mut server, mut keeper, mut changed_since) = (None, None, None);
        let mut also = String::from("{}");
        let mut with_news = String::from("{}");
        let upkeep = matches!(of, Of::Upkeep(_));
        let runtimes = serde_json::to_value(Runtime::KNOWN)?;
        match of {
            Of::Team(id) => team = Some(i64::try_from(id)?),
            Of::Changed { team_id, since, late } => {
                team = Some(i64::try_from(team_id)?);
                changed_since = Some(since);
                let late: Vec<_> = late.iter().map(ToString::to_string).collect();
                also = format!("{{{}}}", late.join(","));
                with_news = sites_with_news(team_id, since).await?;
            }
            Of::Project(id) => project = Some(i64::try_from(id)?),
            Of::Server(of) | Of::Upkeep(of) if of.role == ServerRole::Database => keeper = Some(i64::try_from(of.id)?),
            Of::Server(of) | Of::Upkeep(of) => server = Some(i64::try_from(of.id)?),
            Of::Site(id) => site = Some(i64::try_from(id)?),
        }
        let agent = sokmo_engine::agent::USER;
        let first_day = laravel::now().minus(FIRST_HOURS.hours()).timestamp();
        let rows: Vec<CoverageRow> = db::query!(
            "SELECT sites.public_id AS id, sites.name, sites.domain, servers.public_id AS server_id,
                servers.name AS server,
                projects.public_id AS project_id, projects.name AS project, plans.every, plans.keep_days, storage.public_id AS storage, plans.next_run_at,
                plans.time_zone, plans.turned_on_at, plans.failing_since, good.started_at AS last_good_at, good.bytes,
                active.status AS active, old.public_id AS old_server_id, old.name AS old_server,
                COALESCE(old.switching_agent, false) AS old_server_switching, old.agent_phase AS old_agent_phase,
                CASE WHEN plans.failing_since IS NOT NULL THEN (
                    SELECT error FROM backups WHERE site_id = sites.id AND kind = 'database' AND status = 'failed'
                        AND storage_connection_id = plans.storage_connection_id
                        AND database_kind = sites.database_kind AND finished_at >= plans.failing_since
                    ORDER BY id DESC LIMIT 1
                ) END AS reason,
                CASE WHEN plans.test_failing_since IS NOT NULL AND plans.every <> 'off' THEN (
                    -- See `newest_of`.
                    SELECT error FROM backup_restores
                    WHERE site_id BETWEEN sites.id AND sites.id AND purpose <> 'keep' AND status = 'failed'
                    ORDER BY site_id DESC, id DESC LIMIT 1
                ) END AS test_failed,
                made.status AS first_status, made.tested AS first_tested, opened.names AS first_test,
                opened.sent AS first_test_sent, keeper.public_id AS keeper_id, keeper.name AS keeper,
                keeper.provider AS keeper_provider,
                sites.environment, sites.runtime, sites.database_kind,
                (SELECT name FROM site_databases WHERE site_id = sites.id ORDER BY id LIMIT 1) AS database_name,
                sites.database_server_id IS NULL AS database_here, keeper.ip_address AS database_ip,
                keeper.private_ip_address AS database_private_ip
             FROM sites
             JOIN servers ON servers.id = sites.server_id
             JOIN projects ON projects.id = sites.project_id
             JOIN servers keeper ON keeper.id = COALESCE(sites.database_server_id, sites.server_id)
             LEFT JOIN servers old ON old.id = keeper.id AND old.ssh_user <> {agent}
             LEFT JOIN backup_plans plans ON plans.site_id = sites.id
             LEFT JOIN storage_connections storage ON storage.id = plans.storage_connection_id
             LEFT JOIN backups active ON active.site_id = sites.id AND active.kind = 'database' AND active.status IN ('queued', 'running')
             LEFT JOIN LATERAL (
                SELECT started_at, bytes FROM backups WHERE site_id = sites.id AND kind = 'database' AND status = 'succeeded'
                ORDER BY started_at DESC, id DESC LIMIT 1
             ) good ON true
             LEFT JOIN LATERAL (
                SELECT id, status, restore_tested_at IS NOT NULL AS tested FROM backups
                WHERE site_id = sites.id AND first AND kind = 'database' ORDER BY id DESC LIMIT 1
             ) made ON plans.every <> 'off' AND plans.turned_on_at > {first_day}
             LEFT JOIN LATERAL (
                -- A site has one test at a time, so its own can wait for that of an older copy.
                SELECT jsonb_build_array(status, purpose, stopping) AS names,
                    job_id IS NOT NULL AND backup_id = made.id AS sent, updated_at FROM backup_restores
                WHERE site_id = sites.id AND purpose <> 'keep' AND (backup_id = made.id OR finished_at IS NULL)
                ORDER BY backup_id = made.id DESC NULLS LAST, id DESC LIMIT 1
             ) opened ON made.id IS NOT NULL
             WHERE sites.removing_at IS NULL AND (sites.team_id = {team} OR sites.project_id = {project} OR sites.id = {site}
                    OR sites.server_id = {server} OR (sites.database_server_id = {keeper} AND sites.database_network IS NOT NULL))
                AND (NOT {upkeep} OR jsonb_exists({runtimes}::jsonb, sites.runtime))
                AND ({changed_since}::timestamptz IS NULL
                    OR sites.updated_at >= {changed_since}::timestamptz OR plans.updated_at >= {changed_since}::timestamptz
                    OR sites.public_id = ANY({also}::uuid[])
                    OR sites.id = ANY({with_news}::bigint[])
                    -- One that began after that question.
                    OR active.updated_at >= {changed_since}::timestamptz
                    OR opened.updated_at >= {changed_since}::timestamptz)
                AND EXISTS (SELECT 1 FROM site_databases WHERE site_databases.site_id = sites.id)
             ORDER BY sites.name, sites.id"
        )
        .select_as()
        .await?;
        Ok(rows.into_iter().map(Self::from).collect())
    }

    /// What the Backups page needs of all sites of a team, in one look at each. A plan that was saved after
    /// `late` can have had a run since then.
    pub async fn count(team_id: u64, late: Timestamp) -> laravel::Result<TeamCount> {
        let team = i64::try_from(team_id)?;
        let now = laravel::now().timestamp();
        let runtimes = serde_json::to_value(Runtime::KNOWN)?;
        let counted = db::query!(
            // Materialized, or PostgreSQL looks for the database of a site once for each number.
            "WITH all_sites AS MATERIALIZED (
                SELECT sites.public_id, plans.every, plans.time_zone, plans.next_run_at, plans.updated_at,
                    jsonb_exists({runtimes}::jsonb, sites.runtime) AS known,
                    EXISTS (SELECT 1 FROM site_databases WHERE site_databases.site_id = sites.id) AS covered
                FROM sites LEFT JOIN backup_plans plans ON plans.site_id = sites.id
                WHERE sites.team_id = {team} AND sites.removing_at IS NULL
             )
             SELECT count(*) FILTER (WHERE covered) AS covered, count(*) FILTER (WHERE NOT covered) AS others,
                min(next_run_at) FILTER (WHERE covered AND known AND next_run_at > {now}) AS next_run_at,
                -- Such a plan still waits for the scheduler, or was saved with its next run after that.
                COALESCE(jsonb_agg(jsonb_build_array(public_id, every, time_zone))
                    FILTER (WHERE covered AND every <> 'off' AND (next_run_at <= {now} OR updated_at >= {late})), '[]') AS plans
             FROM all_sites"
        )
        .select_one_as()
        .await?;
        Ok(counted.unwrap_or_default())
    }
}

impl From<CoverageRow> for SiteCoverage {
    fn from(row: CoverageRow) -> Self {
        let every = row.every.unwrap_or(BackupEvery::Off);
        let other_database = row.runtime != Runtime::Unknown && row.uses_another();
        let first = row.first_status.and_then(|copy| {
            if copy == BackupStatus::Unknown {
                return None;
            }
            let test = row
                .first_test
                .map(|names| serde_json::from_value::<(RestoreStatus, RestorePurpose, Option<StopCause>)>(names.0))
                .transpose()
                .ok()?;
            Some(FirstCopy::of(
                copy,
                row.first_tested.unwrap_or_default(),
                test.map(|(status, _, _)| status),
                row.first_test_sent.unwrap_or_default(),
            ))
        });
        Self {
            state: if other_database {
                Coverage::Problem
            } else {
                Coverage::of(every, row.failing_since, row.turned_on_at, row.last_good_at)
            },
            runtime: row.runtime,
            id: row.id,
            name: row.name,
            domain: row.domain,
            server_id: row.server_id,
            server: row.server,
            project_id: row.project_id,
            project: row.project,
            every,
            keep_days: row.keep_days,
            storage: row.storage,
            // The scheduler leaves out a site whose language it does not know.
            next_run_at: row.next_run_at.filter(|_| row.runtime != Runtime::Unknown),
            last_good_at: row.last_good_at,
            bytes: row.bytes,
            needs_agent: row.old_server_id.zip(row.old_server).map(|(id, name)| OldServer {
                id,
                name,
                switching: row.old_server_switching,
                agent_phase: row.old_agent_phase,
            }),
            active: row.active,
            reason: if other_database {
                Some(another_database(&row.database_name))
            } else {
                row.reason
            },
            other_database,
            test_failed: row.test_failed,
            first,
            first_since: row.turned_on_at.filter(|_| first.is_some()),
            first_on: first.map(|_| CopyServer {
                id: row.keeper_id,
                name: row.keeper,
                provider: row.keeper_provider,
            }),
            nights: String::new(),
            night_reasons: Vec::new(),
            time_zone: row.time_zone,
            turned_on_at: row.turned_on_at,
        }
    }
}

fn another_database(own: &str) -> String {
    format!("The app uses another database. Sokmo backs up {own}, not that one.")
}

impl Coverage {
    /// The same rule as the "No good backup" alert.
    pub fn of(
        every: BackupEvery,
        failing_since: Option<Timestamp>,
        turned_on_at: Option<Timestamp>,
        last_good_at: Option<Timestamp>,
    ) -> Self {
        let long_ago = laravel::now().minus(MISSING_AFTER_DAYS.days()).timestamp();
        if every == BackupEvery::Off {
            Self::Unplanned
        } else if failing_since.is_some() || last_good_at.max(turned_on_at).is_none_or(|at| at <= long_ago) {
            Self::Problem
        } else if last_good_at.is_none() {
            Self::Pending
        } else {
            Self::Good
        }
    }
}
