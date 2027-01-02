use laravel::str::Uuid;
use std::net::IpAddr;

use crate::actions::found_programs::Found;
use crate::actions::php_versions::today;
use crate::models::{
    ConnectToken, MetricAlerts, Project, ProtectionMode, Runtime, ServerDatabase, ServerMetric, Site, SiteSshKey,
    StepStatus, Team, TeamRole, User, team_access,
};
use crate::services::dns::Addresses;
use crate::services::jobs::newer_note;
use crate::support::connection_problem::ConnectionProblem;
use laravel::auth::{Access, policy};
use laravel::crypt::Encrypted;
use laravel::db::{self, Builder, Json};
use laravel::model::{BelongsTo, Faker, HasMany, HasOne, IntoCreate, create, factory, model};
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::{Field, RuleError, ValidationRule};
use serde::{Deserialize, Serialize};
use sokmo_engine::agent::agent_for_queues;
use sokmo_engine::arrival::{ARRIVAL_AGENT, Arrival};
use sokmo_engine::database::DatabaseKind;

/// The provisioning steps as `(key, label)`, in order: the engine's own list. `provision_step` counts
/// how many of them have finished...
pub const PROVISION_STEPS: [(&str, &str); 8] = sokmo_engine::PROVISION_STEPS;

/// The PostgreSQL major versions a new server may run, newest first. Each is supported upstream
/// and packaged by the PostgreSQL project (PGDG) for Ubuntu 24.04 and 26.04 LTS.
pub use sokmo_engine::database::POSTGRES_VERSIONS;
use sokmo_engine::database::{postgres_offered, postgres_until};
use sokmo_engine::mysql::agent_for;

/// One of them, for a person who adds a server.
#[derive(Serialize)]
pub struct PostgresChoice {
    version: i16,
    /// The day of its last fixes, such as `2030-11-14`.
    until: String,
}

impl PostgresChoice {
    /// Those that still get fixes. A panel that nobody updates stops offering a version by itself.
    pub fn offered() -> Vec<Self> {
        let choice = |version| {
            Some(Self {
                version,
                until: sokmo_engine::php::iso(postgres_until(version)?),
            })
        };
        postgres_offered(today()).filter_map(choice).collect()
    }
}

/// Checks that a form asks for a version that still gets fixes, or for none.
pub struct PostgresVersion;

impl ValidationRule for PostgresVersion {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let Some(value) = field.value.filter(|value| !value.is_null()) else {
            return Ok(());
        };
        let asked = value.as_str().or_else(|| Some(value.as_number()?.as_str()));
        let is_asked = |version: &i16| asked == Some(&version.to_string());
        if postgres_offered(today()).any(|version| is_asked(&version)) {
            return Ok(());
        }
        if let Some(version) = POSTGRES_VERSIONS.iter().find(|version| is_asked(version)) {
            return Err(field.reject(format!(
                "PostgreSQL {version} gets no fixes any more. Choose a newer one."
            )));
        }
        Err(field.reject("Pick PostgreSQL 15, 16, 17, 18 or 19."))
    }
}

/// The version new servers get unless one is chosen: the newest that has had a year of fixes. A
/// `.0` release is new; it becomes the default once its first minor releases are out.
pub const POSTGRES_DEFAULT: i16 = 18;

