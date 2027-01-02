use laravel::db::{Builder, Condition, Json};
use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sokmo_engine::php::extensions::{ExtensionChoice, PhpExtensions};
use sokmo_engine::php::settings::PhpSettings;

use crate::models::{ChosenExtensions, LineTone, Server, Site};

/// One change of a site's PHP version, of its PHP settings, or of its PHP extensions. The server does it as a job of its own.
#[model]
pub struct SitePhpChange {
    pub id: u64,
    pub site_id: u64,
    /// Where this version was installed. Only an older panel leaves it empty.
    pub server_id: Option<u64>,
    /// Who asked for it.
    pub actor: String,
    pub from_version: String,
    pub to_version: String,
    /// Only when the settings change. The version is then the same before and after.
    pub from_settings: Option<Json<PhpSettings>>,
    pub to_settings: Option<Json<PhpSettings>>,
    /// Only when the extensions change.
    pub from_extensions: Option<Json<ChosenExtensions>>,
    pub to_extensions: Option<Json<ExtensionChoice>>,
    #[default]
    pub state: PhpChangeState,
    /// The job on the server. Saved before it is sent, so a lost connection never loses it.
    pub job_id: Option<Uuid>,
    /// What happened, for the page: our own words, and between them what apt said on the server.
    #[default]
    pub log: Json<Vec<PhpLine>>,
    /// Why it failed, or why the panel waits.
    pub error: Option<String>,
    pub sent_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    /// Whether the server got the version by this try, or by an earlier one that failed. `None` when
    /// the server did not say.
    pub brought: Option<bool>,
    /// How many lines of the job's output are in `log` by now.
    pub output_seen: Option<i32>,
    /// Set when the try failed and nothing uses what it installed.
    pub leftover: Option<PhpLeftover>,
    /// The job that removes it. Saved before it is sent, like `job_id`.
    pub removal_job_id: Option<Uuid>,
    pub removal_sent_at: Option<Timestamp>,
    /// Why it stays, or why the panel waits.
    pub removal_error: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum PhpChangeState {
    Queued,
    Running,
    Done,
    /// The site stayed on, or went back to, its old version.
    Failed,
    #[serde(other)]
    Unknown,
}

impl PhpChangeState {
    pub const MOVING: [Self; 2] = [Self::Queued, Self::Running];
}

/// A PHP version that a failed try left on the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum PhpLeftover {
    Offered,
    /// Somebody wants it removed.
    Queued,
    Removing,
    Removed,
    /// The removal did not work, and can be tried again.
    Kept,
    #[serde(other)]
    Unknown,
}

impl PhpLeftover {
    pub const MOVING: [Self; 2] = [Self::Queued, Self::Removing];
    pub const OPEN: [Self; 2] = [Self::Offered, Self::Kept];
}

/// A line of output of an installation or a change of version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhpLine {
    pub at: Timestamp,
    pub tone: LineTone,
    pub text: String,
}

impl PhpLine {
    pub fn new(tone: LineTone, text: impl Into<String>) -> Self {
        Self {
            at: laravel::now().timestamp(),
            tone,
            text: text.into(),
        }
    }
}

impl SitePhpChange {
    pub(crate) fn readable(&self) -> bool {
        self.state != PhpChangeState::Unknown && self.leftover != Some(PhpLeftover::Unknown)
    }

    pub(crate) fn unknown_open(&self) -> bool {
        !self.readable() && self.finished_at.is_none()
    }

    pub(crate) fn known_leftover() -> Condition {
        let names = PhpLeftover::VARIANTS
            .iter()
            .copied()
            .filter(|name| *name != PhpLeftover::Unknown);
        Self::leftover.is_null() | Self::leftover.is_in(names)
    }

    pub(crate) fn known_names() -> Condition {
        let states = PhpChangeState::VARIANTS
            .iter()
            .copied()
            .filter(|state| *state != PhpChangeState::Unknown);
        Self::state.is_in(states) & Self::known_leftover()
    }

    pub(crate) fn known() -> Builder<Self> {
        Self::query().filter(Self::known_names())
    }

    fn work() -> Condition {
        let moving = Self::state.is_in(PhpChangeState::MOVING) | Self::leftover.is_in(PhpLeftover::MOVING);
        Self::known_names() & moving
    }

