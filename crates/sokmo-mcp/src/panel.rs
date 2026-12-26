//! The panel operations the MCP tools call, and the data they return.
//!
//! The backend implements [`PanelApi`] over its database and the deploy engine. Every method
//! receives the [`Caller`], so an implementation must scope each query to `caller.team_id` and
//! answer [`PanelError::NotFound`] for records of other teams.
//!
//! Keep credentials out of tool results except the requested one-time install command.

use std::collections::BTreeMap;
use std::error::Error as StdError;
use std::future::Future;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::scope::Scope;

/// Who is calling: the team and token behind a verified Bearer token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    /// The team that owns the token. Every read and write is limited to this team.
    pub team_id: i64,
    /// The token's name, shown as the actor in the audit log and on deployments.
    pub token_name: String,
    /// The token's scope.
    pub scope: Scope,
    /// The only sites the token may reach, or `None` for every site of the team.
    pub sites: Option<Vec<i64>>,
}

impl Caller {
    /// Whether the token may reach the site.
    #[must_use]
    pub fn may_reach(&self, site_id: i64) -> bool {
        self.sites.as_ref().is_none_or(|sites| sites.contains(&site_id))
    }
}

/// The largest number of journal lines [`PanelApi::app_log`] is asked for.
pub const MAX_APP_LOG_LINES: u32 = 500;

/// The web server in front of a server's sites.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum WebServer {
    /// Has HTTP/3, and certificates built in.
    Caddy,
    /// From nginx.org. Fast and light, and the default.
    #[default]
    Nginx,
}

/// What `create_connect_command` takes.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewServer {
    /// nginx (default) or caddy. It cannot be changed after the setup.
    #[serde(default)]
    pub web_server: WebServer,
}

/// Treat the command as a one-time credential. Never log it.
#[derive(Serialize, JsonSchema)]
pub struct ConnectCommand {
    /// Run this command on the new host with curl.
    pub command: String,
    /// Alternative for hosts without curl. Uses the same one-time token.
    pub wget_command: String,
    /// Expiration time in UTC.
    pub expires_at: String,
}

/// How an environment key can be accessed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum EnvType {
    /// Readable by admins on demand.
    Config,
    /// Write-only.
    Secret,
}

/// Metadata safe to list.
#[derive(Serialize, JsonSchema)]
pub struct EnvKey {
    /// Environment variable name.
    pub key: String,
    /// Access level.
    #[serde(rename = "type")]
    pub kind: EnvType,
}

/// A key that was changed, and what the site does with it.
#[derive(Serialize, JsonSchema)]
pub struct EnvSaved {
    #[serde(flatten)]
    pub key: EnvKey,
    /// The site restarts, and then its health path is checked.
    pub restarts: bool,
}

/// Environment inventory, without values.
#[derive(Serialize, JsonSchema)]
pub struct EnvList {
    /// Keys in file order.
    pub keys: Vec<EnvKey>,
}

/// A single audited Config read.
#[derive(Serialize, JsonSchema)]
pub struct EnvValue {
    /// The literal value without dotenv quoting.
    pub value: String,
}

/// Change one key.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetEnv {
    /// Restart a deployed site's units and check health after writing. Defaults to false. A new `DATABASE_URL`
    /// always restarts a deployed site whose managed database is on another server.
    #[serde(default)]
    pub restart: bool,
    /// Only for `APP_KEY`, and only when a person agreed: the app can't read any more what it encrypted with the key
    /// that it has. Without it the answer names the value to send, which counts only for that key.
    pub replace_app_key: Option<String>,
    /// Site from list_sites.
    pub site_id: i64,
    /// Uppercase variable name.
    pub key: String,
    /// Required except when making an existing Config key Secret.
    pub value: Option<String>,
    /// Defaults to Secret for existing secrets, sensitive names and credential URLs.
    #[serde(rename = "type")]
    pub kind: Option<EnvType>,
}

/// Snapshot of the queue tables in the site's database, with no raw payloads.
#[derive(Serialize, Deserialize, JsonSchema)]
pub struct QueueStatus {
    pub state: QueueState,
    /// The app's queue connection, from QUEUE_CONNECTION. Null when only the app can read the value.
    #[serde(default)]
    pub connection: Option<String>,
    /// Where that connection keeps its jobs. Only jobs in the site's database are counted in `queues`.
    #[serde(default)]
    pub driver: QueueDriver,
    /// QUEUE_CONNECTION was saved, and the running app still has the value from before.
    #[serde(default)]
    pub waits_for_restart: bool,
    /// Whether `failed` is what the app uses. Unless it is `here`, an empty list proves nothing and no job can be
    /// retried or deleted through Sokmo.
    #[serde(default)]
    pub failed_store: FailedStore,
    /// The tables that the database does not have: `jobs`, `failed_jobs`. Empty with the state `missing` when the agent
    /// of the database's server is older than 0.17.0: then one of them can be there.
    #[serde(default)]
    pub missing_tables: Vec<String>,
    /// Where all failed jobs came from, not only the latest 50. Null when there are too many places, or when the agent
    /// is too old to say it.
    #[serde(default)]
    pub origins: Option<Vec<JobOrigin>>,
    pub queues: Vec<QueueCounts>,
    pub failed: Vec<FailedJob>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QueueState {
    Ready,
    Missing,
    Unsupported,
}

/// What Laravel's own queue connections do with a job.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QueueDriver {
    /// In the site's database.
    #[default]
    Database,
    /// Runs it at once, inside the request. No worker gets it.
    Sync,
    /// Runs it in the same process right after the request. No worker gets it.
    Deferred,
    /// Runs it in a process of its own right after the request. No worker gets it.
    Background,
    /// Throws it away.
    Discard,
    /// In the first of several connections that takes it. Workers read only the first one.
    Failover,
    Sqs,
    Redis,
    Beanstalkd,
    /// A connection of the app's own.
    Other,
}

impl QueueDriver {
    /// Whether a worker gets the jobs.
    pub const fn has_workers(self) -> bool {
        !matches!(self, Self::Sync | Self::Deferred | Self::Background | Self::Discard)
    }
}

/// Where the app records its failed jobs, as far as its environment says it. The surest stands last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FailedStore {
    /// In the table `failed_jobs` of the site's database, which is what Sokmo reads.
    Here,
    /// Only the app can tell.
    #[default]
    Unknown,
    /// In another table, another database or no database.
    Elsewhere,
}