#[model(hooks, route_key = "public_id")]
pub struct Server {
    pub id: u64,
    /// The ID in URLs: a version 7 UUID the database assigns, so URLs do not reveal or walk row IDs.
    #[default]
    pub public_id: Uuid,
    pub team_id: u64,
    #[default]
    pub project_id: u64,
    pub name: String,
    /// At most one server across all teams runs this panel. No request can set this mark.
    /// It stays in the panel even when the machine stops answering.
    #[default]
    #[serde(skip)]
    pub runs_panel: bool,
    #[default]
    #[serde(skip)]
    pub allow_new_sites: bool,
    /// The server's address on the network, also when SSH stays on this machine.
    pub ip_address: IpAddr,
    /// The public address of the other family: IPv6 beside IPv4, or IPv4 beside IPv6.
    pub second_ip_address: Option<IpAddr>,
    /// Whether the second address answers the panel. `None` until it was tried, or when the panel cannot tell.
    pub second_ip_answers: Option<bool>,
    pub second_ip_checked_at: Option<Timestamp>,
    pub private_ip_address: Option<IpAddr>,
    #[serde(skip)]
    pub postgres_ca_pem: Option<String>,
    #[default]
    pub role: ServerRole,
    /// What serves its sites. Says nothing on a database server.
    #[default]
    pub web_server: WebServer,
    #[default]
    pub ssh_port: i32,
    pub provider: Provider,
    #[default]
    pub size_label: String,
    #[default]
    pub status: ServerStatus,
    #[default]
    pub metrics_failures: i32,
    #[default]
    #[serde(skip)]
    pub metric_alerts: MetricAlerts,
    pub metrics_failed_at: Option<Timestamp>,
    pub metrics_error: Option<String>,
    pub next_metrics_at: Option<Timestamp>,
    /// When SSH last worked during a server check.
    #[serde(skip)]
    pub reached_at: Option<Timestamp>,
    /// Set when the team was told the server is unreachable; cleared when it answers.
    #[serde(skip)]
    pub down_alerted_at: Option<Timestamp>,
    /// Whether that message also spoke for sites that were down.
    #[default]
    #[serde(skip)]
    pub down_with_sites: bool,
    #[default]
    pub provision_step: i16,
    /// The PostgreSQL major version provisioning installs, from [`POSTGRES_VERSIONS`]. Chosen when
    /// the server is added; minor updates arrive on their own, a major upgrade is a separate step.
    #[default]
    pub postgres_version: i16,
    #[serde(skip)]
    pub ssh_private_key: Option<Encrypted<String>>,
    #[default]
    pub ssh_user: String,
    #[serde(skip)]
    pub agent_private_key: Option<Encrypted<String>>,
    pub agent_phase: Option<AgentPhase>,
    pub agent_error: Option<String>,
    /// The Ubuntu release, such as `26.04`. `None` until the server says it.
    pub os_version: Option<String>,
    /// The provider's own code of the place it stands in, such as `fsn1-dc14` or `sgp1`.
    pub region: Option<String>,
    /// The sokmo-agent version the server last reported.
    pub agent_version: Option<String>,
    /// The number of the protocol that this agent speaks. See [`Self::newer_agent`].
    #[serde(skip)]
    pub agent_protocol: Option<i32>,
    /// The list of Cloudflare's networks that it got last. See [`cloudflare`](crate::actions::cloudflare).
    #[serde(skip)]
    pub cloudflare_list: Option<String>,
    /// When the panel last tried an agent update or configuration retry.
    pub agent_update_tried_at: Option<Timestamp>,
    /// Why the last agent update failed.
    pub agent_update_error: Option<String>,
    pub tuning_error: Option<String>,
    #[default]
    pub switching_agent: bool,
    pub agent_switch_started_at: Option<Timestamp>,
    pub provision_started_at: Option<Timestamp>,
    // Only ready servers switch agents, so provisioning and switching share one claim.
    pub maintenance_id: Option<Uuid>,
    #[default]
    pub maintenance_claimed: bool,
    #[default]
    pub console_access: bool,
    #[serde(skip)]
    pub root_key_started_at: Option<Timestamp>,
    /// Owner key fingerprints verified over SSH after connecting.
    #[default]
    #[serde(skip)]
    pub verified_root_keys: laravel::db::Json<Vec<String>>,
    /// Which of the keys that the server reported a person called their own. It counts for that person only.
    #[default]
    #[serde(skip)]
    pub claimed_root_keys: laravel::db::Json<Vec<ClaimedKey>>,
    /// What ran there before Sokmo, and what a person has agreed to. `None` when nothing did.
    #[serde(skip)]
    pub found: Option<laravel::db::Json<Found>>,
    #[default]
    pub reboot_window: bool,
    #[default]
    pub postgres_restart_pending: bool,
    /// Where a database program does not listen although sites on other servers use the address, as the
    /// agent said last.
    #[default]
    #[serde(skip)]
    pub database_unreachable: laravel::db::Json<Vec<(DatabaseKind, IpAddr)>>,
    /// The OpenSSH public half of `ssh_private_key`, for `root`'s `authorized_keys`...
    pub ssh_public_key: Option<String>,
    /// Why the last provisioning run stopped, when it failed...
    pub provision_error: Option<String>,
    /// OpenSSH host key from the connect report or verified by an owner before login...
    #[serde(skip)]
    pub host_key: Option<String>,
    /// The pinned key's `SHA256:...` fingerprint, to compare with the server's console...
    pub host_key_fingerprint: Option<String>,
    pub host_key_trusted_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub team: BelongsTo<Team>,
    #[belongs_to]
    pub project: BelongsTo<Project>,
    #[has_many]
    pub sites: HasMany<Site>,
    #[has_many(foreign_key = "database_server_id", filter = !Site::database_network.is_null())]
    pub hosted_databases: HasMany<Site>,
    #[has_many]
    pub provision_steps: HasMany<ProvisionStep>,
    #[has_many]
    pub metrics: HasMany<ServerMetric>,
    /// Only with [`Server::load_latest_metric`]: `with` reads every snapshot.
    #[has_one]
    pub latest_metric: HasOne<Option<ServerMetric>>,
}