    pub(crate) fn for_worker() -> Builder<Self> {
        // A removal follows its own server. One whose server is gone only has to end.
        let gone = Self::server_id.is_not_in(Server::query().select_column(Server::id));
        let removal = Self::leftover.is_in(PhpLeftover::MOVING) & (Self::server_id.is_in(Server::known_ids()) | gone);
        Self::query()
            .filter(Self::work() & Self::site_id.is_in(Site::work_ids()))
            .filter(removal | Self::site_id.is_in(Server::site_ids()))
    }

    fn unfamiliar() -> Condition {
        !Self::known_names() & Self::finished_at.is_null()
    }

    pub(crate) fn busy() -> Condition {
        (Self::known_names() & Self::state.is_in(PhpChangeState::MOVING)) | Self::unfamiliar()
    }

    pub(crate) fn changed_on(&self, current: u64) -> u64 {
        self.server_id.unwrap_or(current)
    }

    pub(crate) fn on_server(server_id: u64) -> Builder<Self> {
        let sites = Site::query()
            .filter(Site::server_id.eq(server_id))
            .select_column(Site::id);
        Self::query().filter(Self::server_id.eq(server_id) | (Self::server_id.is_null() & Self::site_id.is_in(sites)))
    }

    /// The site may need this version long after the server is free.
    pub(crate) fn protects_version() -> Condition {
        Self::unfamiliar() | !Self::known_leftover()
    }

    /// A removal has a job of its own, even after the original change ended.
    fn recently_sent() -> Condition {
        let since = Self::held_since();
        let change = Self::finished_at.is_null() & Self::sent_at.is_not_null() & Self::sent_at.gt(since);
        !Self::known_names() & (change | Self::recent_removal())
    }

    fn held_since() -> Timestamp {
        laravel::now().minus(2.hours()).timestamp()
    }

    fn recent_removal() -> Condition {
        let open = !Self::known_leftover() | Self::leftover.is_in(PhpLeftover::MOVING);
        open & Self::removal_sent_at.is_not_null() & Self::removal_sent_at.gt(Self::held_since())
    }

    pub(crate) fn removal_in_progress() -> Condition {
        let moving = Self::leftover.is_in(PhpLeftover::MOVING);
        (Self::known_names() & moving) | Self::recent_removal()
    }

    pub(crate) fn holding_server() -> Condition {
        Self::work() | Self::recently_sent()
    }

    pub(crate) async fn waiting_on(server_id: u64) -> laravel::Result<bool> {
        Self::on_server(server_id).filter(Self::recently_sent()).exists().await
    }

    pub(crate) fn deferred_sites() -> laravel::db::Builder {
        Self::query()
            .filter(Self::unfamiliar() & !Self::recently_sent())
            .select_column(Self::site_id)
    }

    pub async fn latest(site_id: u64) -> laravel::Result<Option<Self>> {
        Self::query()
            .filter(Self::site_id.eq(site_id))
            .order_by(Self::id.desc())
            .first()
            .await
    }

    pub fn moving(&self) -> bool {
        PhpChangeState::MOVING.contains(&self.state)
    }

    /// Whether the site gets another version, and not other settings or extensions.
    pub fn moves_version(&self) -> bool {
        self.to_settings.is_none() && self.to_extensions.is_none()
    }

    /// The extensions that come and those that go.
    pub fn extensions(&self) -> Option<(PhpExtensions, PhpExtensions)> {
        let to = self.to_extensions.as_ref()?.on;
        let from = self.from_extensions.as_ref().map(|from| from.on).unwrap_or_default();
        Some((to.without(from), from.without(to)))
    }

    /// Those that were installed and tried again.
    pub fn again(&self) -> PhpExtensions {
        self.to_extensions.as_ref().map(|to| to.again).unwrap_or_default()
    }

    /// The temporary ones when they only get a later end.
    pub fn longer(&self) -> PhpExtensions {
        match (&self.from_extensions, &self.to_extensions) {
            (Some(from), Some(to)) if from.on == to.on && to.minutes.is_some() => to.on.without(to.on.lasting()),
            _ => PhpExtensions::none(),
        }
    }

    /// Whether only background work gets another value.
    pub fn only_jobs(&self) -> bool {
        match (&self.from_settings, &self.to_settings) {
            (Some(from), Some(to)) => from.0 != to.0 && from.0.for_pages() == to.0.for_pages(),
            _ => false,
        }
    }

    /// Whether the version that it left is being removed.
    pub fn removing(&self) -> bool {
        self.leftover.is_some_and(|left| PhpLeftover::MOVING.contains(&left))
    }
}