/// A place that a retry puts a failed job back into.
#[derive(Serialize, Deserialize, JsonSchema)]
pub struct JobOrigin {
    #[serde(default)]
    pub connection: Option<String>,
    pub queue: String,
}

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct QueueCounts {
    pub queue: String,
    pub pending: u64,
    pub reserved: u64,
    pub failed: u64,
    pub oldest_seconds: Option<u64>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct FailedJob {
    pub job_id: String,
    pub name: String,
    /// The connection that it came from. A retry puts it back there, so it waits for ever when no worker reads that one.
    #[serde(default)]
    pub connection: Option<String>,
    pub queue: String,
    pub failed_at: String,
    pub error: String,
}

#[derive(Serialize, JsonSchema)]
pub struct JobRetried {
    pub site_id: i64,
    pub job_id: String,
}

/// History measured back from the time of the call.
#[derive(Clone, Copy, Default, Deserialize, Serialize, JsonSchema)]
pub enum MetricsWindow {
    #[default]
    #[serde(rename = "1h")]
    Hour,
    #[serde(rename = "24h")]
    Day,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MeasurementStatus {
    Fresh,
    Stale,
    Missing,
}

#[derive(Serialize, JsonSchema)]
pub struct MetricPoint {
    pub captured_at: String,
    /// One-minute load as a percentage of CPU count, capped at 100.
    pub cpu_percent: Option<f32>,
    pub mem_used_percent: Option<i16>,
    /// The fuller of / and /home.
    pub disk_used_percent: Option<i16>,
    pub load_1m: Option<f64>,
    pub uptime_seconds: Option<i64>,
}

#[derive(Serialize, JsonSchema)]
pub struct MetricsSnapshot {
    #[serde(flatten)]
    pub point: MetricPoint,
    pub cpus: Option<i32>,
    pub load_5m: Option<f64>,
    pub load_15m: Option<f64>,
    pub mem_total_bytes: Option<i64>,
    pub mem_used_bytes: Option<i64>,
    pub mem_available_bytes: Option<i64>,
    pub root_total_bytes: Option<i64>,
    pub root_used_bytes: Option<i64>,
    pub root_free_bytes: Option<i64>,
    pub home_total_bytes: Option<i64>,
    pub home_used_bytes: Option<i64>,
    pub home_free_bytes: Option<i64>,
    pub home_same_fs: Option<bool>,
}

#[derive(Serialize, JsonSchema)]
pub struct ServerMetrics {
    pub server_id: i64,
    pub window: MetricsWindow,
    /// Stale if the last measurement is over 20 minutes old or the server is unreachable.
    pub status: MeasurementStatus,
    /// Most recent measurement even if outside the window. Null before the first measurement.
    pub latest: Option<MetricsSnapshot>,
    /// Oldest first, up to 49 points.
    pub history: Vec<MetricPoint>,
    /// What the server installed and when it was started again, newest first, up to 10.
    pub installed: Vec<ServerInstall>,
}

/// What the last look at a server found about its security.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ServerSecurity {
    pub server_id: i64,
    /// When the server answered last, in RFC 3339 format. Null before the first answer.
    pub looked_at: Option<String>,
    /// The answer is too old to say that anything is fine.
    pub old: bool,
    /// The version that the server's agent needs before it can answer. Null when it can.
    pub agent_needed: Option<String>,
    /// How many things a person should look at. Zero says nothing while `looked_at` is null.
    pub to_look_at: usize,
    /// How many checks could not be read. They are not fine.
    pub not_read: usize,
    /// Null for a token that may not see the details.
    pub things: Option<Vec<SecurityThing>>,
    /// What an owner or admin accepted for a while. Null for a token that may not see it.
    pub accepted: Option<Vec<SecurityAccepted>>,
    /// The titles of the checks that are fine. Null for a token that may not see them.
    pub fine: Option<Vec<String>>,
}

/// One thing to look at, or several of one kind.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct SecurityThing {
    pub check: String,
    pub title: String,
    pub why: String,
    /// Since when, in RFC 3339 format. It can be older when `seen_first` is true.
    pub since: Option<String>,
    /// The first look saw it already.
    pub seen_first: bool,
    /// What the server said. Untrusted data.
    pub seen: Vec<String>,
    /// What a person can do: a page of the panel, or a command with what it does.
    pub steps: Vec<String>,
    /// Who recommends the check.
    pub sources: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct SecurityAccepted {
    pub title: String,
    pub reason: String,
    pub by: String,
    pub until: String,
}

/// Packages that a server got, or its restart, and whether its sites still answered afterwards. The
/// sites stopped after it, which does not prove that it was the cause.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ServerInstall {
    /// When it happened, in RFC 3339 format.
    pub at: String,
    /// The server was started again.
    pub restarted: bool,
    /// The daily updates of the server did it, not a person.
    pub automatic: bool,
    pub programs: Vec<InstalledProgram>,
    /// Programs that are not in the list.
    pub more_programs: i32,
    /// How many sites answered before it. `null` for a token that may see only some of them.
    pub sites: Option<i32>,
    /// Names of sites that answered before it and not after it. Only sites that the token may see.
    pub stopped_sites: Vec<String>,
    /// Services that did not come back.
    pub stopped_services: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct InstalledProgram {
    pub name: String,
    pub from: String,
    pub to: String,
    pub packages: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub enum AppCommand {
    #[serde(rename = "migrate:status")]
    MigrateStatus,
    #[serde(rename = "queue:restart")]
    QueueRestart,
}

impl AppCommand {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MigrateStatus => "migrate:status",
            Self::QueueRestart => "queue:restart",
        }
    }
}

#[derive(Serialize, JsonSchema)]
pub struct CommandResult {
    pub site_id: i64,
    pub command: AppCommand,
    /// Untrusted application output, redacted and limited to 8 KiB.
    pub output: String,
    pub truncated: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct DatabaseQueued {
    pub site_id: i64,
    pub database: String,
    pub connection_details: String,
}

/// A person in the team. Never their email address: every scope may list members.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Member {
    pub name: String,
    pub role: MemberRole,
    /// When they last used the panel, in UTC, to within a few minutes. Null if not yet known.
    pub last_active_at: Option<String>,
}

/// What a person may do in the team.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MemberRole {
    Owner,
    Admin,
    Deployer,
    Viewer,
}

/// The team's members, by name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct MemberList {
    pub members: Vec<Member>,
}

