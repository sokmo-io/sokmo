//! The Backups page: every backup of the team, also those of removed sites, and the backup key.

use laravel::db;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};
use sokmo_engine::database::DatabaseKind;

use super::backup_nights::{self, TeamNights};
use crate::actions::{backup_plans::MISSING_AFTER_DAYS, backups};
use crate::http::resources::BackupRow;
use crate::models::{
    Backup, BackupDefault, BackupEvery, BackupKey, BackupKeyPolicy, BackupPolicy, BackupStatus, Server, ServerRole,
    Site, StorageConnection, StorageOption, TeamRole, User, team_access,
};
use crate::services::public_http::Resolver;

/// What the page says about the key. The private half never leaves through here.
#[derive(Serialize)]
pub struct KeyState {
    pub public_key: String,
    pub downloaded_at: Option<laravel::time::Timestamp>,
}

impl KeyState {
    pub async fn of(team_id: u64) -> laravel::Result<Option<Self>> {
        let key = BackupKey::first_where(BackupKey::team_id.eq(team_id)).await?;
        Ok(key.map(|key| Self {
            public_key: key.public_key,
            downloaded_at: key.downloaded_at,
        }))
    }
}

#[laravel::query]
pub struct BackupsQuery {
    #[default]
    view: View,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum View {
    /// Every site with a database, and how its backups are doing.
    #[default]
    Sites,
    /// Every backup, newest first.
    History,
}

pub async fn index(
    Authenticated(user): Authenticated<User>,
    Query(query): Query<BackupsQuery>,
) -> laravel::Result<Page> {
    user.authorize(BackupPolicy::view_any, ()).await?;
    let team_id = user.current_team_id;

    // Each view loads only its own list: a team can have 400 sites.
    let (mut rows, mut newer_page, mut older_page) = (Vec::new(), None, None);
    let (mut sites, mut summary, mut without_database) = (Vec::new(), None, 0);
    let mut nights = TeamNights::default();
    match query.view {
        View::History => {
            let page = Backup::query()
                .filter(Backup::team_id.eq(team_id))
                .with((Backup::site, Backup::storage_connection))
                .order_by(Backup::id.desc())
                .cursor_paginate(50)
                .await?
                .with_query_string();
            (newer_page, older_page) = (page.previous_page_url(), page.next_page_url());
            rows = BackupRow::list(&page.into_items()).await?;
        }
        View::Sites => {
            sites = SiteCoverage::load(Of::Team(team_id)).await?;
            nights = backup_nights::of_team(team_id, &mut sites).await?;
            summary = Some(Summary::of(&sites, stored(team_id).await?));
            let all = Site::query()
                .filter(Site::team_id.eq(team_id) & Site::removing_at.is_null())
                .count()
                .await?;
            without_database = i64::try_from(all)? - i64::try_from(sites.len())?;
        }
    }
    let storage = plan_storage(team_id).await?;
    let new_sites = NewSites::of(team_id).await?;
    let backup_key = KeyState::of(team_id).await?;
    let can_download_key = user.can(BackupKeyPolicy::download, ()).await?;
    let can_plan = user.can(BackupPolicy::plan, ()).await?;
    let can_manage = team_access(&user, team_id, TeamRole::can_manage).await?.allowed();

    head::merge(Head::new().title("Backups"));

    Ok(inertia::render(
        "Backups/Index",
        props! {
            view => query.view,
            sites,
            nights,
            summary,
            new_sites,
            without_database,
            storage,
            backups => rows,
            newer_page,
            older_page,
            backup_key,
            can_download_key,
            can_plan,
            can_stop => can_plan,
            can_manage,
        },
    ))
}

/// The backups of one server, for its own page: the same list as on the Backups page. What belongs to the whole
/// team, such as the plan of new sites, stays there.
#[derive(Serialize)]
pub struct ServerBackups {
    sites: Vec<SiteCoverage>,
    nights: TeamNights,
    summary: Summary,
    without_database: i64,
    storage: Vec<StorageOption>,
    backup_key: Option<KeyState>,
    can_download_key: bool,
    can_plan: bool,
    can_manage: bool,
}

impl ServerBackups {
    pub async fn of(user: &User, server: &Server) -> laravel::Result<Self> {
        user.authorize(BackupPolicy::view_any, ()).await?;
        let mut sites = SiteCoverage::load(Of::Server(server)).await?;
        let nights = backup_nights::of_server(server, &mut sites).await?;
        let without_database = if server.role == ServerRole::Database {
            0
        } else {
            let all = Site::query()
                .filter(Site::server_id.eq(server.id) & Site::removing_at.is_null())
                .count()
                .await?;
            i64::try_from(all)? - i64::try_from(sites.len())?
        };
        Ok(Self {
            summary: Summary::of(&sites, None),
            sites,
            nights,
            without_database,
            storage: plan_storage(server.team_id).await?,
            backup_key: KeyState::of(server.team_id).await?,
            can_download_key: user.can(BackupKeyPolicy::download, ()).await?,
            can_plan: user.can(BackupPolicy::plan, ()).await?,
            can_manage: team_access(user, server.team_id, TeamRole::can_manage).await?.allowed(),
        })
    }
}

/// The team's connections. The first one is the best guess: what most plans use, or the last backup.
async fn plan_storage(team_id: u64) -> laravel::Result<Vec<StorageOption>> {
    let team = i64::try_from(team_id)?;
    let used: Vec<Uuid> = db::query!(
        "SELECT storage.public_id FROM storage_connections storage
         LEFT JOIN (
            SELECT storage_connection_id AS id, count(*) AS plans FROM backup_plans GROUP BY storage_connection_id
         ) AS planned ON planned.id = storage.id
         LEFT JOIN (
            SELECT storage_connection_id AS id FROM backups WHERE team_id = {team} ORDER BY id DESC LIMIT 1
         ) AS latest ON latest.id = storage.id
         WHERE storage.team_id = {team}
         ORDER BY COALESCE(planned.plans, 0) DESC, latest.id IS NULL, storage.name, storage.id"
    )
    .select_as()
    .await?;
    let mut storage = StorageConnection::options(team_id).await?;
    storage.sort_by_key(|option| used.iter().position(|id| *id == option.id).unwrap_or(usize::MAX));
    Ok(storage)
}

/// How a site's backups are doing, worst first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Coverage {
    /// They fail, or there is no good one for two days.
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
    Project(u64),
    /// Its sites. Of a server that only keeps databases: the sites that these belong to.
    Server(&'a Server),
    Site(u64),
}

/// A server that Sokmo still reaches as root.
#[derive(Clone, Debug, Serialize)]
pub struct OldServer {
    pub id: Uuid,
    pub name: String,
    /// The switch to the agent is on its way.
    pub switching: bool,
}

impl OldServer {
    /// `server` holds the database, and may keep its sites from having backups.
    pub fn from_server(server: &Server) -> Option<Self> {
        (!server.on_agent()).then(|| Self {
            id: server.public_id,
            switching: server.switching_agent,
            name: server.name.clone(),
        })
    }
}

/// The answer to "is everything backed up?".
#[derive(Serialize)]
pub struct Summary {
    pub sites: usize,
    /// How many have a good backup from the last 24 hours, whoever started it.
    pub fresh: usize,
    pub unplanned: usize,
    pub next_run_at: Option<Timestamp>,
    /// What all good backups take in storage. `None` where nobody counted.
    pub stored_bytes: Option<i64>,
}

impl Summary {
    pub fn of(sites: &[SiteCoverage], stored_bytes: impl Into<Option<i64>>) -> Self {
        let day_ago = laravel::now().minus(1.day()).timestamp();
        Self {
            sites: sites.len(),
            fresh: sites
                .iter()
                .filter(|site| site.last_good_at.is_some_and(|at| at > day_ago))
                .count(),
            unplanned: sites.iter().filter(|site| site.state == Coverage::Unplanned).count(),
            next_run_at: sites.iter().filter_map(|site| site.next_run_at).min(),
            stored_bytes: stored_bytes.into(),
        }
    }
}

async fn stored(team_id: u64) -> laravel::Result<i64> {
    let team = i64::try_from(team_id)?;
    let (bytes,): (i64,) = db::query!(
        "SELECT COALESCE(sum(bytes), 0)::bigint FROM backups
         WHERE storage_connection_id IN (SELECT id FROM storage_connections WHERE team_id = {team})
            AND status NOT IN ('failed', 'stopped') AND status = 'succeeded'"
    )
    .select_one_as()
    .await?
    .unwrap_or_default();
    Ok(bytes)
}

/// The plan that new sites get.
#[derive(Serialize)]
pub struct NewSites {
    every: BackupEvery,
    keep_days: i16,
    storage: Option<Uuid>,
}

impl NewSites {
    async fn of(team_id: u64) -> laravel::Result<Option<Self>> {
        let default = BackupDefault::query()
            .filter(BackupDefault::team_id.eq(team_id))
            .with(BackupDefault::storage_connection)
            .first()
            .await?;
        Ok(default.map(|default| Self {
            every: default.every,
            keep_days: default.keep_days,
            storage: default
                .storage_connection
                .as_ref()
                .map(|connection| connection.public_id),
        }))
    }
}

/// One site on the Backups page.
#[derive(Serialize)]
pub struct SiteCoverage {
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
    pub last_good_at: Option<Timestamp>,
    /// The size of the last good one.
    pub bytes: Option<i64>,
    pub active: Option<BackupStatus>,
    /// The database's server, when it is not on the Sokmo agent: then no backup can run.
    pub needs_agent: Option<OldServer>,
    /// Why the last one failed, while there is a problem.
    pub reason: Option<String>,
    /// Why the last restore test failed, until one passes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test_failed: Option<String>,
    /// One letter for each of the last nights, only on the Backups page.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub nights: String,
    /// The place of a night and of its reason in the page's list.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub night_reasons: Vec<(usize, usize)>,
    #[serde(skip)]
    pub time_zone: Option<String>,
    #[serde(skip)]
    pub turned_on_at: Option<Timestamp>,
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
    reason: Option<String>,
    test_failed: Option<String>,
}

impl SiteCoverage {
    /// The sites that have a database which Sokmo can back up.
    pub async fn load(of: Of<'_>) -> laravel::Result<Vec<Self>> {
        let (mut team, mut project, mut site) = (None, None, None);
        let (mut server, mut keeper) = (None, None);
        match of {
            Of::Team(id) => team = Some(i64::try_from(id)?),
            Of::Project(id) => project = Some(i64::try_from(id)?),
            Of::Server(of) if of.role == ServerRole::Database => keeper = Some(i64::try_from(of.id)?),
            Of::Server(of) => server = Some(i64::try_from(of.id)?),
            Of::Site(id) => site = Some(i64::try_from(id)?),
        }
        let agent = sokmo_engine::agent::USER;
        // Sokmo does not back up the others yet, so there is nothing to plan for them.
        let backed_up = DatabaseKind::Postgresql.key();
        let rows: Vec<CoverageRow> = db::query!(
            "SELECT sites.public_id AS id, sites.name, sites.domain, servers.public_id AS server_id,
                servers.name AS server,
                projects.public_id AS project_id, projects.name AS project, plans.every, plans.keep_days, storage.public_id AS storage, plans.next_run_at,
                plans.time_zone, plans.turned_on_at, plans.failing_since, good.finished_at AS last_good_at, good.bytes,
                active.status AS active, old.public_id AS old_server_id, old.name AS old_server,
                COALESCE(old.switching_agent, false) AS old_server_switching,
                CASE WHEN plans.failing_since IS NOT NULL THEN (
                    SELECT error FROM backups WHERE site_id = sites.id AND status = 'failed' ORDER BY id DESC LIMIT 1
                ) END AS reason,
                CASE WHEN plans.test_failing_since IS NOT NULL AND plans.every <> 'off' THEN (
                    SELECT error FROM backup_restores WHERE site_id = sites.id AND purpose <> 'keep' AND status = 'failed'
                    ORDER BY id DESC LIMIT 1
                ) END AS test_failed
             FROM sites
             JOIN servers ON servers.id = sites.server_id
             JOIN projects ON projects.id = sites.project_id
             LEFT JOIN servers old ON old.id = COALESCE(sites.database_server_id, sites.server_id) AND old.ssh_user <> {agent}
             LEFT JOIN backup_plans plans ON plans.site_id = sites.id
             LEFT JOIN storage_connections storage ON storage.id = plans.storage_connection_id
             LEFT JOIN backups active ON active.site_id = sites.id AND active.status IN ('queued', 'running')
             LEFT JOIN LATERAL (
                SELECT finished_at, bytes FROM backups WHERE site_id = sites.id AND status = 'succeeded'
                ORDER BY finished_at DESC, id DESC LIMIT 1
             ) good ON true
             WHERE sites.removing_at IS NULL AND (sites.team_id = {team} OR sites.project_id = {project} OR sites.id = {site}
                    OR sites.server_id = {server} OR (sites.database_server_id = {keeper} AND sites.database_network IS NOT NULL))
                AND EXISTS (SELECT 1 FROM site_databases WHERE site_databases.site_id = sites.id)
                AND sites.database_kind = {backed_up}
             ORDER BY sites.name, sites.id"
        )
        .select_as()
        .await?;
        Ok(rows.into_iter().map(Self::from).collect())
    }
}

impl From<CoverageRow> for SiteCoverage {
    fn from(row: CoverageRow) -> Self {
        let every = row.every.unwrap_or(BackupEvery::Off);
        Self {
            state: Coverage::of(every, row.failing_since, row.turned_on_at, row.last_good_at),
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
            next_run_at: row.next_run_at,
            last_good_at: row.last_good_at,
            bytes: row.bytes,
            needs_agent: row.old_server_id.zip(row.old_server).map(|(id, name)| OldServer {
                id,
                name,
                switching: row.old_server_switching,
            }),
            active: row.active,
            reason: row.reason,
            test_failed: row.test_failed,
            nights: String::new(),
            night_reasons: Vec::new(),
            time_zone: row.time_zone,
            turned_on_at: row.turned_on_at,
        }
    }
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

#[laravel::input]
#[validate(authorize(BackupPolicy::delete, route))]
pub struct RemoveBackup {
    /// Only forget it, for a bucket that cannot be reached any more.
    #[serde(default)]
    pub keep_file: bool,
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    mut backup: Backup,
    resolver: Inject<Resolver>,
    Valid(input): Valid<RemoveBackup>,
) -> laravel::Result<Redirect> {
    if backup.status.active() {
        invalid!(backup => "This backup is still on its way. Stop it first.");
    }
    if backup.being_restored().await? {
        invalid!(backup => "A restore is reading this backup. Delete it when that is done.");
    }
    backup.load(Backup::storage_connection).await?;
    match Box::pin(backups::remove(&user, &resolver, &backup, input.keep_file)).await? {
        Ok(()) if input.keep_file => inertia::flash(
            "success",
            format!("Removed the backup of {} from the list.", backup.domain),
        )?,
        Ok(()) => inertia::flash("success", format!("Deleted the backup of {}.", backup.domain))?,
        Err(error) => invalid!(backup => format!("{error} The backup is still there.")),
    }

    Ok(Redirect::back())
}