impl laravel::model::Hooks for Server {
    async fn deleting(&self) -> laravel::Result<()> {
        self.ensure_removable()
    }

    async fn creating(server: &mut laravel::model::Draft<Self>) -> laravel::Result<()> {
        if server.get(Server::project_id).is_none()
            && let Some(team_id) = server.get(Server::team_id)
        {
            let project = Project::resolve(*team_id, None).await?;
            server.set(Server::project_id, project.id);
        }
        Ok(())
    }
}

impl Server {
    pub const UNKNOWN: &str = "This panel does not recognise the server settings. Update the panel first.";

    pub(crate) fn new_site_refusal(&self) -> Option<&'static str> {
        (!self.allow_new_sites).then_some("New sites are turned off on this server. Choose another server.")
    }

    pub(crate) fn ensure_removable(&self) -> laravel::Result<()> {
        if self.runs_panel {
            laravel::validation::invalid!(server => "This server runs the Sokmo panel and cannot be removed.");
        }
        Ok(())
    }

    /// Only for SSH from the panel. Visitors, other servers and people signing in use the saved address.
    pub fn ssh_address(&self) -> IpAddr {
        if self.runs_panel {
            std::net::Ipv4Addr::LOCALHOST.into()
        } else {
            self.ip_address
        }
    }

    pub fn known_status(&self) -> ServerStatus {
        if self.role == ServerRole::Unknown || self.web_server == WebServer::Unknown {
            ServerStatus::Unknown
        } else {
            self.status
        }
    }

    pub fn known(&self) -> bool {
        self.known_status() != ServerStatus::Unknown
    }

    pub(crate) fn ensure_known(&self) -> laravel::Result<()> {
        if !self.known() {
            return Err(laravel::Error::msg(Self::UNKNOWN));
        }
        Ok(())
    }

    pub(crate) async fn set_provider(&mut self, choice: Option<Provider>) -> laravel::Result<()> {
        if let Some(provider) = choice
            && provider != self.provider
        {
            laravel::model::update!(self { provider }).await?;
        }
        Ok(())
    }

    fn known_settings() -> db::Condition {
        Self::role.is_in(
            ServerRole::VARIANTS
                .iter()
                .copied()
                .filter(|role| *role != ServerRole::Unknown),
        ) & Self::web_server.is_in(
            WebServer::VARIANTS
                .iter()
                .copied()
                .filter(|web| *web != WebServer::Unknown),
        )
    }

    pub(crate) fn with_status(status: ServerStatus) -> db::Condition {
        Self::known_settings() & Self::status.eq(status)
    }

    pub(crate) fn known_names() -> db::Condition {
        Self::known_settings()
            & Self::status.is_in(
                ServerStatus::VARIANTS
                    .iter()
                    .copied()
                    .filter(|status| *status != ServerStatus::Unknown),
            )
    }

    pub(crate) fn known_ids() -> db::Builder {
        Self::query().filter(Self::known_names()).select_column(Self::id)
    }

    pub(crate) fn database_site_ids() -> db::Builder {
        Site::query()
            .filter(
                Site::database_server_id.is_in(Self::known_ids())
                    | (Site::database_server_id.is_null() & Site::server_id.is_in(Self::known_ids())),
            )
            .select_column(Site::id)
    }

    pub(crate) fn sites_for_work(&self) -> Builder<Site> {
        self.sites().filter(Site::known_runtime())
    }

    pub(crate) fn work_sites() -> Builder<Site> {
        Site::query().filter(Site::server_id.is_in(Self::known_ids()))
    }

    /// Setup and deployment can also change the site's database.
    pub(crate) fn setup_sites() -> Builder<Site> {
        Self::work_sites()
            .filter(Site::database_server_id.is_null() | Site::database_server_id.is_in(Self::known_ids()))
    }

    pub(crate) fn deploy_site_ids() -> db::Builder {
        Self::setup_sites()
            .filter(Site::id.is_not_in(super::SiteMove::sites()))
            .filter(Site::known_runtime())
            .select_column(Site::id)
    }

    pub(crate) async fn unknown_for(&self, site: &Site) -> laravel::Result<Option<&'static str>> {
        if !self.known() {
            return Ok(Some(Self::UNKNOWN));
        }
        if let Some(id) = site.database_server_id
            && !Self::query()
                .filter(Self::id.eq(id) & Self::known_names())
                .exists()
                .await?
        {
            return Ok(Some(
                "This panel does not recognise the database server settings. Update the panel first.",
            ));
        }
        Ok(None)
    }

    pub(crate) fn site_ids() -> db::Builder {
        Self::work_sites().select_column(Site::id)
    }

    /// The team's servers, or those whose own project is `project_id`.
    pub fn in_project(team_id: u64, project_id: Option<u64>) -> Builder<Self> {
        let servers = Self::query().filter(Self::team_id.eq(team_id));
        match project_id {
            Some(id) => servers.filter(Self::project_id.eq(id)),
            None => servers,
        }
    }

    /// Like [`Self::in_project`], with the servers that run its sites, whichever project they are in.
    pub fn serving_project(team_id: u64, project_id: Option<u64>) -> Builder<Self> {
        let servers = Self::query().filter(Self::team_id.eq(team_id));
        match project_id {
            Some(id) => servers.filter(
                Self::project_id.eq(id)
                    | Self::id.is_in(Site::in_project(team_id, project_id).select_column(Site::server_id)),
            ),
            None => servers,
        }
    }

    /// It is set up and its host key is known: from then on its page has parts.
    pub fn settled(&self) -> bool {
        self.known_status() == ServerStatus::Ready && self.host_key.is_some()
    }

    pub fn unreachable_since(&self) -> Option<Timestamp> {
        self.metrics_failed_at
            .filter(|_| self.known_status() == ServerStatus::Ready && self.metrics_failures >= 2)
    }

    pub(crate) const NO_ANSWER: &str = "does not answer now";

    pub(crate) fn unreachable_refusal(&self) -> Option<String> {
        self.unreachable_since()
            .map(|_| format!("{} {}. Try again when it does.", self.name, Self::NO_ANSWER))
    }

    /// How far its next check is. A result moves [`Self::next_metrics_at`] into the future.
    pub fn check_state(&self) -> CheckState {
        let now = laravel::now();
        match self.next_metrics_at {
            Some(at) if at > now.timestamp() => CheckState::Planned,
            Some(at) if at > now.minus((CHECK_LOCK_MINUTES + 1).minutes()).timestamp() => CheckState::Running,
            _ => CheckState::Late,
        }
    }

    /// Its name while it does not answer.
    pub fn silent_name(&self) -> Option<String> {
        self.unreachable_since().map(|_| self.name.clone())
    }

    /// The servers for which [`Self::unreachable_since`] has a time.
    pub fn unreachable_ids() -> laravel::db::Builder {
        Self::query()
            .filter(Self::metrics_failed_at.is_not_null())
            .filter(Self::with_status(ServerStatus::Ready) & Self::metrics_failures.ge(2))
            .select_column(Self::id)
    }

    /// The addresses a domain can lead to. An IPv6 address nobody reaches would only break the site for
    /// some visitors, so it is suggested once it answers. IPv4 is what most visitors need, so it is left
    /// out only when it is known not to answer.
    pub fn public_addresses(&self) -> Addresses {
        let suggested = self.second_ip_address.filter(|address| match address {
            IpAddr::V4(_) => self.second_ip_answers != Some(false),
            IpAddr::V6(_) => self.second_ip_answers == Some(true),
        });
        Addresses::new(
            std::iter::once(self.ip_address).chain(suggested).collect(),
            self.second_ip_address.into_iter().collect(),
        )
    }

    pub fn adding_root_key(&self) -> bool {
        self.root_key_started_at
            .is_some_and(|at| at.plus(5.minutes()).is_future())
    }

    /// Its setup is in the queue and no worker has taken it yet.
    pub fn setup_waits(&self) -> bool {
        self.known_status() == ServerStatus::Provisioning && !self.maintenance_claimed
    }

    pub(crate) fn agent_for_settings(&self, added: Option<DatabaseKind>) -> (u64, u64, u64) {
        let mut version = sokmo_engine::agent::REQUIRED_AGENT;
        if self.runs_panel {
            version = version.max((0, 23, 0));
        }
        if self.role.can_create_site() && self.web_server != WebServer::Caddy {
            version = version.max(sokmo_engine::agent::WEB_SERVER_AGENT);
        }
        if self.role != ServerRole::App && self.postgres_version < 17 {
            version = version.max(sokmo_engine::agent::OLDER_POSTGRES_AGENT);
        }
        if let Some(kind) = added {
            version = version.max(agent_for(kind));
        }
        version
    }

    pub async fn required_agent(&self) -> laravel::Result<(u64, u64, u64)> {
        let mut version = self.required_agent_for_databases().await?;
        let added = ServerDatabase::on(self.id).await?;
        version = version.max(self.agent_for_settings(added.as_ref().map(ServerDatabase::program)));
        if self.role.can_create_site() {
            let sites = Site::query().filter(Site::server_id.eq(self.id));
            let queues: Vec<Json<Vec<String>>> = sites.pluck(Site::queues).await?;
            let needed = queues.iter().filter_map(|queues| agent_for_queues(queues)).max();
            version = version.max(needed.unwrap_or_default());
            let horizon = Site::server_id.eq(self.id) & Site::horizon.eq(true);
            if Site::query().filter(horizon).exists().await? {
                version = version.max(sokmo_engine::redis::REDIS_AGENT);
            }
        }
        let told = Site::arrival.ne(Json(Arrival::Direct)) | Site::arrival_reset.eq(true);
        let behind = Site::server_id.eq(self.id) & told;
        if Site::query().filter(behind).exists().await? {
            version = version.max(ARRIVAL_AGENT);
        }
        // Off counts too, until the server has it.
        let sent = Site::protection_sent.is_not_null() & Site::protection_sent.ne(Some(Json(Box::default())));
        let told = Site::protection_mode.ne(ProtectionMode::Off) | sent | Site::protection_unsure.eq(true);
        let protected = Site::server_id.eq(self.id) & told;
        if self.role.can_create_site() && Site::query().filter(protected).exists().await? {
            return Ok(version.max(sokmo_engine::protection::PROTECTION_AGENT));
        }
        let php = Site::server_id.eq(self.id) & Site::runtime.eq(Runtime::Php);
        if self.role.can_create_site() && Site::query().filter(php).exists().await? {
            return Ok(version.max(sokmo_engine::agent::PHP_AGENT));
        }
        Ok(version)
    }

    async fn required_agent_for_databases(&self) -> laravel::Result<(u64, u64, u64)> {
        let placement = if self.role == ServerRole::Database {
            Site::database_server_id.eq(self.id)
        } else {
            Site::server_id.eq(self.id)
        };
        if Site::query()
            .filter(placement & Site::database_network.eq("public"))
            .exists()
            .await?
        {
            return Ok(sokmo_engine::agent::DATABASE_TLS_AGENT);
        }
        if self.role == ServerRole::Database
            && Site::query()
                .filter(Site::database_server_id.eq(self.id))
                .exists()
                .await?
        {
            return Ok(sokmo_engine::agent::REMOTE_DATABASE_AGENT);
        }
        if self.role.can_create_site() {
            // Database-less accounts need 0.8.1 to disable forwarding while keeping shell access.
            let keys = SiteSshKey::query().select_column(SiteSshKey::site_id);
            let has_access = Site::id.is_in(keys) | Site::ssh_keys_synced_version.lt(Site::ssh_keys_version);
            let needs_tunnel_rules = Site::database_server_id.is_not_null() | (Site::database.eq("none") & has_access);
            if self.sites().filter(needs_tunnel_rules).exists().await? {
                return Ok(sokmo_engine::agent::DATABASE_TUNNEL_AGENT);
            }
        }
        self.role.required_agent()
    }

    pub fn claimed_by(&self, user_id: u64, fingerprint: &str) -> bool {
        let mut claims = self.claimed_root_keys.iter();
        claims.any(|claim| claim.user_id == user_id && claim.fingerprint == fingerprint)
    }

    pub fn has_root_key(&self, token: Option<&ConnectToken>, fingerprint: &str) -> bool {
        self.verified_root_keys.iter().any(|key| key == fingerprint)
            || token
                .and_then(|token| token.report.as_ref())
                .and_then(|report| report["facts"]["root_keys"].as_array())
                .is_some_and(|keys| keys.iter().any(|key| key == fingerprint))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimedKey {
    pub user_id: u64,
    pub fingerprint: String,
}

/// One provisioning step's latest run: its status, output and duration...
#[model]
pub struct ProvisionStep {
    pub id: u64,
    pub server_id: u64,
    pub position: i16,
    pub key: String,
    pub label: String,
    pub command: String,
    #[default]
    pub status: StepStatus,
    #[default]
    pub output: String,
    pub started_at: Option<Timestamp>,
    pub duration_ms: Option<i32>,
    /// Setup restarted the server in this step, or did so in an earlier run.
    #[default]
    pub restarts: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub server: BelongsTo<Server>,
}

/// So long the queue takes no second check of a server, unless the first ends before. The schedule looks every minute,
/// so it can start one a minute after it is due.
pub const CHECK_LOCK_MINUTES: i64 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    Planned,
    /// It is due, so a worker has it or gets it in a moment.
    Running,
    /// It may still run or wait. From now on the schedule can start the next one.
    Late,
}