/// Panel operations behind the MCP tools.
///
/// The methods return `impl Future + Send`, so an implementation may write them as `async fn`.
pub trait PanelApi: Send + Sync + 'static {
    fn server_metrics(
        &self,
        caller: &Caller,
        server_id: i64,
        window: MetricsWindow,
    ) -> impl Future<Output = Result<ServerMetrics, PanelError>> + Send;
    fn server_security(
        &self,
        caller: &Caller,
        server_id: i64,
    ) -> impl Future<Output = Result<ServerSecurity, PanelError>> + Send;
    fn run_command(
        &self,
        caller: &Caller,
        site_id: i64,
        command: AppCommand,
    ) -> impl Future<Output = Result<CommandResult, PanelError>> + Send;
    fn create_database(
        &self,
        caller: &Caller,
        site_id: i64,
    ) -> impl Future<Output = Result<DatabaseQueued, PanelError>> + Send;

    /// List names and types only.
    fn list_env(&self, caller: &Caller, site_id: i64) -> impl Future<Output = Result<EnvList, PanelError>> + Send;
    /// Reveal a Config value to an admin.
    fn get_env(
        &self,
        caller: &Caller,
        site_id: i64,
        key: &str,
    ) -> impl Future<Output = Result<EnvValue, PanelError>> + Send;
    /// Store a key, returning only its metadata.
    fn set_env(&self, caller: &Caller, input: SetEnv) -> impl Future<Output = Result<EnvSaved, PanelError>> + Send;

    /// Search installation repositories.
    fn list_repositories(
        &self,
        caller: &Caller,
        search: &str,
    ) -> impl Future<Output = Result<RepositoryList, PanelError>> + Send;
    /// List the team's branches.
    fn list_branches(
        &self,
        caller: &Caller,
        repository: &str,
    ) -> impl Future<Output = Result<BranchList, PanelError>> + Send;
    /// Say what the app in a repository is.
    fn inspect_repository(
        &self,
        caller: &Caller,
        repository: &str,
        branch: Option<&str>,
        folder: Option<&str>,
    ) -> impl Future<Output = Result<RepositoryApp, PanelError>> + Send;
    /// Compare A and AAAA answers with a team server.
    fn dns_status(
        &self,
        caller: &Caller,
        server_id: i64,
        domain: &str,
    ) -> impl Future<Output = Result<DnsStatus, PanelError>> + Send;
    /// How the sites of a server reach their own PostgreSQL.
    fn server_tuning(
        &self,
        caller: &Caller,
        server_id: i64,
    ) -> impl Future<Output = Result<ServerTuning, PanelError>> + Send;
    /// Change that, or go back.
    fn apply_server_tuning(
        &self,
        caller: &Caller,
        input: ApplyTuning,
    ) -> impl Future<Output = Result<ServerTuning, PanelError>> + Send;
    /// Change what visitors of a server without a site get.
    fn set_visitors(
        &self,
        caller: &Caller,
        input: SetVisitors,
    ) -> impl Future<Output = Result<Visitors, PanelError>> + Send;
    /// Change how visitors arrive at a site.
    fn set_arrival(
        &self,
        caller: &Caller,
        input: SetArrival,
    ) -> impl Future<Output = Result<Arrival, PanelError>> + Send;
    /// What the web server of a site refuses.
    fn get_protection(
        &self,
        caller: &Caller,
        site_id: i64,
    ) -> impl Future<Output = Result<Protection, PanelError>> + Send;
    /// Change what the web server of a site refuses.
    fn set_protection(
        &self,
        caller: &Caller,
        input: SetProtection,
    ) -> impl Future<Output = Result<Protection, PanelError>> + Send;
    /// Where a site is built, and how its last build went.
    fn get_build(&self, caller: &Caller, site_id: i64) -> impl Future<Output = Result<Build, PanelError>> + Send;
    /// Change where a site is built.
    fn set_build(&self, caller: &Caller, input: SetBuild) -> impl Future<Output = Result<Build, PanelError>> + Send;
    /// Queue a site's setup.
    fn create_site(
        &self,
        caller: &Caller,
        site: NewSite,
    ) -> impl Future<Output = Result<SiteCreated, PanelError>> + Send;
    /// Create a draft that takes its name from the hostname on first contact.
    fn create_connect_command(
        &self,
        caller: &Caller,
        server: NewServer,
    ) -> impl Future<Output = Result<ConnectCommand, PanelError>> + Send;

    /// The team's servers.
    fn list_servers(&self, caller: &Caller) -> impl Future<Output = Result<Vec<Server>, PanelError>> + Send;

    /// The team's sites, or only those on `server_id`.
    fn list_sites(
        &self,
        caller: &Caller,
        server_id: Option<i64>,
    ) -> impl Future<Output = Result<Vec<Site>, PanelError>> + Send;

    /// The people in the team.
    fn list_members(&self, caller: &Caller) -> impl Future<Output = Result<MemberList, PanelError>> + Send;

    fn queue_status(
        &self,
        caller: &Caller,
        site_id: i64,
    ) -> impl Future<Output = Result<QueueStatus, PanelError>> + Send;
    fn retry_failed_job(
        &self,
        caller: &Caller,
        site_id: i64,
        job_id: &str,
    ) -> impl Future<Output = Result<JobRetried, PanelError>> + Send;

    /// One site in detail.
    fn site_status(&self, caller: &Caller, site_id: i64)
    -> impl Future<Output = Result<SiteStatus, PanelError>> + Send;

    /// The steps of a deployment of the site, the latest one when `deployment_id` is `None`.
    fn deploy_log(
        &self,
        caller: &Caller,
        site_id: i64,
        deployment_id: Option<i64>,
    ) -> impl Future<Output = Result<DeployLog, PanelError>> + Send;

    /// The last `lines` lines of a unit's journal. `lines` is between 1 and
    /// [`MAX_APP_LOG_LINES`]; the tool rejects other values before calling this.
    fn app_log(
        &self,
        caller: &Caller,
        site_id: i64,
        daemon: DaemonKind,
        lines: u32,
    ) -> impl Future<Output = Result<AppLog, PanelError>> + Send;

    /// Queue a deploy of an explicit 40-character SHA as the calling agent.
    fn deploy_site(
        &self,
        caller: &Caller,
        site_id: i64,
        sha: &str,
    ) -> impl Future<Output = Result<DeploymentStarted, PanelError>> + Send;

    /// Roll back to a kept release that worked, the last one before the current release when `release_id` is
    /// `None`.
    fn rollback_site(
        &self,
        caller: &Caller,
        site_id: i64,
        release_id: Option<i64>,
    ) -> impl Future<Output = Result<DeploymentStarted, PanelError>> + Send;

    /// Restart one of the site's units.
    fn restart_daemon(
        &self,
        caller: &Caller,
        site_id: i64,
        daemon: DaemonKind,
    ) -> impl Future<Output = Result<DaemonRestarted, PanelError>> + Send;
}

/// Why a panel operation failed.
///
/// The messages of `NotAllowed`, `NotFound`, `InvalidInput` and `Conflict` are shown to the agent, so write
/// them for it and keep secrets out. `Internal` is logged but never shown: the agent sees a
/// generic message instead.
#[derive(Debug, thiserror::Error)]
pub enum PanelError {
    /// The token holder no longer has permission for this operation.
    #[error("Site not available.")]
    Denied,
    /// The same, with words that say who may do it.
    #[error("{0}")]
    NotAllowed(String),
    /// The record does not exist or belongs to another team.
    #[error("{0}")]
    NotFound(String),
    /// The arguments are not acceptable.
    #[error("{0}")]
    InvalidInput(String),
    /// The operation cannot run now, for example while another deploy of the site is running.
    #[error("{0}")]
    Conflict(String),
    /// Anything else: a database, SSH or engine failure.
    #[error("internal error: {0}")]
    Internal(#[source] Box<dyn StdError + Send + Sync>),
}

impl PanelError {
    /// Wrap an unexpected failure.
    pub fn internal(error: impl Into<Box<dyn StdError + Send + Sync>>) -> Self {
        Self::Internal(error.into())
    }

    /// The text the agent sees.
    #[must_use]
    pub fn public_message(&self) -> String {
        match self {
            Self::Denied => self.to_string(),
            Self::NotAllowed(message)
            | Self::NotFound(message)
            | Self::InvalidInput(message)
            | Self::Conflict(message) => message.clone(),
            Self::Internal(_) => "Sokmo could not finish this call because of an internal error. \
                 Try again in a moment; the team can see the details in the panel logs."
                .to_owned(),
        }
    }

