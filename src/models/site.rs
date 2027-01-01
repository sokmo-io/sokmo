use std::sync::atomic::{AtomicI32, Ordering};

use laravel::auth::{Access, policy};
use laravel::crypt::Encrypted;
use laravel::db::{self, Builder, Json};
use laravel::model::{BelongsTo, Faker, HasMany, HasOne, IntoCreate, create, factory, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::php::PhpVersion;
use sokmo_engine::php::extensions::PhpExtensions;
use sokmo_engine::php::settings::PhpSettings;
use sokmo_engine::protection::{Check, Protection};
use sokmo_engine::{Arrival, SiteTarget, ValidationError, Workers};

use crate::actions::site_arrival::BehindOf;
use crate::models::{
    BuildCommands, BuildsOn, Daemon, Deployment, FaviconVersion, FoundFrontend, HealthCheck, LiveCode, NextPush,
    Project, ProtectionAlert, ProtectionMode, ProtectionNeed, ProtectionSettings, RefusesSince, Release, Server,
    SiteDatabase, SiteFavicon, Team, TeamRole, User, team_access,
};
use crate::support::app_key;

/// What stands in for a program's name where the app has none to build.
pub const PHP_PROGRAM: &str = "artisan";

#[model(hooks, route_key = "public_id")]
pub struct Site {
    pub id: u64,
    /// The ID in URLs: a version 7 UUID the database assigns, so URLs do not reveal or walk row IDs.
    #[default]
    pub public_id: Uuid,
    pub team_id: u64,
    pub server_id: u64,
    /// What the site is for. The server has its own project: where it runs.
    #[default]
    pub project_id: u64,
    pub name: String,
    /// Immutable stem of the folder, the units and the web server's file.
    pub slug: String,
    pub domain: String,
    pub user_name: Option<String>,
    #[default]
    pub database: String,
    pub database_server_id: Option<u64>,
    /// The program that keeps its data, wherever the database is: see [`Site::database_program`]. `sqlite`
    /// for a site whose database is a file, which has no program.
    #[default]
    pub database_kind: String,
    pub database_network: Option<String>,
    #[serde(skip)]
    pub database_revoking_at: Option<Timestamp>,
    #[serde(skip)]
    pub removing_at: Option<Timestamp>,
    #[serde(skip)]
    pub removal_id: Option<Uuid>,
    #[default]
    #[serde(skip)]
    pub removal_claimed: bool,
    /// The run that took the removal from the queue.
    pub removal_claim_id: Option<Uuid>,
    #[default]
    #[serde(skip)]
    pub drop_database: bool,
    /// The copies of its database that a person saw, and that go too.
    #[serde(skip)]
    pub drop_copies: Option<Json<Vec<sokmo_engine::copies::AgreedCopy>>>,
    /// What the database server deleted, while the site itself is still there.
    #[serde(skip)]
    pub dropped_databases: Option<Json<Vec<String>>>,
    #[serde(skip)]
    pub removal_error: Option<String>,
    /// The app server's marker after a failed deletion. No answer leaves both ways open.
    #[serde(skip)]
    pub removal_begun: Option<bool>,
    pub database_role: Option<String>,
    pub shared_with: Option<Uuid>,
    pub repository: String,
    /// GitHub's number of the repository, from the first contact. It stays when the name changes.
    #[serde(skip)]
    pub repository_id: Option<u64>,
    /// Since when the GitHub App may not read that repository any more.
    #[serde(skip)]
    pub repository_lost_at: Option<Timestamp>,
    #[default]
    pub branch: String,
    pub runtime: Runtime,
    /// The program in the release. A Laravel PHP site has [`PHP_PROGRAM`].
    pub binary_name: String,
    /// Such as `8.5`, and only for Laravel PHP. Web, workers, scheduler and terminal all use it.
    pub php_version: Option<String>,
    /// What somebody chose for the PHP of its web pages. Nothing means Sokmo's defaults.
    pub php_settings: Option<Json<PhpSettings>>,
    /// The PHP extensions that somebody added. See [`Site::chosen_extensions`].
    pub php_extensions: Option<Json<ChosenExtensions>>,
    /// A change counts from the next build on.
    #[default]
    pub builds_on: BuildsOn,
    #[serde(skip)]
    pub build_commands: Option<Encrypted<BuildCommands>>,
    /// What builds its frontend, as the code said it when Sokmo last read it. Nothing means that nobody could.
    #[serde(skip)]
    pub frontend_found: Option<Json<FoundFrontend>>,
    /// How much memory a build on the server may use. Nothing means Sokmo's suggestion.
    #[serde(skip)]
    pub build_memory_mib: Option<i32>,
    /// What Composer signs in with for private packages.
    #[serde(skip)]
    pub composer_auth: Option<Encrypted<String>>,
    /// See [`crate::actions::server_builds`].
    #[serde(skip)]
    pub next_push: Option<Json<NextPush>>,
    /// When GitHub got the newest push that Sokmo took, in seconds since 1970. Messages can overtake each other.
    #[serde(skip)]
    pub pushed_at: Option<i64>,
    /// When Sokmo last read from GitHub itself what the branch has. A push from before may be older than that.
    #[serde(skip)]
    pub head_read_at: Option<Timestamp>,
    pub port: i32,
    pub current_release_id: Option<u64>,
    #[default]
    pub health_path: String,
    #[default]
    pub status: SiteStatus,
    #[serde(skip)]
    pub environment: Option<Encrypted<String>>,
    #[default]
    #[serde(skip)]
    pub environment_config_keys: Json<Vec<String>>,
    #[serde(skip)]
    pub environment_id: Option<Uuid>,
    #[serde(skip)]
    pub environment_pending_at: Option<Timestamp>,
    #[default]
    #[serde(skip)]
    pub environment_claimed: bool,
    #[default]
    #[serde(skip)]
    pub environment_restart: bool,
    #[serde(skip)]
    pub environment_error: Option<String>,
    #[default]
    #[serde(skip)]
    pub environment_changes: Json<Vec<String>>,
    /// The lines that changes took out of `environment` since the app last started with all of it. Until it
    /// does so again, it may still use them. None beside `environment_changes` means that they are not known.
    #[serde(skip)]
    pub environment_before: Option<Encrypted<String>>,
    /// The secret lines that `environment` had before, the newest last. Logs and messages from then can still
    /// hold them, so they are hidden there. An `APP_KEY` in it is also one that Sokmo has seen.
    #[serde(skip)]
    pub environment_retired: Option<Encrypted<String>>,
    /// The server had another `APP_KEY` than the panel, so Sokmo kept that one. Until somebody decides, the
    /// Environment page says so.
    #[serde(skip)]
    pub app_key_kept_at: Option<Timestamp>,
    /// The keys that the next write may replace on the server, because a person said so: a SHA-256 of each, with
    /// spaces between them. The next write uses it up before it goes out.
    #[serde(skip)]
    pub app_key_replaces: Option<String>,
    /// Another one with each change of the key. A confirmation names it, and it says nothing about the key itself.
    #[serde(skip)]
    pub app_key_revision: Option<Uuid>,
    /// Encrypted until managed access has been revoked. An empty replacement removes the key.
    #[serde(skip)]
    pub pending_database_url: Option<Encrypted<String>>,
    /// Set before the app gets `pending_database_url`, and gone when the job knows how that ended. Until
    /// then the app may save data there, so nothing but a person takes the old address back.
    #[default]
    #[serde(skip)]
    pub database_switch_open: bool,
    /// The app has another database now, and the login of the old one on another server is still to close.
    #[default]
    #[serde(skip)]
    pub database_login_open: bool,
    /// A setup asked for the login of the database on another server, or a removal closes it, or a new `DATABASE_URL`
    /// of an app that never ran. Saved before the server is asked, and gone when a setup is done or the server said
    /// that the login is closed. Until then it can be open or closed, and the next setup makes it again.
    #[default]
    #[serde(skip)]
    pub database_login_unsure: bool,
    /// A setup saved another address or password of the site's own database, and the running app has not started with
    /// it yet. `environment_changes` has the keys then, but it also has those of a person who wants no restart.
    #[default]
    #[serde(skip)]
    pub database_address_new: bool,
    /// Whether the units, web server file, timer and database are on the server yet...
    #[default]
    pub setup_status: SetupStatus,
    pub setup_started_at: Option<Timestamp>,
    /// Since when saved changes are not on the server yet. It is saved with them, and the setup that takes
    /// them clears it: a setup that already runs has not read them.
    pub setup_waiting_at: Option<Timestamp>,
    pub setup_error: Option<String>,
    /// A newer panel can leave a code this one does not know.
    #[serde(skip)]
    pub setup_error_code: Option<String>,
    /// When Sokmo last went back to an older copy of itself. What it knew before that can be old.
    #[serde(skip)]
    pub restored_at: Option<Timestamp>,
    /// This setup was open or had failed in that copy, so only a person starts it again.
    #[default]
    #[serde(skip)]
    pub setup_held: bool,
    /// The folder that the app still runs after `current` moved on and a restart did not help. See
    /// [`CheckLiveRelease`](crate::jobs::CheckLiveRelease).
    pub running_release: Option<String>,
    /// Other domains that serve the app. The health check stays on `domain`...
    #[default]
    pub aliases: Json<Vec<String>>,
    /// Other domains that send visitors to `domain`...
    #[default]
    pub redirects: Json<Vec<String>>,
    /// Whether `www.<domain>` (or the apex, when `domain` starts with `www.`) redirects to `domain`...
    #[default]
    pub www_redirect: bool,
    /// Older builds do not go live when the panel finds them by asking. A new branch and a rollback set it, and so does a
    /// branch that is gone.
    #[default]
    #[serde(skip)]
    pub builds_since: Timestamp,
    /// Who the web server believes when it says who the visitor is.
    #[default]
    #[serde(skip)]
    pub arrival: Json<Arrival>,
    /// Visitors arrive straight again, and the server did not say yet that it knows. An older agent cannot
    /// be told, and the next one would go on as before.
    #[default]
    #[serde(skip)]
    pub arrival_reset: bool,
    /// What the last look at each domain found in front of the server.
    #[default]
    #[serde(skip)]
    pub behind: Json<BehindOf>,
    /// What the web server does with scanners, and with visitors who send too many requests.
    #[default]
    #[serde(skip)]
    pub protection_mode: ProtectionMode,
    #[default]
    #[serde(skip)]
    pub protection: Json<ProtectionSettings>,
    /// Since when it has this mode. Empty until somebody chose one.
    #[serde(skip)]
    pub protection_since: Option<Timestamp>,
    #[serde(skip)]
    pub protection_watch_ends_at: Option<Timestamp>,
    /// What its server took last. Boxed, like the alert: every step of a change carries copies of a site.
    #[serde(skip)]
    pub protection_sent: Option<Json<Box<Protection>>>,
    /// The kinds of pages that the server refused until a deploy let them through for its release. Empty again
    /// once the server has everything it should have.
    #[serde(skip)]
    pub protection_freed: Option<Json<Vec<Check>>>,
    /// Nobody knows what the server has: it did not answer yet, or it lost what it had.
    #[default]
    #[serde(skip)]
    pub protection_unsure: bool,
    /// Sokmo went back to an older copy of itself, and the server can have newer settings. Nothing goes there
    /// until a person saves.
    #[default]
    #[serde(skip)]
    pub protection_held: bool,
    #[default]
    #[serde(skip)]
    pub protection_refuses: Json<RefusesSince>,
    /// Read through [`crate::actions::site_protection::live_code`].
    #[serde(skip)]
    pub protection_code: Option<Json<Box<LiveCode>>>,
    #[serde(skip)]
    pub protection_counted_at: Option<Timestamp>,
    /// The app has a file of its own that PHP loads before each request, so nobody looks at files that arrive.
    #[default]
    #[serde(skip)]
    pub protection_own_prepend: bool,
    /// The server cannot keep the file that looks at them.
    #[default]
    #[serde(skip)]
    pub protection_no_file: bool,
    /// Why a person has to look at it, noticed when the numbers come in.
    #[serde(skip)]
    pub protection_needs: Option<ProtectionNeed>,
    #[serde(skip)]
    pub protection_alert: Option<Json<Box<ProtectionAlert>>>,
    /// How many `queue:work` processes run, 1 to 8...
    #[default]
    pub workers: i16,
    /// The queues the workers take jobs from, in priority order. Empty: the default queue...
    #[default]
    pub queues: Json<Vec<String>>,
    /// Laravel Horizon runs in the place of the workers. See [`crate::actions::horizon`].
    #[default]
    pub horizon: bool,
    /// Horizon can run on the server: from the choice on, until a setup worked without it.
    #[default]
    pub horizon_there: bool,
    /// Raised on every SSH key grant or revoke.
    #[default]
    pub ssh_keys_version: i64,
    /// The `ssh_keys_version` whose key list the server last accepted.
    #[default]
    pub ssh_keys_synced_version: i64,
    /// Why the server could not be brought in step with the granted keys.
    pub ssh_keys_error: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub team: BelongsTo<Team>,
    #[belongs_to]
    pub server: BelongsTo<Server>,
    #[belongs_to]
    pub current_release: BelongsTo<Option<Release>>,
    #[has_one]
    pub favicon: HasOne<Option<SiteFavicon>>,
    #[has_one]
    pub favicon_version: HasOne<Option<FaviconVersion>>,
    #[has_many]
    pub releases: HasMany<Release>,
    #[has_many]
    pub deployments: HasMany<Deployment>,
    #[has_many]
    pub daemons: HasMany<Daemon>,
    #[has_many]
    pub databases: HasMany<SiteDatabase>,
    #[has_many]
    pub health_checks: HasMany<HealthCheck>,
    /// Only with [`Site::load_latest_check`]: `with` reads every check.
    #[has_one]
    pub latest_check: HasOne<Option<HealthCheck>>,
    /// Only with [`Site::load_latest_deployment`]: `with` reads every deployment.
    #[has_one]
    pub latest_deployment: HasOne<Option<Deployment>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Runtime {
    Rust,
    Go,
    Php,
    /// Only a newer panel knows it. It is never saved.
    #[serde(other)]
    Unknown,
}

impl Runtime {
    pub const UNKNOWN: &str =
        "The language of this site is unknown. A newer version of Sokmo saved it. Update Sokmo to change this site.";
    pub const KNOWN: [Self; 3] = [Self::Rust, Self::Go, Self::Php];
}

impl TryFrom<Runtime> for sokmo_engine::Runtime {
    type Error = laravel::Error;

    fn try_from(runtime: Runtime) -> laravel::Result<Self> {
        match runtime {
            Runtime::Rust => Ok(Self::Rust),
            Runtime::Go => Ok(Self::Go),
            Runtime::Php => Ok(Self::Php),
            Runtime::Unknown => Err(laravel::Error::msg(Runtime::UNKNOWN)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum SetupStatus {
    Pending,
    Running,
    Ok,
    Failed,
    /// Only a newer panel knows it. It is never saved.
    #[serde(other)]
    Unknown,
}

impl SetupStatus {
    /// No setup works on the site.
    pub const RESTING: [Self; 3] = [Self::Pending, Self::Ok, Self::Failed];
    pub const KNOWN: [Self; 4] = [Self::Pending, Self::Running, Self::Ok, Self::Failed];

    /// A setup works on the site. Nobody here can say that of an unknown one, so it counts too.
    pub fn is_busy(self) -> bool {
        !Self::RESTING.contains(&self)
    }
}

/// What a first deploy needs from a site, also when Overview reads only these columns.
#[derive(Deserialize)]
pub struct SiteSetup {
    pub current_release_id: Option<u64>,
    pub setup_status: SetupStatus,
    pub removal_begun: Option<bool>,
    database: String,
    database_server_id: Option<u64>,
    database_network: Option<String>,
    database_login_open: bool,
    pub database_login_unsure: bool,
}

impl From<&Site> for SiteSetup {
    fn from(site: &Site) -> Self {
        Self {
            current_release_id: site.current_release_id,
            setup_status: site.setup_status,
            removal_begun: site.removal_begun,
            database: site.database.clone(),
            database_server_id: site.database_server_id,
            database_network: site.database_network.clone(),
            database_login_open: site.database_login_open,
            database_login_unsure: site.database_login_unsure,
        }
    }
}

fn uses_program(database: &str) -> bool {
    matches!(database, "local" | "server")
}

impl SiteSetup {
    pub fn login_missing(&self) -> bool {
        uses_program(&self.database)
            && self.database_server_id.is_some()
            && !self.database_login_open
            && (self.database_login_unsure || self.database_network.is_none())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum SiteStatus {
    Up,
    Down,
    Deploying,
    Waiting,
    /// Up at its last check, but that is too long ago. People see it; it is never saved.
    Unchecked,
    /// Only a newer panel knows it. It is never saved.
    #[serde(other)]
    Unknown,
}

impl SiteStatus {
    /// Those that this version saves.
    pub const SAVED: [Self; 4] = [Self::Up, Self::Down, Self::Deploying, Self::Waiting];

    /// What the site gets instead of this one. An unknown one stays, and `update!` writes only what changed.
    pub fn replaced_by(self, next: Self) -> Self {
        if self == Self::Unknown { self } else { next }
    }

    /// What people see while a deploy is queued or runs. A site that is down stays down.
    pub fn with_deploy(self, deploying: bool) -> Self {
        if deploying && self != Self::Down {
            Self::Deploying
        } else {
            self
        }
    }
}

impl laravel::model::Hooks for Site {
    async fn creating(site: &mut laravel::model::Draft<Self>) -> laravel::Result<()> {
        if site.get(Site::project_id).is_none()
            && let (Some(&team_id), Some(&server_id)) = (site.get(Site::team_id), site.get(Site::server_id))
        {
            let project_id = Server::in_project(team_id, None)
                .filter(Server::id.eq(server_id))
                .value(Server::project_id)
                .await?;
            let project_id = match project_id {
                Some(id) => id,
                None => Project::resolve(team_id, None).await?.id,
            };
            site.set(Site::project_id, project_id);
        }
        Ok(())
    }
}

impl Site {
    /// The team's sites, or those of one project, wherever they run.
    pub fn in_project(team_id: u64, project_id: Option<u64>) -> Builder<Self> {
        let sites = Self::query().filter(Self::team_id.eq(team_id));
        match project_id {
            Some(id) => sites.filter(Self::project_id.eq(id)),
            None => sites,
        }
    }

    // A tunnel sync can include a ten-minute agent upgrade.
    pub(crate) const REVOKE_TIMEOUT_MINUTES: i64 = 25;

    pub fn revoking_database(&self) -> bool {
        self.database_revoking_at
            .is_some_and(|at| at.plus(Self::REVOKE_TIMEOUT_MINUTES.minutes()).is_future())
    }

    pub fn environment_status(&self) -> Option<&'static str> {
        self.environment_id?;
        Some(if self.environment_pending_at.is_some() {
            "pending"
        } else if self.environment_error.is_some() {
            "failed"
        } else if self.environment_restart {
            "applied"
        } else {
            "saved"
        })
    }

    pub fn favicon_url(&self) -> Option<String> {
        let version = self.favicon_version.as_ref()?.version.as_ref()?;
        Some(self.favicon_path(version))
    }

    pub fn favicon_path(&self, version: &str) -> String {
        format!("/sites/{}/favicon?v={version}", self.public_id)
    }

    pub const FINISH_REMOVAL: &str =
        "The server has already begun to remove this site, so its setup cannot run again. Retry deletion to finish.";

    pub fn finish_removal(&self) -> Option<&'static str> {
        (self.removal_begun == Some(true)).then_some(Self::FINISH_REMOVAL)
    }

    pub fn removing(&self) -> bool {
        self.removing_at.is_some()
    }

    pub(super) async fn work_access(&self, user: &User, allows: fn(TeamRole) -> bool) -> laravel::Result<Access> {
        let access = team_access(user, self.team_id, allows).await?;
        if access.allowed() && self.runtime == Runtime::Unknown {
            return Ok(Access::deny(Runtime::UNKNOWN));
        }
        Ok(access)
    }

    pub(crate) fn known_runtime() -> db::Condition {
        Self::runtime.is_in(Runtime::KNOWN)
    }

    pub(crate) fn known_build() -> db::Condition {
        Self::known_runtime() & Self::builds_on.is_in(BuildsOn::CHOICES)
    }

    pub(crate) fn for_build() -> Builder<Self> {
        Self::query().filter(Self::known_build())
    }

    pub(crate) fn build_ids() -> db::Builder {
        Self::for_build().select_column(Self::id)
    }

    pub(crate) fn for_work() -> Builder<Self> {
        Self::query().filter(Self::known_runtime())
    }

    pub(crate) fn work_ids() -> db::Builder {
        Self::for_work().select_column(Self::id)
    }

    pub(crate) async fn lock_for_work(&self, team_id: u64) -> laravel::Result<Self> {
        Self::for_work()
            .filter(Self::id.eq(self.id) & Self::team_id.eq(team_id))
            .lock_for_update()
            .first_or_fail()
            .await
    }

    /// A queued model would be read before the job could check its language.
    pub(crate) async fn for_job(id: u64) -> laravel::Result<Option<Self>> {
        Self::for_work().use_write_connection().find(id).await
    }

    /// A newer panel saved how far the setup is. What waits for its end stays queued for a version that knows it.
    pub(crate) fn unfamiliar_setup() -> Builder<Self> {
        Self::query().filter(Self::setup_status.is_not_in(SetupStatus::KNOWN))
    }

    /// Whether only a newer panel knows what the site does now, so its app is not restarted without a person.
    pub fn is_unfamiliar(&self) -> bool {
        self.runtime == Runtime::Unknown
            || self.status == SiteStatus::Unknown
            || self.setup_status == SetupStatus::Unknown
    }

    /// An unknown status does not say that the site never had a release.
    pub fn release_unknown(&self) -> bool {
        matches!(self.status, SiteStatus::Down | SiteStatus::Unknown) && self.current_release_id.is_none()
    }

    /// The commit that a part of the app still runs, when it is not the one of the live release.
    pub fn running_sha(&self) -> Option<String> {
        let folder = self.running_release.as_ref()?;
        Some(folder.chars().take(40).collect())
    }

    /// Whether its app may be running. After a deploy that was cut off, a release can be there without the panel
    /// knowing which.
    pub fn may_be_running(&self) -> bool {
        self.current_release_id.is_some() || self.running_release.is_some() || self.release_unknown()
    }

    pub fn base_dir(&self) -> String {
        format!("/home/{}/{}", self.unix_user(), self.slug)
    }

    pub fn unix_user(&self) -> String {
        self.user_name.clone().unwrap_or_else(|| format!("site_{}", self.id))
    }

    /// The PHP version of a Laravel PHP site.
    pub fn php(&self) -> Option<PhpVersion> {
        self.php_version.as_deref()?.parse().ok()
    }

    pub fn chosen_php(&self) -> PhpSettings {
        self.php_settings
            .as_ref()
            .map(|settings| settings.0)
            .unwrap_or_default()
    }

    /// Without those whose time is over: the server ends them by itself.
    pub fn chosen_extensions(&self) -> ChosenExtensions {
        let chosen = self.php_extensions.as_ref().map(|chosen| chosen.0);
        chosen.unwrap_or_default().now()
    }

    pub fn database_program(&self) -> DatabaseKind {
        DatabaseKind::from_key(&self.database_kind).unwrap_or_default()
    }

    /// Whether a database program keeps its data, here or on another server.
    pub fn uses_program(&self) -> bool {
        uses_program(&self.database)
    }

    /// Whether Sokmo gave it a place on another server, for its database.
    pub fn on_database_server(&self) -> bool {
        self.database == "server" && self.database_server_id.is_some() && self.database_network.is_some()
    }

    /// Whether the next setup has to make the login of its database on another server: there is none, or nobody
    /// knows. Never when the app has another database by now.
    pub fn login_missing(&self) -> bool {
        SiteSetup::from(self).login_missing()
    }

    /// The SQLite file of a site that has one. It stands beside the releases, so no deploy replaces it.
    pub fn database_file(&self) -> Option<String> {
        (self.database == "file").then(|| format!("{}/shared/database.sqlite", self.base_dir()))
    }

    pub fn database_identity(&self) -> sokmo_engine::agent::DatabaseIdentity {
        sokmo_engine::agent::DatabaseIdentity {
            name: self.database_name(),
            owner: self.public_id.to_string(),
            kind: self.database_program(),
        }
    }

    pub fn database_name(&self) -> String {
        self.database_role
            .clone()
            .unwrap_or_else(|| sokmo_engine::database::database_name(self.id))
    }

    /// The site as the engine sees it. Fails for values the engine refuses, such as a port below 1024...
    pub fn target(&self) -> laravel::Result<SiteTarget> {
        let port = u16::try_from(self.port).map_err(|_| ValidationError::Port(0))?;
        let target = SiteTarget {
            id: self.id,
            database: self.database_name(),
            domain: self.domain.clone(),
            runtime: self.runtime.try_into()?,
            php: self.php().filter(|_| self.runtime == Runtime::Php),
            php_settings: self.chosen_php(),
            // The agent keeps what a job gave the site, and refuses them for a site that it does not know.
            php_extensions: Default::default(),
            binary_name: self.binary_name.clone(),
            user: self.unix_user(),
            base_dir: self.base_dir(),
            port,
            health_path: self.health_path.clone(),
            aliases: self.aliases.0.clone(),
            www_redirect: self.www_redirect,
            redirects: self.redirects.0.clone(),
            arrival: self.arrival.0.clone(),
            // It goes to the agent on its own, and the agent keeps it.
            protection: Default::default(),
            workers: Workers {
                count: u8::try_from(self.workers).map_err(|_| ValidationError::Workers(0))?,
                queues: self.queues.0.clone(),
                horizon: self.horizon,
            },
        };
        target.validate()?;

        Ok(target)
    }

    /// Every host name the site answers on: the domain, the aliases and the redirects...
    pub fn hostnames(&self) -> Vec<String> {
        let mut names = vec![self.domain.clone()];
        names.extend(self.aliases.iter().chain(self.redirects.iter()).cloned());
        if self.www_redirect {
            names.push(sokmo_engine::www_counterpart(&self.domain));
        }
        names
    }

    /// The `KEY` names of the site's `.env`, in file order. No values are included.
    pub fn environment_keys(&self) -> Vec<String> {
        let Some(environment) = &self.environment else {
            return Vec::new();
        };

        let mut seen = std::collections::HashSet::new();
        environment
            .lines()
            .filter_map(environment_key)
            .filter(|key| seen.insert(*key))
            .map(str::to_owned)
            .collect()
    }
}

/// The `KEY` of a `.env` line, or `None` for blank lines and comments...
pub fn environment_key(line: &str) -> Option<&str> {
    app_key::assignment(line).map(|(key, _)| key)
}

/// Extensions that somebody added to the PHP of a site.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChosenExtensions {
    pub on: PhpExtensions,
    /// When the temporary ones among them end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
}

impl ChosenExtensions {
    /// Without the temporary ones when their time is over.
    pub fn now(self) -> Self {
        match self.until {
            Some(until) if until <= laravel::now().timestamp() => Self {
                on: self.on.lasting(),
                until: None,
            },
            _ => self,
        }
    }
}

pub struct SitePolicy;

#[policy]
impl SitePolicy {
    pub async fn view(user: &User, site: &Site) -> laravel::Result<Access> {
        team_access(user, site.team_id, TeamRole::can_view).await
    }

    pub async fn create(user: &User) -> laravel::Result<Access> {
        team_access(user, user.current_team_id, TeamRole::can_manage).await
    }

    pub async fn deploy(user: &User, site: &Site) -> laravel::Result<Access> {
        site.work_access(user, TeamRole::can_deploy).await
    }

    pub async fn update(user: &User, site: &Site) -> laravel::Result<Access> {
        site.work_access(user, TeamRole::can_manage).await
    }

    pub async fn download_app_key(user: &User, site: &Site) -> laravel::Result<Access> {
        team_access(user, site.team_id, |role| role == TeamRole::Owner).await
    }
}

/// Two sites of a server cannot have the same port, so the factory gives each the next one.
static NEXT_PORT: AtomicI32 = AtomicI32::new(0);

#[factory(Site)]
pub struct SiteFactory;

impl SiteFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Site> {
        let name = fake.unique().slug();

        create!(Site {
            team: Team::factory(),
            server: Server::factory(),
            name: &name,
            slug: &name,
            domain: format!("{name}.example.com"),
            repository: format!("acme/{name}"),
            runtime: Runtime::Rust,
            binary_name: "app",
            port: 8001 + NEXT_PORT.fetch_add(1, Ordering::Relaxed) % 999,
            status: SiteStatus::Up,
            setup_status: SetupStatus::Ok,
        })
    }
}