/// The last durable step of an unfinished enrollment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum AgentPhase {
    KeyStored,
    Bootstrapped,
    Verified,
    #[serde(other)]
    Unknown,
}

impl AgentPhase {
    pub(crate) fn known(phase: &Option<Self>) -> bool {
        *phase != Some(Self::Unknown)
    }
}

impl Server {
    /// Whether Sokmo works through its agent there. Backups need it.
    pub fn on_agent(&self) -> bool {
        self.ssh_user == sokmo_engine::agent::USER
    }

    pub(crate) fn checks_agent(&self) -> bool {
        self.known_status() == ServerStatus::Ready
            && self.on_agent()
            && !self.switching_agent
            && self.agent_phase.is_none()
            && self.metrics_failures == 0
            && self.metrics_error.is_none()
            && self.down_alerted_at.is_none()
    }

    /// One failed SSH check does not end it. When SSH stays away, the alert of the server says more.
    pub(crate) fn agent_silent(&self) -> bool {
        self.on_agent() && self.down_alerted_at.is_none() && self.metric_alerts.agent_silent()
    }

    /// Whether it answers and does not let Sokmo's own user in. Then a person puts the key back. A refusal of the
    /// setup key for root says nothing about the agent's key.
    pub(crate) fn refuses_key(&self) -> bool {
        self.on_agent()
            && self.unreachable_since().is_some()
            && self.metrics_error.as_deref().is_some_and(|error| {
                !error.contains("root@") && ConnectionProblem::of(error) == ConnectionProblem::KeyRefused
            })
    }