    /// The kind of failure, as recorded in the audit log.
    #[must_use]
    pub const fn kind(&self) -> FailureKind {
        match self {
            Self::Denied | Self::NotAllowed(_) | Self::NotFound(_) => FailureKind::NotFound,
            Self::InvalidInput(_) => FailureKind::InvalidInput,
            Self::Conflict(_) => FailureKind::Conflict,
            Self::Internal(_) => FailureKind::Internal,
        }
    }
}

/// The kind of a failed tool call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    /// The tool name is not one of Sokmo's tools.
    UnknownTool,
    /// The arguments were rejected.
    InvalidInput,
    /// The record was not found in the caller's team.
    NotFound,
    /// The operation could not run now.
    Conflict,
    /// An internal failure.
    Internal,
}

impl FailureKind {
    /// A short name for logs and the audit log.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnknownTool => "unknown_tool",
            Self::InvalidInput => "invalid_input",
            Self::NotFound => "not_found",
            Self::Conflict => "conflict",
            Self::Internal => "internal",
        }
    }
}

/// A server's provisioning state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ServerStatus {
    /// Saved, waiting for the SSH key.
    Waiting,
    /// Sokmo is still setting the server up.
    Provisioning,
    /// The server is ready for sites.
    Ready,
    /// Provisioning failed.
    Failed,
}

/// Where a server runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    /// A `DigitalOcean` droplet created by Sokmo.
    Digitalocean,
    /// A Hetzner Cloud server.
    Hetzner,
    /// An AWS EC2 instance.
    Aws,
    /// A Vultr server.
    Vultr,
    /// An Akamai (Linode) server.
    Akamai,
    /// A Google Cloud instance.
    Google,
    /// An UpCloud server.
    Upcloud,
    /// A Hostinger server.
    Hostinger,
    /// A Contabo server.
    Contabo,
    /// An OVHcloud server.
    Ovh,
    /// An Alibaba Cloud server.
    Alibaba,
    /// A server the team brought itself.
    Custom,
}

/// A site's runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Runtime {
    /// A Laravel for Rust app.
    Rust,
    /// A Laravel for Go app.
    Go,
    /// A Laravel (PHP) app.
    Php,
}

/// A site's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SiteState {
    /// The last health check passed.
    Up,
    /// The last health check failed.
    Down,
    /// A deploy is running.
    Deploying,
    /// The site has never been deployed.
    Waiting,
    /// The last health check passed, but it is more than five minutes old: the checks stopped.
    Unchecked,
}

/// What started a deployment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    /// A push to the site's branch.
    Push,
    /// A person in the panel.
    Manual,
    /// An agent through this MCP server.
    Mcp,
}

/// A deployment's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentStatus {
    /// Waiting for its turn.
    Queued,
    /// Steps are running.
    Running,
    /// Every step finished and the health check passed.
    Succeeded,
    /// A step failed.
    Failed,
    /// The health check failed and Sokmo switched back to the previous release.
    RolledBack,
}

/// A deployment step's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    /// Not started.
    Pending,
    /// Running now.
    Running,
    /// Finished.
    Ok,
    /// Failed; the output says why.
    Failed,
    /// Not needed for this deploy.
    Skipped,
}

/// A site's systemd unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DaemonKind {
    /// The app's web server.
    Web,
    /// The queue worker.
    Worker,
    /// The scheduler.
    Scheduler,
}

impl DaemonKind {
    /// The kind's name: `web`, `worker` or `scheduler`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Worker => "worker",
            Self::Scheduler => "scheduler",
        }
    }
}

/// A server.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Server {
    /// The project name. Only attach sites to database servers in the same project.
    pub project: String,
    /// The server's id.
    pub id: i64,
    /// The server's name.
    pub name: String,
    /// The public IP address.
    pub ip_address: String,
    /// The public address of the other kind, IPv6 beside IPv4 or IPv4 beside IPv6, when it has one.
    pub second_ip_address: Option<String>,
    /// app_database, app or database. Both app roles accept sites.
    pub role: String,
    /// The database programs it has or is getting. Empty on an `app` server without one.
    pub databases: Vec<ServerDatabase>,
    /// Where it runs.
    pub provider: Provider,
    /// The size, such as `2 vCPU / 4 GB`, when known.
    pub size_label: Option<String>,
    /// The provisioning state.
    pub status: ServerStatus,
    /// The provisioning step reached, 0 to 8.
    pub provision_step: u8,
    /// What visitors get who come to the server and to none of its sites. Null on a database server.
    pub visitors: Option<Visitors>,
}

/// What visitors without a site get. Null where nobody has chosen: the web server then sends them to
/// https://, which ends in a browser error.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Visitors {
    /// When somebody opens the IP address.
    pub address: Option<VisitorAnswer>,
    /// When a domain points to the server and no site has it.
    pub domain: Option<VisitorAnswer>,
}

/// One answer for visitors without a site.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct VisitorAnswer {
    /// `page`, `site`, `send` or `nothing`.
    pub answer: VisitorChoice,
    /// The site that answers, when this token may see it.
    pub site_id: Option<i64>,
    /// Where visitors are sent.
    pub to: Option<String>,
    /// The title of the team's own page. Null on the standard page.
    pub title: Option<String>,
    /// The text under it.
    pub text: Option<String>,
    /// False while the server does not have this answer yet.
    pub applied: bool,
}

/// What visitors without a site get.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VisitorChoice {
    /// A short page that says there is no site. It has its own title and text when you give them.
    Page,
    /// One of the sites on this server. Anybody can point a domain here, and the site then shows under it.
    Site,
    /// Another address. Visitors land exactly there.
    Send,
    /// The connection closes.
    Nothing,
}

/// Which visitors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VisitorQuestion {
    /// Somebody opens the IP address of the server.
    Address,
    /// A domain points to the server, and no site has it.
    Domain,
}

/// Change what visitors without a site get.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetVisitors {
    /// Server from list_servers.
    pub server_id: i64,
    /// Which visitors. The answer for the others stays.
    pub question: VisitorQuestion,
    /// What they get.
    pub answer: VisitorChoice,
    /// Required for `site`: a site on this server, from list_sites.
    pub site_id: Option<i64>,
    /// Required for `send`: a web address with a domain, such as https://www.example.com.
    pub to: Option<String>,
    /// Only for `page`: an own title of at most 80 characters. Leave title and text out for the standard page.
    pub title: Option<String>,
    /// Only for `page`: a text of at most 400 characters. A logo that is there stays with an own page.
    pub text: Option<String>,
}

/// Which way the sites of a server get to their own PostgreSQL.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TuningChoice {
    /// Directly, over its socket.
    Use,
    /// Over the network of the machine, as before.
    Back,
}

/// Change how sites reach their own PostgreSQL.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApplyTuning {
    /// Server from list_servers.
    pub server_id: i64,
    /// The way.
    pub choice: TuningChoice,
}

