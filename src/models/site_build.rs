use laravel::db::{Builder, Condition, Json};
use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use sokmo_engine::build::Packages;
use sokmo_engine::job::JobProblem;

use crate::models::{Deployment, FoundFrontend, FrontendChoice, Server, Site};

/// Where the releases of a site are made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum BuildsOn {
    #[default]
    Github,
    /// Its own server. Only for Laravel PHP.
    Server,
    #[serde(other)]
    Unknown,
}

impl BuildsOn {
    pub(crate) const CHOICES: [Self; 2] = [Self::Github, Self::Server];
    pub(crate) const UNKNOWN: &str =
        "Sokmo does not know where to build this site. Update Sokmo or choose a build location in Build.";
}

/// What somebody wrote in the place of Sokmo's own commands. Nothing means the suggestion.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, laravel::db::Json)]
#[serde(default)]
pub struct BuildCommands {
    /// After the download of the packages. See [`sokmo_engine::build::INSTALL`].
    pub install: Option<String>,
    /// At the site, after the migrations. There is no suggestion for it.
    pub before_live: Option<String>,
    pub after_live: Option<String>,
    /// What builds the frontend. Its commands belong to this row too, because they can hold a password.
    #[serde(skip_serializing_if = "FrontendChoice::is_empty")]
    pub frontend: FrontendChoice,
}

impl BuildCommands {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// A push, or a person's wish, that no build has begun with yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NextPush {
    pub sha: String,
    pub message: String,
    /// Since when only GitHub can say whether it is the newest one. Until then nothing is built from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsure_since: Option<Timestamp>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum BuildState {
    /// For its turn: a server runs one build at a time.
    Waiting,
    Running,
    /// The release waits on the server, and the deploy goes on.
    Built,
    Failed,
    /// A person stopped it.
    Stopped,
    /// Only a newer panel knows it. It is never saved.
    #[serde(other)]
    Unknown,
}

impl BuildState {
    pub(crate) const ENDED: [Self; 3] = [Self::Built, Self::Failed, Self::Stopped];
    pub const OPEN: [Self; 2] = [Self::Waiting, Self::Running];
}

/// Why a build ended without a release.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildTrouble {
    pub code: TroubleCode,
    /// One sentence for a person, and for the messages about the deploy.
    pub text: String,
    #[serde(default)]
    pub missing: Vec<String>,
    #[serde(default)]
    pub needed_mib: Option<u32>,
    #[serde(default)]
    pub free_mib: Option<u32>,
    /// In the words of the agent, where `code` alone does not say what helps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<JobProblem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TroubleCode {
    Memory,
    ServerMemory,
    Disk,
    Time,
    Extension,
    Php,
    Token,
    Lock,
    Node,
    App,
    CodeParts,
    Command,
    Code,
    Network,
    Interrupted,
    /// The server has a user with the name of Sokmo's build user, and Sokmo did not make it.
    User,
    /// The server's agent cannot build, or it did not take the job.
    Server,
    /// Only a newer Sokmo knows the name: an update went back. `text` still says what happened.
    #[serde(other)]
    Unknown,
}

/// Where the packages of a build came from, as the agent said it. An older agent says nothing, and an app without a
/// frontend has only those of PHP.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BuildPackages {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub php: Option<Packages>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frontend: Option<Packages>,
}

/// How long a build that only a newer panel knows keeps the others of its server waiting.
const HOLDS_MINUTES: i64 = 120;

/// One build of a site on its own server. It belongs to the deploy that takes its release.
#[model]
pub struct SiteBuild {
    pub id: u64,
    pub deployment_id: u64,
    pub site_id: u64,
    /// Removing the server leaves finished builds with their site.
    pub server_id: Option<u64>,
    #[default]
    pub state: BuildState,
    pub memory_mib: i32,
    /// Somebody asked for a build that uses none of the packages that the server keeps.
    #[default]
    pub without_kept: bool,
    pub packages: Option<Json<BuildPackages>>,
    /// What the code of its commit says about the frontend. `None` until the build is sent, and when GitHub did not say
    /// it: then nobody knows, and what another commit had is no answer.
    pub frontend: Option<Json<FoundFrontend>>,
    /// The most it used at once.
    pub peak_mib: Option<i32>,
    pub problem: Option<Json<BuildTrouble>>,
    /// Who stopped it, or asked the server to. `None` beside [`BuildState::Stopped`] when that person is gone.
    pub stopped_by: Option<String>,
    pub job_id: Option<Uuid>,
    pub sent_at: Option<Timestamp>,
    /// Since when the server does not answer.
    pub silent_since: Option<Timestamp>,
    /// How far its output was read.
    #[default]
    pub log_next: i64,
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub deployment: BelongsTo<Deployment>,
    #[belongs_to]
    pub site: BelongsTo<Site>,
}