    /// What a person reads while the agent speaks a newer protocol than this panel: its answers can mean something
    /// else than the panel takes from them. Nothing but the version check goes to it then, see
    /// [`Connection`](crate::services::remote::Connection).
    pub fn newer_agent(&self) -> Option<String> {
        let protocol = self.agent_protocol.filter(|_| self.on_agent())?;
        (i64::from(protocol) > i64::from(sokmo_engine::agent::PROTOCOL)).then(|| newer_note(&self.name))
    }

    pub(crate) fn knows_agent_phase(&self) -> bool {
        AgentPhase::known(&self.agent_phase)
    }

    /// Recovery cannot clear an unfamiliar switch. Its worker still has the same deadline.
    pub(crate) fn switch_holds_work(&self) -> bool {
        let limit = crate::actions::recovery::PROVISION_LOST_AFTER_MINUTES;
        self.switching_agent
            && (self.status == ServerStatus::Provisioning
                || self.knows_agent_phase()
                || self
                    .agent_switch_started_at
                    .is_none_or(|at| at >= laravel::now().minus(limit.minutes()).timestamp()))
    }

    pub(crate) fn switch_holds_maintenance(&self) -> bool {
        self.switch_holds_work() || (self.agent_phase.is_some() && self.knows_agent_phase())
    }