/// How the sites of a server reach their own PostgreSQL. Sites are given by name.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ServerTuning {
    pub server_id: i64,
    /// They come over the network, and `use` changes them.
    pub can_change: Vec<String>,
    /// They come over the socket.
    pub direct: Vec<String>,
    /// `use` changed these before, and `back` changes them again.
    pub can_go_back: Vec<String>,
    /// They keep their address, and why.
    pub stay: Vec<TunedSite>,
    /// Why nothing can change on this server now.
    pub refused: Option<String>,
    pub last_run: Option<TuningRun>,
}

/// The last change, which can still run.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct TuningRun {
    pub direction: TuningChoice,
    /// running, done or stopped.
    pub state: String,
    /// Why it stopped, or why it waits.
    pub error: Option<String>,
    pub sites: Vec<TunedSite>,
}

/// One site.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct TunedSite {
    pub site: String,
    /// stays, waiting, checking, going_back, done, kept (its address from before is back), left_out or untouched.
    pub state: String,
    pub reason: Option<String>,
}

/// The way of visitors to a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArrivalWay {
    /// Straight to the server.
    Direct,
    /// Through Cloudflare. Sokmo knows its networks.
    Cloudflare,
    /// Through proxies of the team's own.
    Proxies,
}

/// Change how visitors arrive at a site.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetArrival {
    /// Site from list_sites.
    pub site_id: i64,
    /// The way.
    pub how: ArrivalWay,
    /// Required for `proxies`: every address or network that visitors come from, such as 203.0.113.7 or
    /// 203.0.113.0/24. At most 50. They take the place of those that are there.
    pub proxies: Option<Vec<String>>,
}

/// How visitors arrive at a site.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Arrival {
    /// The setting as it is saved. The server has it when `site_status` has no `setup`.
    pub how: ArrivalWay,
    /// The team's own proxies.
    pub proxies: Vec<String>,
    /// What stands in front of its domains, as Sokmo saw it: null when nothing does or nobody looked yet.
    pub suggested: Option<ArrivalWay>,
    /// What to tell the person about these proxies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// What the web server does with scanners and with visitors who send too many requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProtectionMode {
    /// Nothing.
    Off,
    /// It counts whom it would refuse, for 7 days, and refuses nobody.
    Watch,
    /// It refuses them.
    On,
}

/// Change the protection of a site. What is left out stays as it is.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetProtection {
    /// Site from list_sites.
    pub site_id: i64,
    /// Start with `watch`, unless the person asks for `on`.
    pub mode: Option<ProtectionMode>,
    /// Refuse pages that only scanners ask for: WordPress pages, secret files and database tools. Pages that
    /// the app has itself are left out.
    pub scanners: Option<bool>,
    /// The switch over both limits. They need Nginx.
    pub limits: Option<bool>,
    /// Sign-ins of one visitor a minute: 3, 5, 10, 15, 20, 30, 45 or 60. A limit of 5 lets 5 through at once,
    /// then one every 12 seconds.
    pub sign_ins_per_minute: Option<u32>,
    /// Where the sign-in form is sent to, such as `/login`.
    pub sign_in_path: Option<String>,
    /// Requests of one visitor to the app a minute, without files: 60, 120, 300, 600, 1200, 2000, 3000 or 6000.
    pub requests_per_minute: Option<u32>,
    /// The switch over both checks of files that visitors send.
    pub check_files: Option<bool>,
    /// Refuse a file that is a script, or a picture that is none, before the app gets it. It needs a PHP site.
    pub check_files_that_arrive: Option<bool>,
    /// Let browsers run no scripts in SVG, HTML and XML files below `/storage`. Only with `on`.
    pub open_files_without_scripts: Option<bool>,
}

/// One limit of a site, for one visitor.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ProtectionLimit {
    /// Whether it is on.
    pub on: bool,
    /// The number a minute.
    pub per_minute: u32,
    /// What it means, such as `5 at once, then one every 12 seconds`.
    pub means: String,
}

/// What happens with the files that visitors send.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ProtectionFiles {
    /// The switch over both checks.
    pub on: bool,
    /// Whether files are looked at when they arrive.
    pub arrive: bool,
    /// Why nobody can look at them on this site, to tell the person.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arrive_needs: Option<String>,
    /// Whether files below `/storage` open without scripts. Only with `on`.
    pub open_without_scripts: bool,
    /// Files that reached the app in the last 24 hours. Those that were refused are in `refused_in_24_hours`.
    pub reached_in_24_hours: u64,
    /// SVG, HTML and XML files that reached it too.
    pub with_scripts_in_24_hours: u64,
    /// Files that reached it without a look, because the check failed.
    pub not_checked_in_24_hours: u64,
    /// The server lost some of it, so all of these are at least so many.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub at_least: bool,
}

/// The protection of a site.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Protection {
    /// The setting. The server has it once the setup of the site is done.
    pub mode: ProtectionMode,
    /// `off` was set, and the server has not taken it yet, so the protection can still work there.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub off_waits: bool,
    /// Sokmo went back to an older copy of itself, so the server can have newer settings than these. It gets
    /// all of them with the next change that somebody makes.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    /// Since when, in RFC 3339 format. Absent while nobody ever chose one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// When Watch ends, in RFC 3339 format. After it Sokmo goes on counting until somebody decides.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub watch_ends_at: Option<String>,
    /// Whether pages that only scanners ask for are refused.
    pub scanners: bool,
    /// Kinds of such pages that the app has itself, so they are not refused.
    pub pages_of_the_app: Vec<String>,
    /// The switch over both limits.
    pub limits: bool,
    /// Why the limits cannot work on this site, to tell the person.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limits_need: Option<String>,
    /// Where the sign-in form is sent to.
    pub sign_in_path: String,
    /// The limit for sign-ins.
    pub sign_in: ProtectionLimit,
    /// The sign-in limit only counts until a person has answered a question in the panel.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub sign_in_only_watches: bool,
    /// The limit for the whole site.
    pub site: ProtectionLimit,
    /// The files of visitors.
    pub uploads: ProtectionFiles,
    /// Requests that were refused in the last 24 hours, or would have been with `watch`, by reason. `uploads` counts
    /// files: one request can have several, and the app gets it all the same.
    pub refused_in_24_hours: BTreeMap<String, u64>,
    /// Some of these may only have been counted: `watch` came first, and the server took `on` later that day.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub some_only_counted: bool,
    /// What the site's server lacks, to tell the person. Until it has that, only `off` can be set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs_agent: Option<String>,
    /// A person has to look at it in the panel.
    pub needs_a_look: bool,
}

/// Where the releases of a site are made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BuildsOn {
    /// GitHub Actions, with a workflow file in the repository.
    Github,
    /// The site's own server. Only for Laravel PHP, and it needs no workflow file.
    Server,
}

