//! The sites, servers and database programs a team was told are down, from the first alert to the message that they are
//! back, and who said "I am on it".

use laravel::auth::{Access, policy};
use laravel::db;
use laravel::model::{BelongsTo, model, update};
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp, ToSpan};
use sokmo_engine::database::DatabaseKind;

use crate::models::{Server, Site, TeamRole, User, team_access};

/// How long an outage stays in the table after it ended. The daily summary looks back seven days.
const KEPT_DAYS: i64 = 30;

/// One site, server or database program that is or was down. Exactly one of `site_id` and `server_id` is
/// set, and with a server `database_kind` says which of its programs it is about.
#[model(route_key = "public_id")]
pub struct Outage {
    pub id: u64,
    #[default]
    pub public_id: Uuid,
    pub team_id: u64,
    pub site_id: Option<u64>,
    pub server_id: Option<u64>,
    pub database_kind: Option<String>,
    /// When the checks began to fail. `created_at` is when the team was told.
    pub started_at: Timestamp,
    pub last_failed_at: Timestamp,
    pub ended_at: Option<Timestamp>,
    pub reacted_at: Option<Timestamp>,
    pub reacted_by_id: Option<u64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Option<Site>>,
    #[belongs_to]
    pub server: BelongsTo<Option<Server>>,
    #[belongs_to]
    pub reacted_by: BelongsTo<Option<User>>,
}

impl Outage {
    pub fn open_for_team(team_id: u64) -> db::Builder<Self> {
        Self::query().filter(Self::team_id.eq(team_id) & Self::ended_at.is_null())
    }

    /// The program that it is about, when it is not the whole server.
    pub fn database(&self) -> Option<DatabaseKind> {
        self.database_kind.as_deref().and_then(DatabaseKind::from_key)
    }

    /// The site's or server's name, or "MySQL on db-1". Load both relations first.
    pub fn name(&self) -> String {
        match (self.site.as_ref(), self.server.as_ref(), self.database()) {
            (Some(site), _, _) => site.name.clone(),
            (None, Some(server), Some(kind)) => format!("{} on {}", kind.name(), server.name),
            (None, Some(server), None) => server.name.clone(),
            (None, None, _) => String::new(),
        }
    }

    /// Its page in the panel. Load both relations first.
    pub fn path(&self) -> String {
        match (self.site.as_ref(), self.server.as_ref()) {
            (Some(site), _) => format!("/sites/{}", site.public_id),
            (None, Some(server)) => format!("/servers/{}", server.public_id),
            (None, None) => "/notifications".to_owned(),
        }
    }

    /// Records that `user` looks into it. The first person wins: `false` when it is over or taken.
    pub async fn react(&self, user: &User) -> laravel::Result<bool> {
        let taken = update!(Self::query()
            .filter(Self::id.eq(self.id) & Self::ended_at.is_null() & Self::reacted_at.is_null()) {
            reacted_at: laravel::now(),
            reacted_by_id: Some(user.id),
        })
        .await?;
        Ok(taken == 1)
    }

    /// Takes the reaction back, so the escalation counts again.
    pub async fn withdraw(&self) -> laravel::Result<bool> {
        let changed = update!(Self::query()
            .filter(Self::id.eq(self.id) & Self::ended_at.is_null() & Self::reacted_at.is_not_null()) {
            reacted_at: None::<Timestamp>,
            reacted_by_id: None::<u64>,
        })
        .await?;
        Ok(changed == 1)
    }
}

pub(crate) enum Subject<'a> {
    Site(&'a Site),
    Server(&'a Server),
    Database(&'a Server, DatabaseKind),
}

impl Subject<'_> {
    fn ids(&self) -> (Option<i64>, Option<i64>, Option<&'static str>) {
        match self {
            Self::Site(site) => (Some(signed(site.id)), None, None),
            Self::Server(server) => (None, Some(signed(server.id)), None),
            Self::Database(server, kind) => (None, Some(signed(server.id)), Some(kind.key())),
        }
    }

    fn team_id(&self) -> i64 {
        signed(match self {
            Self::Site(site) => site.team_id,
            Self::Server(server) | Self::Database(server, _) => server.team_id,
        })
    }
}

/// Notes a failed check of something the team was told is down. Opens the outage the first time.
pub(crate) async fn failed(subject: Subject<'_>, since: Timestamp) -> laravel::Result<()> {
    let (site_id, server_id, database_kind) = subject.ids();
    let team_id = subject.team_id();
    let now = laravel::now().timestamp();
    let seen = db::query!(
        "UPDATE outages SET last_failed_at = {now}, updated_at = {now}
         WHERE ended_at IS NULL AND (site_id = {site_id} OR server_id = {server_id})
            AND database_kind IS NOT DISTINCT FROM {database_kind}"
    )
    .update()
    .await?;
    if seen == 0 {
        // Another worker may have opened it since: the partial unique index keeps one.
        db::query!(
            "INSERT INTO outages (team_id, site_id, server_id, database_kind, started_at, last_failed_at, created_at, updated_at)
             VALUES ({team_id}, {site_id}, {server_id}, {database_kind}, {since}, {now}, {now}, {now})
             ON CONFLICT DO NOTHING"
        )
        .insert()
        .await?;
    }
    Ok(())
}

/// Closes the outage and returns the channels that were told nobody reacted: they must hear the end too.
pub(crate) async fn ended(subject: Subject<'_>) -> laravel::Result<Vec<u64>> {
    let (site_id, server_id, database_kind) = subject.ids();
    let now = laravel::now().timestamp();
    let channels = db::query!(
        "WITH over AS (
             UPDATE outages SET ended_at = {now}, updated_at = {now}
             WHERE ended_at IS NULL AND (site_id = {site_id} OR server_id = {server_id})
                AND database_kind IS NOT DISTINCT FROM {database_kind}
             RETURNING id
         )
         SELECT DISTINCT e.channel_id FROM outage_escalations e JOIN over ON over.id = e.outage_id"
    )
    .select_as::<i64>()
    .await?;
    Ok(channels.into_iter().filter_map(|id| u64::try_from(id).ok()).collect())
}

pub async fn prune_outages() -> laravel::Result<()> {
    Outage::query()
        .filter(Outage::ended_at.lt(laravel::now().minus(KEPT_DAYS.days())))
        .delete()
        .await?;
    Ok(())
}

fn signed(id: u64) -> i64 {
    i64::try_from(id).unwrap_or(i64::MAX)
}

pub struct OutagePolicy;

#[policy]
impl OutagePolicy {
    /// Who may deploy may also say "I am on it".
    pub async fn react(user: &User, outage: &Outage) -> laravel::Result<Access> {
        team_access(user, outage.team_id, TeamRole::can_deploy).await
    }
}