    pub(crate) fn check_agent_phase(&self) -> laravel::Result<()> {
        if !self.knows_agent_phase() {
            laravel::validation::invalid!(server => "The agent switch is at an unknown step. Update Sokmo to continue.");
        }
        Ok(())
    }

    pub fn can_switch_agent(&self) -> bool {
        self.knows_agent_phase()
            && self.known_status() == ServerStatus::Ready
            && (self.ssh_user == "root" || self.agent_phase == Some(AgentPhase::Verified))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ServerRole {
    #[default]
    AppDatabase,
    App,
    Database,
    #[serde(other)]
    Unknown,
}

impl ServerRole {
    pub fn provisioning(self) -> laravel::Result<sokmo_engine::provision::ProvisionRole> {
        use sokmo_engine::provision::ProvisionRole;
        match self {
            Self::AppDatabase => Ok(ProvisionRole::AppDatabase),
            Self::App => Ok(ProvisionRole::App),
            Self::Database => Ok(ProvisionRole::Database),
            Self::Unknown => Err(laravel::Error::msg(Server::UNKNOWN)),
        }
    }

    pub fn required_agent(self) -> laravel::Result<(u64, u64, u64)> {
        Ok(match self {
            Self::AppDatabase => sokmo_engine::agent::REQUIRED_AGENT,
            Self::Unknown => return Err(laravel::Error::msg(Server::UNKNOWN)),
            // App servers run sites only with agent 0.8.0, which drops the 0.7.5 guard.
            Self::App => sokmo_engine::agent::REQUIRED_AGENT.max(sokmo_engine::agent::REMOTE_DATABASE_AGENT),
            Self::Database => sokmo_engine::agent::REQUIRED_AGENT.max((0, 7, 5)),
        })
    }

    pub fn can_create_site(self) -> bool {
        matches!(self, Self::App | Self::AppDatabase)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum WebServer {
    #[default]
    Caddy,
    Nginx,
    #[serde(other)]
    Unknown,
}

impl WebServer {
    /// The one for a new server when nobody picks. `Default` stays Caddy: it stands for the servers from
    /// before there was a choice.
    pub fn suggested() -> Self {
        Self::Nginx
    }

    /// What a server with `role` keeps of the choice. One without sites has no web server.
    pub fn on(self, role: ServerRole) -> Self {
        if role.can_create_site() { self } else { Self::default() }
    }

    pub fn engine(self) -> laravel::Result<sokmo_engine::WebServer> {
        match self {
            Self::Caddy => Ok(sokmo_engine::WebServer::Caddy),
            Self::Nginx => Ok(sokmo_engine::WebServer::Nginx),
            Self::Unknown => Err(laravel::Error::msg(Server::UNKNOWN)),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Digitalocean,
    Hetzner,
    Aws,
    Vultr,
    Akamai,
    Google,
    Upcloud,
    Hostinger,
    Contabo,
    Ovh,
    Alibaba,
    #[default]
    Custom,
    #[serde(untagged)]
    Unknown(String),
}

impl Provider {
    pub(crate) fn named(name: String) -> Option<Self> {
        serde_json::from_value(name.into())
            .ok()
            .filter(|provider| !matches!(provider, Self::Unknown(_)))
    }

    pub(crate) fn choice(name: String) -> laravel::Result<Self> {
        let Some(provider) = Self::named(name) else {
            laravel::validation::invalid!(provider => "Unknown provider. Choose one from the list.");
        };
        Ok(provider)
    }
}

impl db::Decode for Provider {
    fn decode(row: &db::Row, index: usize) -> laravel::Result<Self> {
        let name: String = row.try_get(index)?;
        Ok(serde_json::from_value(name.into())?)
    }
}

impl From<Provider> for db::Value<'_> {
    fn from(provider: Provider) -> Self {
        Self::__enum(provider)
    }
}

impl From<&Provider> for db::Value<'_> {
    fn from(provider: &Provider) -> Self {
        Self::__enum(provider)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ServerStatus {
    /// Saved, waiting for the SSH key.
    Waiting,
    Provisioning,
    Ready,
    Failed,
    #[serde(other)]
    Unknown,
}

pub struct ServerPolicy;

#[policy]
impl ServerPolicy {
    pub async fn view(user: &User, server: &Server) -> laravel::Result<Access> {
        team_access(user, server.team_id, TeamRole::can_view).await
    }

    pub async fn create(user: &User) -> laravel::Result<Access> {
        team_access(user, user.current_team_id, TeamRole::can_manage).await
    }

    pub async fn provision(user: &User, server: &Server) -> laravel::Result<Access> {
        team_access(user, server.team_id, TeamRole::can_manage).await
    }

    /// To say that something about its security stays as it is.
    pub async fn accept_risk(user: &User, server: &Server) -> laravel::Result<Access> {
        team_access(user, server.team_id, TeamRole::can_manage).await
    }

    pub async fn pin_host_key(user: &User, server: &Server) -> laravel::Result<Access> {
        team_access(user, server.team_id, |role| role == TeamRole::Owner).await
    }

    pub async fn confirm_report(user: &User, server: &Server) -> laravel::Result<Access> {
        team_access(user, server.team_id, |role| role == TeamRole::Owner).await
    }

    pub async fn add_root_key(user: &User, server: &Server) -> laravel::Result<Access> {
        team_access(user, server.team_id, |role| role == TeamRole::Owner).await
    }

    pub async fn delete(user: &User, server: &Server) -> laravel::Result<Access> {
        team_access(user, server.team_id, TeamRole::can_manage).await
    }
}

#[factory(Server)]
pub struct ServerFactory;

impl ServerFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Server> {
        let ip_address = fake.ipv4().parse::<IpAddr>().unwrap_or(IpAddr::from([192, 0, 2, 1]));

        let keys = crate::services::ssh_keys::generate("sokmo@test").expect("generate server key");

        create!(Server {
            ssh_private_key: keys.private_key,
            ssh_public_key: keys.public_key,
            team: Team::factory(),
            name: format!("{}-{}", fake.word(), fake.number(1..=9)),
            ip_address,
            provider: Provider::Custom,
            size_label: "2 GB · 1 vCPU",
            status: ServerStatus::Ready,
            provision_step: PROVISION_STEPS.len() as i16,
        })
    }

    pub fn provisioning(self, step: i16) -> Self {
        self.state(move |server, _| server.status(ServerStatus::Provisioning).provision_step(step))
    }
}