/// Change where a site is built. What is left out stays as it is.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetBuild {
    /// Site from list_sites.
    pub site_id: i64,
    /// `github` or `server`. A build on the server runs the app's own code and that of its packages there, so ask
    /// the person first.
    pub builds_on: Option<BuildsOn>,
    /// The most memory that a build may use, in MiB, from 400 to 4096 and never more than the server has.
    pub memory_mib: Option<u32>,
}

/// Where a site is built. The next build uses it.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Build {
    /// The setting.
    pub builds_on: BuildsOn,
    /// Why its server cannot build it now, to tell the person.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_needs: Option<String>,
    /// The most memory that a build on the server may use.
    pub memory_mib: u32,
    /// Somebody chose that number. Otherwise it is Sokmo's suggestion.
    pub memory_chosen: bool,
    /// Which commands somebody wrote: `install`, `before_live` or `after_live`. They are read and changed only in
    /// the panel.
    pub own_commands: Vec<String>,
    /// Whether the site has a sign-in for private packages. It is never shown.
    pub has_sign_in: bool,
    /// A push that waits for its build.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_sha: Option<String>,
    /// The last build on the server. Absent before the first one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last: Option<LastBuild>,
}

/// One build on the server of the site.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct LastBuild {
    /// Its deploy, for deploy_log.
    pub deployment_id: i64,
    /// The commit.
    pub sha: String,
    /// `waiting`, `running`, `built` (the deploy goes on with it), `failed` or `stopped` by a person.
    pub state: String,
    /// A server runs one build at a time, and another one comes first.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub waits_for_another_build: bool,
    /// Why it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// The most memory it used at once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peak_mib: Option<i32>,
}

/// A database program on a server.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ServerDatabase {
    /// `postgresql`, `mysql` or `mariadb`.
    pub kind: String,
    /// Such as `18` or `9.7`. All sites that use it on this server share it.
    pub version: String,
    /// `ready`, `installing` or `failed`. Only a `ready` one can be used.
    pub state: String,
    /// Only while it takes no connections although sites need it, several checks in a row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped: Option<StoppedDatabase>,
}

/// A database program that takes no connections, and what that means.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct StoppedDatabase {
    /// One sentence that names the program and its server.
    pub what: String,
    /// When its checks began to fail, in RFC 3339 format.
    pub since: String,
}

/// The list of servers.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ServerList {
    /// The team's servers.
    pub servers: Vec<Server>,
}

/// A release on disk.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Release {
    /// The release's id, for `rollback_site`.
    pub id: i64,
    /// The commit SHA.
    pub sha: String,
    /// The commit message's first line.
    pub message: String,
    /// What compiled it, such as `Go 1.27.1`. Absent when its build did not say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub built_with: Option<String>,
    /// Only in `releases_kept`: whether `rollback_site` can go to it. Not to the live one, and not to one
    /// whose last deploy failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_roll_back: Option<bool>,
    /// When the release was created, RFC 3339.
    pub created_at: String,
}

/// One `/up` health check.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct HealthCheck {
    /// The HTTP status, or `null` when the site did not answer.
    pub status_code: Option<u16>,
    /// The response time in milliseconds, or `null` when the site did not answer.
    pub response_ms: Option<u32>,
    /// When the check ran, RFC 3339.
    pub checked_at: String,
}

/// A site.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Site {
    /// The project name. It can differ from the server's.
    pub project: String,
    /// The site's id.
    pub id: i64,
    /// The site’s display name.
    pub name: String,
    /// The domain.
    pub domain: String,
    /// The server the site runs on.
    pub server_id: i64,
    /// That server's name.
    pub server_name: String,
    /// The GitHub repository, `owner/name`.
    pub repository: String,
    /// The deployed branch.
    pub branch: String,
    /// The runtime.
    pub runtime: Runtime,
    /// The PHP version of a Laravel PHP site, such as `8.5`. Its web part, workers, scheduler and
    /// terminal all run it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub php_version: Option<String>,
    /// The program that keeps its data: `postgresql`, `mysql` or `mariadb`. Absent for a site without a
    /// database.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database_kind: Option<String>,
    /// The site's state.
    pub status: SiteState,
    /// The SHA of the live release, or `null` before the first deploy.
    pub current_release_sha: Option<String>,
    /// The latest health check, or `null` if none ran yet.
    pub last_check: Option<HealthCheck>,
}

/// The list of sites.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct SiteList {
    /// The sites.
    pub sites: Vec<Site>,
}

/// A deployment.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Deployment {
    /// The deployment's id, for `deploy_log`.
    pub id: i64,
    /// The SHA being deployed, when known.
    pub sha: Option<String>,
    /// The commit message's first line, when known.
    pub message: Option<String>,
    /// What compiled the release being deployed, such as `Go 1.27.1`. Absent when its build did not say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub built_with: Option<String>,
    /// What started it.
    pub trigger: Trigger,
    /// Who started it: a person, `GitHub`, or an agent's token name.
    pub actor: String,
    /// The state.
    pub status: DeploymentStatus,
    /// The likely cause when known: `server`, `app`, or `domain`. With `domain` the release works and stays live
    /// although the deploy `failed`, because visitors do not reach its server. The findings say why. Going back would
    /// not help.
    pub cause: Option<String>,
    /// A person stopped its build. Then `failed` is no fault.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub build_stopped: bool,
    /// Safe diagnostic summaries.
    pub findings: Vec<String>,
    /// Whether a restored release passed its health check.
    pub restored_healthy: Option<bool>,
    /// When it started, RFC 3339.
    pub started_at: Option<String>,
    /// When it finished, RFC 3339.
    pub finished_at: Option<String>,
}

/// A site's unit and its state.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Daemon {
    /// Which unit.
    pub kind: DaemonKind,
    /// The systemd unit name.
    pub unit_name: String,
    /// The unit's state as systemd reports it, such as `active` or `failed`.
    pub status: String,
    /// When the scheduler last started a run, in RFC 3339 format.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_run_at: Option<String>,
    /// When the panel detected that the scheduler had stopped, in RFC 3339 format. Absent after recovery.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped_at: Option<String>,
}

/// How a site's database backups are doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BackupState {
    /// They fail, or there is no good one for two days.
    Problem,
    /// They have no schedule.
    Unplanned,
    /// The first one is still to come.
    Pending,
    /// There is a recent good one.
    Good,
}