impl SiteBuild {
    pub(crate) fn open_server_id(&self) -> laravel::Result<u64> {
        self.server_id.or_abort(500)
    }

    /// An unfamiliar build holds its deploy until the newer panel says it ended.
    pub(crate) fn active() -> Condition {
        Self::state.is_not_in(BuildState::ENDED) & (Self::finished_at.is_null() | Self::state.is_in(BuildState::OPEN))
    }

    pub fn open() -> Builder<Self> {
        Self::query().filter(Self::active())
    }

    /// What keeps the next build of this server waiting. One that only a newer panel knows does so for two hours after
    /// it was sent: the agent still refuses a second build while it works.
    pub(crate) fn running_on(server_id: u64) -> Builder<Self> {
        let sent = Self::unfamiliar() & Self::sent_at.gt(Self::held_since());
        Self::query()
            .filter(Self::server_id.eq(server_id))
            .filter(Self::state.eq(BuildState::Running) | sent)
    }

    /// Builds that wait for a newer panel without keeping other sites waiting.
    pub(crate) fn abandoned() -> Builder<Self> {
        let expired = Self::unfamiliar() & (Self::sent_at.is_null() | Self::sent_at.le(Self::held_since()));
        Self::query().filter(expired | (Self::state.eq(BuildState::Waiting) & !Self::can_advance()))
    }

    /// The sites that wait for one of them.
    pub(crate) fn abandoned_sites() -> laravel::db::Builder {
        Deployment::query()
            .filter(Deployment::active() & Deployment::id.is_in(Self::abandoned().select_column(Self::deployment_id)))
            .select_column(Deployment::site_id)
    }

    fn unfamiliar() -> Condition {
        Self::state.is_not_in(BuildState::ENDED) & Self::state.is_not_in(BuildState::OPEN) & Self::finished_at.is_null()
    }

    fn held_since() -> Timestamp {
        laravel::now().minus(HOLDS_MINUTES.minutes()).timestamp()
    }

    /// Only these builds can be sent, followed or stopped by this panel.
    pub(crate) fn known_open() -> Builder<Self> {
        Self::query().filter(Self::state.is_in(BuildState::OPEN))
    }

    pub(crate) fn waiting_pushes() -> Builder<Site> {
        Server::work_sites()
            .filter(Site::id.is_not_in(super::SiteMove::sites()))
            .filter(Site::next_push.is_not_null() & Site::known_build())
    }

    /// A sent build has its own job. Only a new one needs a known build place.
    fn can_advance() -> Condition {
        Self::job_id.is_not_null() | Self::site_id.is_in(Site::build_ids())
    }

    pub(crate) fn for_worker() -> Builder<Self> {
        Self::known_open().filter(Self::server_id.is_in(Server::known_ids()) & Self::can_advance())
    }

    pub async fn of(deployment_id: u64) -> laravel::Result<Option<Self>> {
        Self::first_where(Self::deployment_id.eq(deployment_id)).await
    }

    pub fn is_open(&self) -> bool {
        BuildState::OPEN.contains(&self.state) || (self.state == BuildState::Unknown && self.finished_at.is_none())
    }
}

/// The Composer that builds on a server, as its agent said it last.
#[model]
pub struct ServerComposer {
    pub id: u64,
    pub server_id: u64,
    pub version: String,
    pub before: Option<String>,
    /// A person chose `version`. Otherwise builds keep it up to date.
    pub chosen: bool,
    /// `newest` or `before` while it changes.
    pub changing: Option<String>,
    /// The version of that change as the person saw it. Builds and new releases can change both until the server
    /// answers. Empty with `newest` when the panel did not know that one.
    pub wanted: Option<String>,
    pub asked_at: Option<Timestamp>,
    pub job_id: Option<Uuid>,
    pub sent_at: Option<Timestamp>,
    pub silent_since: Option<Timestamp>,
    pub error: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl ServerComposer {
    /// The version that a person confirmed as `newest` or as `before`, while the server does not have it yet.
    pub fn confirmed(&self, changing: &str) -> Option<&str> {
        self.wanted
            .as_deref()
            .filter(|_| self.changing.as_deref() == Some(changing))
    }
}
