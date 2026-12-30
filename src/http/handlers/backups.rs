//! The Backups page: every backup of the team, also those of removed sites, and the backup key.

use laravel::db;
use laravel::head::{self, Head};
use laravel::inertia::{self, IntoProp, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};

use super::backup_nights::{self, TeamNights};
use super::panel_copies::PanelCopyState;
use crate::actions::backup_coverage::{Coverage, Of, SiteCoverage};
use crate::actions::backups::{self, Removal};
use crate::http::changes::Changes;
use crate::http::resources::BackupRow;
use crate::models::{
    AuditLog, Backup, BackupDefault, BackupEvery, BackupKey, BackupKeyPolicy, BackupPolicy, BackupStatus, Server,
    ServerRole, Site, StorageConnection, StorageOption, TeamRole, User, newest_of, team_access,
};
use crate::services::public_http::Resolver;

/// The time zone of the nights that an open page shows.
const ZONE_HEADER: &str = "x-sokmo-zone";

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
    request: Request,
) -> laravel::Result<Page> {
    user.authorize(BackupPolicy::view_any, ()).await?;
    let team_id = user.current_team_id;
    let mut changes = Changes::asked_by(&request);
    let zone = request.header(ZONE_HEADER).unwrap_or_default();
    if let Some(since) = changes.since()
        && (backup_nights::day_began(zone, since) || deleted_since(team_id, since).await?)
    {
        changes = changes.whole();
    }

    // Each view loads only its own list: a team can have 400 sites.
    let (mut rows, mut newer_page, mut older_page) = (Vec::new(), None, None);
    let (mut sites, mut sites_total, mut without_database) = (Vec::new(), 0, 0);
    let mut summary = None::<Summary>.into_prop();
    // A page that asks for what changed keeps the calendar it has.
    let mut nights = (!changes.is_partial()).then(TeamNights::default);
    match query.view {
        View::History => {
            let page = newest_of(Backup::query(), Backup::team_id, team_id)
                .with((Backup::site, Backup::storage_connection))
                .cursor_paginate(50)
                .await?
                .with_query_string();
            (newer_page, older_page) = (page.previous_page_url(), page.next_page_url());
            rows = BackupRow::list(&page.into_items()).await?;
        }
        View::Sites => {
            if let Some(since) = changes.since() {
                let team = SiteCoverage::count(team_id, backup_nights::late_since(since)).await?;
                (sites_total, without_database) = (team.covered, team.others);
                let late = backup_nights::late_after(&team.plans.0, since)?;
                let changed = Of::Changed {
                    team_id,
                    since,
                    late: &late,
                };
                sites = SiteCoverage::load(changed).await?;
                backup_nights::of_changed(team_id, zone, &mut sites).await?;
                let stored_bytes = if ended_since(team_id, since).await? {
                    Some(stored(team_id).await?)
                } else {
                    None
                };
                summary = SummaryNews {
                    next_run_at: team.next_run_at,
                    stored_bytes,
                }
                .into_prop()
                .merge();
            } else {
                sites = SiteCoverage::load(Of::Team(team_id)).await?;
                nights = Some(backup_nights::of_team(team_id, &mut sites).await?);
                sites_total = i64::try_from(sites.len())?;
                summary = Some(Summary::of(&sites, stored(team_id).await?)).into_prop();
                let all = Site::query()
                    .filter(Site::team_id.eq(team_id) & Site::removing_at.is_null())
                    .count()
                    .await?;
                without_database = i64::try_from(all)? - sites_total;
            }
        }
    }
    let storage = plan_storage(team_id).await?;
    let new_sites = NewSites::of(team_id).await?;
    let backup_key = KeyState::of(team_id).await?;
    let panel_copy = PanelCopyState::of(&user).await?;
    let can_download_key = user.can(BackupKeyPolicy::download, ()).await?;
    let can_plan = user.can(BackupPolicy::plan, ()).await?;
    let can_manage = team_access(&user, team_id, TeamRole::can_manage).await?.allowed();

    head::merge(Head::new().title("Backups"));

    Ok(inertia::render(
        "Backups/Index",
        props! {
            view => query.view,
            sites => changes.prop(sites),
            sites_total,
            read_at => changes.read_at,
            if let Some(nights) = nights {
                nights,
            }
            summary => summary,
            new_sites,
            without_database,
            storage,
            backups => rows,
            newer_page,
            older_page,
            backup_key,
            panel_copy,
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
            -- See `newest_of`.
            SELECT storage_connection_id AS id FROM backups WHERE backups.team_id BETWEEN {team} AND {team}
            ORDER BY backups.team_id DESC, backups.id DESC LIMIT 1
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
        let now = laravel::now();
        let day_ago = now.minus(1.day()).timestamp();
        Self {
            sites: sites.len(),
            fresh: sites
                .iter()
                .filter(|site| !site.other_database && site.last_good_at.is_some_and(|at| at > day_ago))
                .count(),
            unplanned: sites.iter().filter(|site| site.state == Coverage::Unplanned).count(),
            next_run_at: sites
                .iter()
                .filter_map(|site| site.next_run_at)
                .filter(|at| *at > now.timestamp())
                .min(),
            stored_bytes: stored_bytes.into(),
        }
    }
}

/// What an open page needs of [`Summary`] when only some sites changed.
#[derive(Serialize)]
struct SummaryNews {
    next_run_at: Option<Timestamp>,
    /// Left out while no backup ended: to add them up reads every backup.
    #[serde(skip_serializing_if = "Option::is_none")]
    stored_bytes: Option<i64>,
}

/// A row that a person deleted cannot say that it changed, but the Diary has it. The clean-up of old copies
/// marks each row before it goes.
async fn deleted_since(team_id: u64, since: Timestamp) -> laravel::Result<bool> {
    let newest = AuditLog::query()
        .filter(AuditLog::team_id.eq(team_id) & AuditLog::created_at.ge(since))
        .filter(AuditLog::action.eq("backup.delete"))
        // The order keeps PostgreSQL on the index by time, and off the whole Diary.
        .order_by(AuditLog::created_at.desc())
        .value(AuditLog::id)
        .await?;
    Ok(newest.is_some())
}

async fn ended_since(team_id: u64, since: Timestamp) -> laravel::Result<bool> {
    // The first one by time, not `exists`: for that PostgreSQL may come to read the table until it meets one, and
    // most of the time there is none.
    let ended = Backup::query()
        .filter(Backup::team_id.eq(team_id) & Backup::updated_at.ge(since))
        .filter(Backup::status.is_not_in([BackupStatus::Queued, BackupStatus::Running]))
        .order_by(Backup::updated_at)
        .value(Backup::id)
        .await?;
    Ok(ended.is_some())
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

#[laravel::input]
#[validate(authorize(BackupPolicy::delete, route))]
pub struct RemoveBackup {
    /// Only forget it, for a bucket that cannot be reached any more.
    #[serde(default)]
    pub keep_file: bool,
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    backup: Backup,
    resolver: Inject<Resolver>,
    Valid(input): Valid<RemoveBackup>,
) -> laravel::Result<Redirect> {
    match Box::pin(backups::remove(&user, &resolver, &backup, input.keep_file)).await? {
        Ok(_) if input.keep_file => inertia::flash(
            "success",
            format!("Removed the backup of {} from the list.", backup.domain),
        )?,
        Ok(Removal::Done) => inertia::flash("success", format!("Deleted the backup of {}.", backup.domain))?,
        Ok(Removal::Waits) => inertia::flash(
            "started",
            format!(
                "Storage did not say whether the backup of {} is gone. It stays on Deleting, and Sokmo asks again \
                 within the hour.",
                backup.domain
            ),
        )?,
        Err(error) => invalid!(backup => format!("{error} The backup is still there.")),
    }

    Ok(Redirect::back())
}