/// The backups of a site's database.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Backups {
    /// How they are doing.
    pub state: BackupState,
    /// `off`, `daily` or `six_hours`.
    pub schedule: String,
    /// How many days a scheduled backup is kept, absent without a schedule.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_days: Option<i16>,
    /// When the next one starts, in RFC 3339 format.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_run_at: Option<String>,
    /// When the last good one ended, in RFC 3339 format. Absent when there is none.
    /// Sokmo does not test that it can be restored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_good_at: Option<String>,
    /// Why the last one failed, while they fail, or what keeps the site from having backups.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// One site in detail.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct SiteStatus {
    /// Host server name, absent for sites without a database.
    pub database_server: Option<String>,
    /// local, private, public, or null before a remote connection is established.
    pub database_network: Option<String>,
    /// Only while the program that keeps its database takes no connections. Pages that need data fail then,
    /// also when the site is up.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database_stopped: Option<StoppedDatabase>,
    /// The site.
    pub site: Site,
    /// How its visitors arrive.
    pub arrival: Arrival,
    /// Its setup on the server, while that is not done, also after a change of its settings or a deletion that
    /// stopped halfway. The first deploy waits for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup: Option<SiteSetup>,
    /// The live release, or `null` before the first deploy.
    pub current_release: Option<Release>,
    /// The latest deployment, or `null` if there is none.
    pub last_deployment: Option<Deployment>,
    /// Its database backups, absent for sites without a database.
    pub backups: Option<Backups>,
    /// The site's units.
    pub daemons: Vec<Daemon>,
    /// The releases kept on disk, newest first. `rollback_site` takes those
    /// with `can_roll_back`.
    pub releases_kept: Vec<Release>,
    /// Only while the site is down: what Sokmo knows that changed before.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed_before: Option<ChangedBefore>,
    /// Only while the site is down: where it stops, asked on its server at most 25 seconds ago.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stops_at: Option<StopsAt>,
}

/// How far the setup of a site is.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct SiteSetup {
    /// waiting, installing_database, running or failed.
    pub state: String,
    /// Why it failed, or why it has to run again.
    pub error: Option<String>,
}

/// Where the way from a visitor to the database of a site that is down stops. It says what is, not why.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct StopsAt {
    /// One sentence, or `null` when no fact explains the outage.
    pub reason: Option<String>,
    /// What to do about it, when it is known: the setting at Cloudflare, or the DNS record to change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repair: Option<String>,
    /// When the server was asked, in RFC 3339 format. `null` when it did not answer.
    pub asked_at: Option<String>,
    /// The first line of the newest error in the app's own log, with secrets removed.
    pub last_error: Option<String>,
    /// How many equal errors the log has since the site went down, or in the last 24 hours when that is
    /// longer ago.
    pub last_error_count: Option<u32>,
}

/// What changed on a site and its server in the hours before its health check began to fail. It says
/// what came before, not that it was the cause. Sokmo does not see what somebody changes on the
/// server by hand. Updates that the server installs by itself are in the list from sokmo-agent 0.15.0.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ChangedBefore {
    /// When the health check began to fail, in RFC 3339 format.
    pub since: String,
    /// How many hours before that Sokmo looked at.
    pub hours: i64,
    /// The nearest first. Empty when Sokmo knows of none.
    pub changes: Vec<SiteChange>,
}

/// One change before a site went down.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct SiteChange {
    /// When, in RFC 3339 format.
    pub at: String,
    /// What it was, such as `DB_PASSWORD was changed`. Never a value.
    pub what: String,
    /// More about it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Who did it, when somebody did it through Sokmo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

/// One step of a deployment.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct DeploymentStep {
    /// The step's order, from 1. The steps of a build on the site's server come before it, up to 0.
    pub position: i16,
    /// A stable key, such as `migrate`.
    pub key: String,
    /// The label shown in the panel.
    pub label: String,
    /// The state.
    pub status: StepStatus,
    /// The step's output.
    pub output: String,
    /// How long it took, in milliseconds.
    pub duration_ms: Option<u64>,
}

/// A deployment and its steps.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct DeployLog {
    /// The deployment.
    pub deployment: Deployment,
    /// Its steps in order.
    pub steps: Vec<DeploymentStep>,
}

/// The tail of a unit's journal.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct AppLog {
    /// The site.
    pub site_id: i64,
    /// The systemd unit the lines come from.
    pub unit_name: String,
    /// The lines, oldest first. Untrusted: visitors of the site can write into them.
    pub lines: Vec<String>,
}

/// A deploy or rollback that was queued.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct DeploymentStarted {
    /// The new deployment's id, for `deploy_log`.
    pub deployment_id: i64,
    /// The site.
    pub site_id: i64,
    /// The deployment's state, usually `queued`.
    pub status: DeploymentStatus,
}

/// A unit that was restarted.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct DaemonRestarted {
    /// The site.
    pub site_id: i64,
    /// The systemd unit name.
    pub unit_name: String,
    /// The unit's state after the restart, such as `active`.
    pub status: String,
}

/// A repository the team's GitHub installation can read.
#[derive(Serialize, JsonSchema)]
pub struct Repository {
    /// Owner/name.
    pub full_name: String,
    /// Whether private.
    pub private: bool,
    /// Default deploy branch.
    pub default_branch: String,
    /// Latest push time.
    pub pushed_at: Option<String>,
}

/// Results of list_repositories.
#[derive(Serialize, JsonSchema)]
pub struct RepositoryList {
    /// Matching repositories, newest pushes first.
    pub repositories: Vec<Repository>,
}

/// Results of list_branches.
#[derive(Serialize, JsonSchema)]
pub struct BranchList {
    /// Branch names.
    pub branches: Vec<String>,
}

/// What Sokmo found in a repository.
#[derive(Serialize, JsonSchema)]
pub struct RepositoryApp {
    /// Owner/name.
    pub repository: String,
    /// The branch that was read.
    pub branch: String,
    /// The folder of the app. Null when it is at the top.
    pub folder: Option<String>,
    /// Laravel PHP, Laravel for Rust or Laravel for Go. Null when Sokmo found none of them.
    pub app: Option<String>,
    /// The runtime for create_site.
    pub runtime: Option<Runtime>,
    /// Laravel's version or the range the app asks for.
    pub laravel_version: Option<String>,
    /// The Rust or Go version of the build. Null when each build takes the newest.
    pub language_version: Option<String>,
    /// The program that the build makes. Null for Laravel PHP.
    pub binary_name: Option<String>,
    /// The page that Sokmo checks.
    pub health_path: Option<String>,
    /// Only for Laravel PHP.
    pub php: Option<AppPhp>,
    /// The database that the app is made for. Sokmo sets up PostgreSQL.
    pub database: Option<Found>,
    /// Null when nothing in the app uses a queue.
    pub queue: Option<Found>,
    /// Null when the app has no scheduled tasks.
    pub scheduler: Option<Found>,
    /// Names in .env.example that only a person can fill in.
    pub keys_to_fill_in: Vec<String>,
    /// Apps in the folders, when there is none at the top.
    pub folders: Vec<FolderApp>,
    /// The GitHub Actions workflow that builds the app.
    pub build: BuildWorkflow,
    /// Why a server cannot build it, so that it needs the workflow. Null when it can.
    pub server_cannot_build: Option<String>,
    /// What stops the site or its first deploy, or needs a look.
    pub missing: Vec<String>,
    /// What a person has to choose before create_site. Ask them, do not guess.
    pub questions: Vec<String>,
}

/// The PHP version for an app.
#[derive(Serialize, JsonSchema)]
pub struct AppPhp {
    /// What composer.json asks for, such as ^8.3.
    pub asked: Option<String>,
    /// The version to use. Null when the app accepts none that Sokmo has.
    pub suggested: Option<String>,
    /// Why that one.
    pub reason: String,
    /// Every version that the app and its packages accept, newest first.
    pub accepted: Vec<String>,
    /// Extensions the app needs and Sokmo does not install.
    pub missing_extensions: Vec<String>,
}

/// One thing in a repository, and the file that says it.
#[derive(Serialize, JsonSchema)]
pub struct Found {
    /// What it is.
    pub name: String,
    /// False when the file only makes it likely.
    pub certain: bool,
    /// File or folder.
    pub file: Option<String>,
}

/// An app in a folder of a repository.
#[derive(Serialize, JsonSchema)]
pub struct FolderApp {
    /// From the top of the repository, such as apps/shop. Pass it as folder.
    pub folder: String,
    /// What it is.
    pub app: String,
    /// Whether Sokmo runs such an app.
    pub supported: bool,
}

/// Whether a repository has a build workflow for Sokmo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BuildState {
    /// It has one.
    Ready,
    /// Add the file in text at path. Until then nothing is deployed.
    Missing,
    /// GitHub did not say.
    Unknown,
}

/// The build workflow of a branch.
#[derive(Serialize, JsonSchema)]
pub struct BuildWorkflow {
    /// ready, missing or unknown.
    pub state: BuildState,
    /// Where the workflow is, or where to add it.
    pub path: Option<String>,
    /// The file to add, written for this app. Commit it as it is, or in a pull request.
    pub text: Option<String>,
}

/// Observed addresses and the record to set.
#[derive(Serialize, JsonSchema)]
pub struct DnsStatus {
    /// All observed A and AAAA answers.
    pub addresses: Vec<std::net::IpAddr>,
    /// matches, elsewhere, missing or proxied. It matches when every answer is an address of the server. `proxied`: the
    /// name goes through Cloudflare, which hides the server behind it.
    pub status: String,
    /// A or AAAA, of the first record in `records`.
    pub record_type: String,
    /// Record name.
    pub name: String,
    /// The server IP that the first record needs.
    pub value: std::net::IpAddr,
    /// Every record that leads the name to the server. The first one is needed, the others are optional.
    pub records: Vec<DnsRecord>,
    /// The records that lead somewhere else. None with `proxied`: Cloudflare's own are right. Behind another proxy these
    /// are the proxy's own.
    pub wrong: Vec<WrongDnsRecord>,
    /// Which records to change, in words. With `proxied`, where the record at Cloudflare has to lead. Null when none are
    /// wrong.
    pub advice: Option<String>,
}

/// A record that leads a name to the server.
#[derive(Serialize, JsonSchema)]
pub struct DnsRecord {
    /// A or AAAA.
    pub record_type: String,
    /// Server IP.
    pub value: std::net::IpAddr,
    /// Whether the name works without it.
    pub optional: bool,
    /// Whether the name has it already.
    pub found: bool,
}

/// A record that leads a name somewhere else.
#[derive(Serialize, JsonSchema)]
pub struct WrongDnsRecord {
    /// A or AAAA.
    pub record_type: String,
    /// Where it leads.
    pub address: std::net::IpAddr,
}

/// Where Sokmo makes the database.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DatabaseChoice {
    /// On the app server.
    Local,
    /// Use the selected database server.
    Server,
    /// Skip database creation.
    None,
}

/// The database of a new site.
#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum DatabaseKindChoice {
    /// PostgreSQL.
    Postgresql,
    /// MySQL.
    Mysql,
    /// MariaDB.
    Mariadb,
    /// One file in the folder of the site.
    Sqlite,
}

/// Inputs for site setup.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewSite {
    /// Project name. Defaults to the server's project.
    pub project: Option<String>,
    /// local (default for app_database), server (default for app), or none.
    pub database: Option<DatabaseChoice>,
    /// mysql, mariadb, postgresql or sqlite. Defaults to postgresql for rust and go; for php you are
    /// asked. A server without the chosen program gets it first, and the site's setup waits for that.
    /// A server has mysql or mariadb, not both. sqlite is a file in the site's folder: leave out
    /// database then. Sokmo does not back up SQLite yet.
    pub database_kind: Option<DatabaseKindChoice>,
    /// On a server that does not have the program yet: 9.7 (default) or 8.4 of mysql, 12.3 (default)
    /// or 11.8 of mariadb. It is one version for all sites whose database is there.
    pub database_version: Option<String>,
    /// Ready database host in the app server’s project from list_servers, required with server.
    pub database_server_id: Option<i64>,
    /// Ready app or app_database server from list_servers. Needed when there are several.
    pub server_id: Option<i64>,
    /// Unique workspace name and permanent folder and unit stem on this server.
    /// Use 2–40 lowercase ASCII letters, digits or single hyphens. Start with a letter
    /// and end with a letter or digit. Reserved names are panel, sokmo, sokmo-panel and panel-new.
    /// Defaults to the name of the repository, with a number when it is taken.
    pub name: Option<String>,
    /// Host name without a scheme.
    pub domain: String,
    /// Owner/name.
    pub repository: String,
    /// Deploy branch. Defaults to the repository's default branch.
    pub branch: Option<String>,
    /// The app's folder, when inspect_repository found several apps.
    pub folder: Option<String>,
    /// rust, go or php. php is for Laravel PHP apps. Defaults to what the repository has.
    pub runtime: Option<String>,
    /// With php: 8.3, 8.4, 8.5 or 8.6. Defaults to the best one that composer.json
    /// and its packages accept, or 8.5 when Sokmo cannot read them. Sokmo
    /// installs it on the server when it is missing.
    pub php_version: Option<String>,
    /// Executable in release.tar.gz. For rust and go, and left out for php.
    /// Defaults to what the build workflow or the repository says.
    pub binary_name: Option<String>,
    /// `server` builds a Laravel PHP app on its own server and needs no workflow file, `github` with GitHub Actions.
    /// Defaults to `server` when the repository has no build workflow and the server can build it.
    pub builds_on: Option<BuildsOn>,
    /// Local port for rust and go. Defaults to automatic.
    pub port: Option<i32>,
    /// Health endpoint. Defaults to /up, or / for Laravel PHP before version 11.
    pub health_path: Option<String>,
    /// Additional domains.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Redirect the www counterpart.
    #[serde(default)]
    pub www_redirect: bool,
    /// Number of queue workers.
    pub workers: Option<i16>,
    /// Worker queue names.
    #[serde(default)]
    pub queues: Vec<String>,
}

/// A newly queued site.
#[derive(Serialize, JsonSchema)]
pub struct SiteCreated {
    /// Site id for site_status.
    pub site_id: i64,
    /// Where it is.
    pub server_id: i64,
    /// Its name.
    pub name: String,
    /// The branch it deploys.
    pub branch: String,
    /// What it runs.
    pub runtime: Runtime,
    /// Only for Laravel PHP.
    pub php_version: Option<String>,
    /// Empty for Laravel PHP.
    pub binary_name: Option<String>,
    /// The page that Sokmo checks.
    pub health_path: String,
    /// Who makes its releases.
    pub builds_on: BuildsOn,
    /// What is still to do before the first deploy. Tell the person.
    pub to_do: Vec<String>,
}
