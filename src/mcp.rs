//! The `sokmo-mcp` server over the panel's models: [`Panel`] answers the tools, [`Tokens`] checks
//! access tokens, and [`Audit`] writes one audit log row per tool call.
//!
//! The MCP transport may run tool calls on tasks of its own, where the application context (the
//! database connection, config, the container) is missing. Each of the three holds the context of
//! the HTTP request that carried the call and runs its work inside it.

use std::collections::HashMap;
use std::net::IpAddr;
use std::slice::from_mut;
use std::sync::{Arc, Mutex, PoisonError};

use laravel::context::Context;
use laravel::model::{create, update};
use laravel::rate_limit::{self, Limit, TooManyAttempts};
use laravel::time::Timestamp;
use serde_json::json;
use sokmo_engine::database::DatabaseKind;
use sokmo_mcp::{
    AppLog, AuditEntry, AuditError, AuditOutcome, AuditSink, Caller, DaemonKind, DaemonRestarted, DeployLog,
    DeploymentStarted, PanelApi, PanelError, Scope, TokenVerifier, ToolName, VerifyError,
};

use crate::actions;
use crate::actions::backup_coverage::{Coverage, Of, SiteCoverage};
use crate::actions::database_answers::SiteDatabaseStopped;
use crate::actions::deployments::{Actor, NotSetUp, ReleaseChanged, RollbackRefused, SiteBusy};
use crate::actions::server_builds::{self, Help};
use crate::actions::site_look::WhereItStops;
use crate::actions::what_changed::WhatChanged;
use crate::http::resources::show_unchecked;
use crate::http::server_security::SecurityReport;
use crate::models::{
    AccessToken, ActorType, AuditLog, BackupEvery, Daemon, DaemonKind as Kind, Deployment, DeploymentStatus as Status,
    DeploymentStep, HealthCheck, OAuthGrant, ProgramState, Project, Release, Runtime, Server, ServerMetric, ServerRole,
    ServerStatus, SetupStatus, Site, SiteStatus, StepStatus, Team, TeamRole, TokenScope, Trigger, User, WebServer,
};
use crate::services::remote::Remote;
use crate::services::site_data::{JobId, QueueAction};
use crate::services::step_log::plain_output;
use crate::support::redact::Redactor;
use crate::support::writes::once;

mod arrival;
mod builds;
mod deployments;
mod new_sites;
mod protection;
mod tuning;
mod visitors;

use deployments::deployment;

type Result<T> = std::result::Result<T, PanelError>;

pub struct Panel {
    call: Arc<Call>,
    context: Context,
}

pub struct Tokens {
    context: Context,
    call: Arc<Call>,
}

pub struct Audit {
    context: Context,
    call: Arc<Call>,
}

/// What the audit row tells about the HTTP request that carried a tool call: the client's IP and
/// the scope of the token [`Tokens`] accepted. [`Tokens`] and [`Audit`] of one request share it.
#[derive(Debug, Default)]
pub struct Call {
    ip: Option<IpAddr>,
    /// The verified token's id and scope.
    token: Mutex<Option<(Credential, TokenScope)>>,
}

#[derive(Debug, Clone, Copy)]
enum Credential {
    Personal(u64),
    Grant(u64),
}

impl Call {
    pub fn new(ip: Option<IpAddr>) -> Self {
        Self {
            ip,
            token: Mutex::default(),
        }
    }

    fn token(&self) -> Option<(Credential, TokenScope)> {
        *self.token.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn scope(&self) -> Option<TokenScope> {
        self.token().map(|(_, scope)| scope)
    }

    /// The token's id, so the agents page counts its calls even after a rename.
    fn token_id(&self) -> Option<u64> {
        match self.token()? {
            (Credential::Personal(id), _) => Some(id),
            _ => None,
        }
    }

    fn grant_id(&self) -> Option<u64> {
        match self.token()? {
            (Credential::Grant(id), _) => Some(id),
            _ => None,
        }
    }

    fn set_token(&self, id: Credential, scope: TokenScope) {
        *self.token.lock().unwrap_or_else(PoisonError::into_inner) = Some((id, scope));
    }
}

impl Panel {
    pub fn new(context: Context, call: Arc<Call>) -> Self {
        Self { context, call }
    }
}

impl Tokens {
    pub fn new(context: Context, call: Arc<Call>) -> Self {
        Self { context, call }
    }
}

impl Audit {
    pub fn new(context: Context, call: Arc<Call>) -> Self {
        Self { context, call }
    }
}

fn internal(error: laravel::Error) -> PanelError {
    PanelError::internal(error.to_string())
}

fn team(caller: &Caller) -> u64 {
    u64::try_from(caller.team_id).unwrap_or_default()
}

fn id(value: i64) -> u64 {
    u64::try_from(value).unwrap_or_default()
}

/// The ids of a site-limited token's sites, or `None` when it may reach every site.
fn allowed_sites(caller: &Caller) -> Option<Vec<u64>> {
    caller
        .sites
        .as_ref()
        .map(|sites| sites.iter().copied().map(id).collect())
}

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn time(timestamp: Timestamp) -> String {
    timestamp.to_string()
}

/// The only way a tool gets a site: it must be the team's, and one the token may reach.
async fn find_site(caller: &Caller, site_id: i64) -> Result<Site> {
    let missing = || PanelError::NotFound(format!("site {site_id} was not found in this team"));
    if !caller.may_reach(site_id) {
        return Err(missing());
    }
    let mut site = Site::query()
        .filter(Site::id.eq(id(site_id)) & Site::team_id.eq(team(caller)))
        .with((Site::server, Site::current_release))
        .first()
        .await
        .map_err(internal)?
        .ok_or_else(missing)?;
    Site::load_latest_check(from_mut(&mut site)).await.map_err(internal)?;
    Ok(site)
}

fn kind(daemon: DaemonKind) -> Result<Kind> {
    match daemon {
        DaemonKind::Web => Ok(Kind::Web),
        DaemonKind::Worker => Ok(Kind::Worker),
        DaemonKind::Scheduler => Ok(Kind::Scheduler),
        DaemonKind::Unknown => Err(PanelError::Denied),
    }
}

/// The names of the team's projects by id.
async fn project_names(team_id: u64) -> Result<HashMap<u64, String>> {
    let projects = Project::for_team(team_id).get().await.map_err(internal)?;
    Ok(projects.into_iter().map(|project| (project.id, project.name)).collect())
}

/// Nothing once the site is on its server and has its database.
async fn site_setup(site: &Site) -> Result<Option<sokmo_mcp::SiteSetup>> {
    use crate::actions::database_programs::{Standing, standing};
    let failed = |reason: &str| sokmo_mcp::SiteSetup {
        state: "failed".into(),
        error: Some(reason.into()),
    };
    if let Some(reason) = site.finish_removal().filter(|_| !site.removing()) {
        return Ok(Some(failed(reason)));
    }
    let state = match site.setup_status {
        // What was saved last is not on the server yet.
        SetupStatus::Ok | SetupStatus::Failed if site.setup_waiting_at.is_some() => "waiting",
        SetupStatus::Ok => return Ok(actions::deployments::login_reason(site).map(failed)),
        SetupStatus::Failed => "failed",
        SetupStatus::Running => "running",
        SetupStatus::Unknown => "unknown",
        SetupStatus::Pending => match standing(site).await.map_err(internal)? {
            Standing::Installing => "installing_database",
            Standing::Unknown => "unknown",
            _ => "waiting",
        },
    };
    let error = match &site.setup_error {
        Some(reason) => Some(Box::pin(crate::actions::databases::with_warning(site, reason)).await),
        None => None,
    };
    Ok(Some(sokmo_mcp::SiteSetup {
        state: state.into(),
        error,
    }))
}

fn site_summary(site: &Site, projects: &HashMap<u64, String>) -> sokmo_mcp::Site {
    sokmo_mcp::Site {
        project: projects.get(&site.project_id).cloned().unwrap_or_default(),
        id: signed(site.id),
        name: site.name.clone(),
        domain: site.domain.clone(),
        server_id: signed(site.server_id),
        server_name: site.server.name.clone(),
        repository: site.repository.clone(),
        branch: site.branch.clone(),
        runtime: new_sites::runtime(site.runtime),
        runtime_error: (site.runtime == Runtime::Unknown).then(|| Runtime::UNKNOWN.into()),
        php_version: site.php_version.clone(),
        database_kind: (site.database != "none").then(|| site.database_kind.clone()),
        status: match site.status {
            SiteStatus::Up => sokmo_mcp::SiteState::Up,
            SiteStatus::Down => sokmo_mcp::SiteState::Down,
            SiteStatus::Deploying => sokmo_mcp::SiteState::Deploying,
            SiteStatus::Waiting => sokmo_mcp::SiteState::Waiting,
            SiteStatus::Unchecked => sokmo_mcp::SiteState::Unchecked,
            SiteStatus::Unknown => sokmo_mcp::SiteState::Unknown,
        },
        current_release_sha: site.current_release.as_ref().map(|release| release.sha.clone()),
        last_check: site.latest_check.as_ref().map(check),
    }
}

fn backups(coverage: SiteCoverage) -> sokmo_mcp::Backups {
    sokmo_mcp::Backups {
        state: match coverage.state {
            Coverage::Problem => sokmo_mcp::BackupState::Problem,
            Coverage::Unplanned => sokmo_mcp::BackupState::Unplanned,
            Coverage::Pending => sokmo_mcp::BackupState::Pending,
            Coverage::Good => sokmo_mcp::BackupState::Good,
        },
        schedule: match coverage.every {
            BackupEvery::Off => "off",
            BackupEvery::Daily => "daily",
            BackupEvery::SixHours => "six_hours",
        }
        .to_owned(),
        keep_days: coverage.keep_days.filter(|_| coverage.every != BackupEvery::Off),
        next_run_at: coverage.next_run_at.map(time),
        last_good_at: coverage.last_good_at.map(time),
        error: coverage.reason.or_else(|| {
            let server = coverage.needs_agent?;
            Some(actions::backup_plans::needs_agent(&[server.name]))
        }),
    }
}

fn check(check: &HealthCheck) -> sokmo_mcp::HealthCheck {
    sokmo_mcp::HealthCheck {
        status_code: u16::try_from(check.status_code).ok().filter(|code| *code != 0),
        response_ms: check.response_ms.and_then(|ms| u32::try_from(ms).ok()),
        checked_at: time(check.checked_at),
    }
}

fn release(release: &Release) -> sokmo_mcp::Release {
    sokmo_mcp::Release {
        id: signed(release.id),
        sha: release.sha.clone(),
        message: release.message.lines().next().unwrap_or_default().to_owned(),
        built_with: release.built_with.clone(),
        can_roll_back: None,
        created_at: time(release.created_at),
    }
}

fn status(status: Status) -> sokmo_mcp::DeploymentStatus {
    match status {
        Status::Queued => sokmo_mcp::DeploymentStatus::Queued,
        Status::Running => sokmo_mcp::DeploymentStatus::Running,
        Status::Succeeded => sokmo_mcp::DeploymentStatus::Succeeded,
        Status::Failed => sokmo_mcp::DeploymentStatus::Failed,
        Status::RolledBack => sokmo_mcp::DeploymentStatus::RolledBack,
        Status::Unknown => sokmo_mcp::DeploymentStatus::Unknown,
    }
}

fn started(deployment: &Deployment) -> DeploymentStarted {
    DeploymentStarted {
        deployment_id: signed(deployment.id),
        site_id: signed(deployment.site_id),
        status: status(deployment.status),
    }
}

/// Builds the newest commit of the branch on the server of the site.
async fn build_commit(site: &Site, sha: &str, actor: Actor<'_>) -> Result<laravel::Result<Deployment>> {
    let github = laravel::resolve::<crate::services::github::GitHub>()
        .await
        .map_err(internal)?;
    let head = github
        .branch_head(site)
        .await
        .map_err(|error| PanelError::Conflict(format!("Could not read the branch. {error}")))?
        .ok_or_else(|| PanelError::NotFound(format!("{} has no branch {}.", site.repository, site.branch)))?;
    if head.sha != sha {
        return Err(PanelError::InvalidInput(format!(
            "The newest commit of {} is {}. A server builds only that one.",
            site.branch, head.sha
        )));
    }
    Ok(server_builds::deploy(site, head, Trigger::Mcp, actor).await)
}

/// Maps the errors of queueing a deploy: a busy site is a conflict the agent can wait out.
fn queue_error(error: laravel::Error) -> PanelError {
    if error.is::<SiteBusy>() {
        PanelError::Conflict(
            "Wait for the active deploy, setup, command or switch of its database to finish. Follow deploys with deploy_log.".to_owned(),
        )
    } else if error.is::<NotSetUp>()
        || error.is::<ReleaseChanged>()
        || error.is::<server_builds::NewerCommit>()
        || error.is::<server_builds::SiteChanged>()
    {
        PanelError::Conflict(error.to_string())
    } else if error.is::<RollbackRefused>() {
        PanelError::InvalidInput(error.to_string())
    } else {
        internal(error)
    }
}

/// The kept releases of a site, newest first.
async fn kept_releases(site: &Site) -> Result<Vec<Release>> {
    actions::releases::kept(site).await.map_err(internal)
}

fn lookup_error(error: laravel::Error) -> PanelError {
    match error.status().as_u16() {
        404 => PanelError::NotFound("Repository not available to this team.".into()),
        409 => PanelError::Conflict("Connect GitHub first.".into()),
        422 => PanelError::InvalidInput("Check the repository or domain.".into()),
        429 => PanelError::Conflict("Check GitHub access or try again later.".into()),
        _ => internal(error),
    }
}

async fn team_server(caller: &Caller, server_id: i64) -> Result<Server> {
    Server::query()
        .filter(Server::team_id.eq(team(caller)) & Server::id.eq(id(server_id)))
        .first()
        .await
        .map_err(internal)?
        .ok_or_else(|| PanelError::NotFound("Server not found in this team.".into()))
}

/// The same, for a token that may be limited to some sites: one of them has to be there.
async fn reachable_server(caller: &Caller, server_id: i64) -> Result<Server> {
    let server = team_server(caller, server_id).await?;
    if let Some(sites) = allowed_sites(caller)
        && !server
            .sites()
            .filter(Site::team_id.eq(team(caller)) & Site::id.is_in(sites))
            .exists()
            .await
            .map_err(internal)?
    {
        return Err(PanelError::NotFound("Server not found in this team.".into()));
    }
    Ok(server)
}

fn admin_required() -> PanelError {
    PanelError::Conflict("An active admin token from an owner or admin is required.".into())
}

async fn admin_user(call: &Call, caller: &Caller) -> Result<User> {
    if let Some(id) = call.grant_id() {
        let grant = OAuthGrant::first_where(
            OAuthGrant::id.eq(id)
                & OAuthGrant::revoked_at.is_null()
                & OAuthGrant::team_id.eq(team(caller))
                & OAuthGrant::scope.eq(TokenScope::Admin),
        )
        .await
        .map_err(internal)?
        .ok_or_else(admin_required)?;
        let mut user = User::find_or_fail(grant.user_id).await.map_err(internal)?;
        user.current_team_id = grant.team_id;
        return Ok(user);
    }
    let token_id = call.token_id().ok_or_else(admin_required)?;
    let token = AccessToken::find(token_id)
        .await
        .map_err(internal)?
        .ok_or_else(admin_required)?;
    let user = User::find_or_fail(token.user_id).await.map_err(internal)?;
    if token.scope != TokenScope::Admin || team(caller) != token.team_id || user.current_team_id != token.team_id {
        return Err(admin_required());
    }
    Ok(user)
}

fn require_language(site: &Site) -> Result<()> {
    if site.runtime == Runtime::Unknown {
        return Err(PanelError::Conflict(Runtime::UNKNOWN.into()));
    }
    Ok(())
}

async fn managed_site(call: &Call, caller: &Caller, site_id: i64) -> Result<(User, Site)> {
    use laravel::prelude::*;
    let user = admin_user(call, caller).await?;
    let site = find_site(caller, site_id).await?;
    require_language(&site)?;
    if !user
        .can(crate::models::SitePolicy::update, &site)
        .await
        .map_err(internal)?
    {
        return Err(admin_required());
    }
    Ok((user, site))
}

/// The page shows each reason beside its field. An agent gets them as one text.
fn refused(error: laravel::Error) -> PanelError {
    match error.downcast_ref::<laravel::validation::InvalidInput>() {
        Some(errors) => {
            let reasons: Vec<_> = errors.errors().values().flatten().cloned().collect();
            PanelError::InvalidInput(reasons.join(" "))
        }
        None => internal(error),
    }
}

/// The person behind the token, working in its team.
async fn token_user(call: &Call, team_id: u64) -> Result<User> {
    let user_id = match call.token().ok_or(PanelError::Denied)?.0 {
        Credential::Personal(id) => AccessToken::query()
            .filter(AccessToken::id.eq(id) & AccessToken::team_id.eq(team_id))
            .value(AccessToken::user_id)
            .await
            .map_err(internal)?,
        Credential::Grant(id) => OAuthGrant::query()
            .filter(OAuthGrant::id.eq(id) & OAuthGrant::team_id.eq(team_id) & OAuthGrant::revoked_at.is_null())
            .value(OAuthGrant::user_id)
            .await
            .map_err(internal)?,
    }
    .ok_or(PanelError::Denied)?;
    let mut user = User::find(user_id).await.map_err(internal)?.ok_or(PanelError::Denied)?;
    user.current_team_id = team_id;
    Ok(user)
}

/// Repositories and DNS are part of making a site, so they need the same role as its form. A token can be
/// older than the role of its person.
async fn may_create_sites(call: &Call, caller: &Caller) -> Result<()> {
    use laravel::prelude::*;

    let user = token_user(call, team(caller)).await?;
    if user
        .can(crate::models::SitePolicy::create, ())
        .await
        .map_err(internal)?
    {
        return Ok(());
    }
    Err(PanelError::NotAllowed(
        "Only an owner or admin of the team may do this.".into(),
    ))
}

async fn authorized_site(call: &Call, caller: &Caller, site_id: i64, deploy: bool) -> Result<Site> {
    use crate::models::SitePolicy;
    use laravel::prelude::*;

    let site = find_site(caller, site_id).await?;
    let user = token_user(call, site.team_id).await?;
    let allowed = if deploy {
        require_language(&site)?;
        user.can(SitePolicy::deploy, &site).await
    } else {
        user.can(SitePolicy::view, &site).await
    }
    .map_err(internal)?;
    if !allowed {
        return Err(PanelError::Denied);
    }
    Ok(site)
}

fn metric_point(metric: &ServerMetric) -> sokmo_mcp::MetricPoint {
    sokmo_mcp::MetricPoint {
        captured_at: time(metric.captured_at),
        cpu_percent: metric.cpu_percent(),
        mem_used_percent: metric.mem_used_percent,
        disk_used_percent: metric.disk_used_percent(),
        load_1m: metric.load_1m,
        uptime_seconds: metric.uptime_seconds,
    }
}

async fn measurements(server: &Server, window: sokmo_mcp::MetricsWindow) -> Result<sokmo_mcp::ServerMetrics> {
    use laravel::time::{Dates, ToSpan};
    use sokmo_mcp::{MeasurementStatus, MetricsWindow};

    let now = laravel::now();
    let hours = match window {
        MetricsWindow::Hour => 1,
        MetricsWindow::Day => 24,
    };
    // Five-minute measurements, including both endpoints. Keep the latest even after a long gap.
    let rows = server
        .metrics()
        .order_by(ServerMetric::captured_at.desc())
        .order_by(ServerMetric::id.desc())
        .limit(12 * hours + 1)
        .get()
        .await
        .map_err(internal)?;
    let status = match rows.first() {
        None => MeasurementStatus::Missing,
        Some(row)
            if server.unreachable_since().is_some()
                || row.captured_at.diff_in_seconds(&now.timestamp())
                    > crate::http::resources::METRICS_FRESH_SECONDS =>
        {
            MeasurementStatus::Stale
        }
        Some(_) => MeasurementStatus::Fresh,
    };
    let latest = rows.first().map(|row| sokmo_mcp::MetricsSnapshot {
        point: metric_point(row),
        cpus: row.cpus,
        load_5m: row.load_5m,
        load_15m: row.load_15m,
        mem_total_bytes: row.mem_total_bytes,
        mem_used_bytes: row.mem_used_bytes,
        mem_available_bytes: row.mem_available_bytes,
        root_total_bytes: row.root_total_bytes,
        root_used_bytes: row.root_used_bytes,
        root_free_bytes: row.root_free_bytes,
        home_total_bytes: row.home_total_bytes,
        home_used_bytes: row.home_used_bytes,
        home_free_bytes: row.home_free_bytes,
        home_same_fs: row.home_same_fs,
    });
    let since = now.minus((hours as i64).hours()).timestamp();
    let recent = &rows[..rows.partition_point(|row| row.captured_at >= since)];
    let mut history: Vec<_> = recent
        .iter()
        .step_by(recent.len().div_ceil(49).max(1))
        .map(metric_point)
        .collect();
    history.reverse();
    Ok(sokmo_mcp::ServerMetrics {
        server_id: signed(server.id),
        window,
        status,
        latest,
        history,
        installed: Vec::new(),
    })
}

fn stopped_database(kind: DatabaseKind, runs: bool, server: &str, since: Timestamp) -> sokmo_mcp::StoppedDatabase {
    sokmo_mcp::StoppedDatabase {
        what: if runs {
            format!("{} on {server} runs, but it takes no connections.", kind.name())
        } else {
            format!("{} on {server} does not run.", kind.name())
        },
        since: time(since),
    }
}

/// `allowed` holds the sites of a token that may not see all of them.
async fn installed(server: &Server, allowed: Option<&[u64]>) -> Result<Vec<sokmo_mcp::ServerInstall>> {
    let may_see = |id: u64| allowed.is_none_or(|allowed| allowed.contains(&id));
    let rows = actions::server_changes::newest(server.id, 10).await.map_err(internal)?;
    Ok(rows
        .into_iter()
        .map(|row| sokmo_mcp::ServerInstall {
            at: row.happened_at.to_string(),
            restarted: row.restarted,
            automatic: row.automatic,
            programs: row
                .programs
                .0
                .iter()
                .map(|program| {
                    let (from, to) = program.versions();
                    sokmo_mcp::InstalledProgram {
                        name: program.name(),
                        from: from.to_owned(),
                        to: to.to_owned(),
                        packages: program.packages,
                    }
                })
                .collect(),
            more_programs: row.more_programs,
            sites: allowed.is_none().then_some(row.sites),
            unchecked: allowed.is_none().then_some(row.unchecked),
            stopped_sites: row
                .stopped_list()
                .into_iter()
                .filter(|site| may_see(site.id))
                .map(|site| site.name.clone())
                .collect(),
            stopped_services: row
                .services
                .0
                .iter()
                .filter(|service| service.site.as_ref().is_none_or(|site| may_see(site.id)))
                .map(crate::models::LostService::name)
                .collect(),
        })
        .collect())
}

impl PanelApi for Panel {
    async fn list_members(&self, caller: &Caller) -> Result<sokmo_mcp::MemberList> {
        let team = team(caller);
        self.context
            .clone()
            .scope(async move {
                let members = Team::find_or_fail(team)
                    .await
                    .map_err(internal)?
                    .users()
                    .joined()
                    .query(|users| users.order_by(User::name).order_by(User::id))
                    .get()
                    .await
                    .map_err(internal)?;
                Ok(sokmo_mcp::MemberList {
                    members: members
                        .into_iter()
                        .map(|member| sokmo_mcp::Member {
                            name: member.model.name,
                            role: match member.join.role {
                                TeamRole::Owner => sokmo_mcp::MemberRole::Owner,
                                TeamRole::Admin => sokmo_mcp::MemberRole::Admin,
                                TeamRole::Deployer => sokmo_mcp::MemberRole::Deployer,
                                TeamRole::Viewer => sokmo_mcp::MemberRole::Viewer,
                                TeamRole::Unknown => sokmo_mcp::MemberRole::Unknown,
                            },
                            last_active_at: member.join.last_active_at.map(time),
                        })
                        .collect(),
                })
            })
            .await
    }

    async fn server_metrics(
        &self,
        caller: &Caller,
        server_id: i64,
        window: sokmo_mcp::MetricsWindow,
    ) -> Result<sokmo_mcp::ServerMetrics> {
        self.context
            .clone()
            .scope(async {
                let server = reachable_server(caller, server_id).await?;
                let mut found = measurements(&server, window).await?;
                found.installed = installed(&server, allowed_sites(caller).as_deref()).await?;
                Ok(found)
            })
            .await
    }

    async fn server_security(&self, caller: &Caller, server_id: i64) -> Result<sokmo_mcp::ServerSecurity> {
        self.context
            .clone()
            .scope(async {
                let server = reachable_server(caller, server_id).await?;
                // The details name sites that a token for some sites may not know about.
                let detail = caller.sites.is_none() && {
                    use laravel::prelude::*;
                    let user = token_user(&self.call, server.team_id).await?;
                    user.can(crate::models::ServerPolicy::provision, &server)
                        .await
                        .map_err(internal)?
                };
                let report = Box::pin(SecurityReport::of(&server, detail)).await.map_err(internal)?;
                Ok(report.for_agent(server_id))
            })
            .await
    }

    async fn server_tuning(&self, caller: &Caller, server_id: i64) -> Result<sokmo_mcp::ServerTuning> {
        self.context
            .clone()
            .scope(async {
                let server = reachable_server(caller, server_id).await?;
                Box::pin(tuning::of(caller, &server)).await
            })
            .await
    }

    async fn apply_server_tuning(
        &self,
        caller: &Caller,
        input: sokmo_mcp::ApplyTuning,
    ) -> Result<sokmo_mcp::ServerTuning> {
        self.context
            .clone()
            .scope(async move {
                let user = admin_user(&self.call, caller).await?;
                let server = team_server(caller, input.server_id).await?;
                Box::pin(tuning::apply(&user, &server, caller, input.choice)).await
            })
            .await
    }

    async fn run_command(
        &self,
        caller: &Caller,
        site_id: i64,
        command: sokmo_mcp::AppCommand,
    ) -> Result<sokmo_mcp::CommandResult> {
        self.context.clone().scope(async {
            let site = authorized_site(&self.call, caller, site_id, true).await?;
            Box::pin(actions::site_data::run_command(&site, command)).await.map_err(|error| {
                if error.is::<SiteBusy>() {
                    return PanelError::Conflict(
                        "A current release is required. Wait for any queued or running deploy, setup or command to finish.".into()
                    );
                }
                match error.status().as_u16() {
                    422 => PanelError::InvalidInput(
                        "Allowed commands are migrate:status (Rust and PHP) and queue:restart (every site).".into()
                    ),
                    429 => PanelError::Conflict("Too many site actions. Try again in a minute.".into()),
                    _ => PanelError::Conflict("The command failed or timed out. Check the site and its logs.".into()),
                }
            })
        }).await
    }

    async fn create_database(&self, caller: &Caller, site_id: i64) -> Result<sokmo_mcp::DatabaseQueued> {
        self.context.clone().scope(async {
            let (user, site) = managed_site(&self.call, caller, site_id).await?;
            if site.server.team_id != site.team_id || site.server.known_status() != ServerStatus::Ready
                || site.server.switch_holds_work() || site.removing() || site.revoking_database()
                || actions::php_versions::site_busy(&site).await.map_err(internal)?
            {
                return Err(PanelError::Conflict("Wait for the site and server to be ready.".into()));
            }
            match (site.database.as_str(), site.database_server_id) {
                ("local", None) if site.server.role == ServerRole::AppDatabase => {}
                ("server", Some(_)) => {
                    let host = actions::databases::host(&site).await.map_err(|error| {
                        if error.status().as_u16() == 404 {
                            PanelError::NotFound("Database server not found in this team.".into())
                        } else {
                            internal(error)
                        }
                    })?;
                    if host.known_status() != ServerStatus::Ready || host.switch_holds_work() {
                        return Err(PanelError::Conflict("Wait for the database server to be ready.".into()));
                    }
                }
                _ => return Err(PanelError::InvalidInput("This site has no managed database placement.".into())),
            }
            if site.databases().exists().await.map_err(internal)? {
                return Err(PanelError::Conflict("This site already has a database. See its Database tab.".into()));
            }
            let database = site.database_name();
            Box::pin(actions::sites::retry_setup(&user, site)).await.map_err(|error| {
                if error.is::<laravel::validation::InvalidInput>() {
                    PanelError::Conflict("Wait for site setup or the environment update to finish.".into())
                } else {
                    internal(error)
                }
            })?;
            Ok(sokmo_mcp::DatabaseQueued {
                site_id, database,
                connection_details: "Site setup queued. After setup, see the site's Database tab. The app uses DATABASE_URL in .env.".into(),
            })
        }).await
    }

    async fn queue_status(&self, caller: &Caller, site_id: i64) -> Result<sokmo_mcp::QueueStatus> {
        self.context
            .clone()
            .scope(async move {
                let site = authorized_site(&self.call, caller, site_id, false).await?;
                require_language(&site)?;
                actions::site_data::queue(&site).await.map_err(|error| {
                    let locked = error.is::<actions::site_data::TableLocked>();
                    let words = if locked {
                        error.to_string()
                    } else {
                        "Queue status is unavailable.".into()
                    };
                    PanelError::Conflict(words)
                })
            })
            .await
    }

    async fn retry_failed_job(&self, caller: &Caller, site_id: i64, job_id: &str) -> Result<sokmo_mcp::JobRetried> {
        self.context
            .clone()
            .scope(async move {
                let site = authorized_site(&self.call, caller, site_id, true).await?;
                let id = JobId::parse(job_id)
                    .ok_or_else(|| PanelError::InvalidInput("Provide one UUID or numeric job ID.".into()))?;
                actions::site_data::run(&site, &QueueAction::Retry(id))
                    .await
                    .map_err(|error| {
                        let told = error.is::<actions::site_data::FailuresElsewhere>() || error.is::<SiteBusy>();
                        PanelError::Conflict(if told {
                            error.to_string()
                        } else if error.status().as_u16() == 429 {
                            "Too many queue actions. Try again in a minute.".into()
                        } else {
                            "Could not retry the failed job.".into()
                        })
                    })?;
                Ok(sokmo_mcp::JobRetried {
                    site_id,
                    job_id: job_id.to_owned(),
                })
            })
            .await
    }

    async fn list_env(&self, caller: &Caller, site_id: i64) -> Result<sokmo_mcp::EnvList> {
        self.context
            .clone()
            .scope(async move {
                let site = find_site(caller, site_id).await?;
                Ok(sokmo_mcp::EnvList {
                    keys: actions::environments::keys(&site),
                })
            })
            .await
    }

    async fn get_env(&self, caller: &Caller, site_id: i64, key: &str) -> Result<sokmo_mcp::EnvValue> {
        self.context
            .clone()
            .scope(async move {
                let (user, site) = managed_site(&self.call, caller, site_id).await?;
                let value = actions::environments::config_value(&user, &site, key)
                    .await
                    .map_err(|error| {
                        if error.status().as_u16() == 429 {
                            PanelError::Conflict("Too many reveals. Try again later.".into())
                        } else {
                            internal(error)
                        }
                    })?
                    .ok_or_else(|| PanelError::InvalidInput("Only Config values can be shown.".into()))?;
                Ok(sokmo_mcp::EnvValue { value })
            })
            .await
    }

    async fn set_env(&self, caller: &Caller, input: sokmo_mcp::SetEnv) -> Result<sokmo_mcp::EnvSaved> {
        use crate::actions::environments::UpdateEnvironment;
        use laravel::validation::Validate;
        self.context
            .clone()
            .scope(async move {
                let (user, site) = managed_site(&self.call, caller, input.site_id).await?;
                let change = UpdateEnvironment {
                    key: input.key,
                    value: input.value,
                    kind: input.kind.map(|kind| match kind {
                        sokmo_mcp::EnvType::Config => "config".into(),
                        sokmo_mcp::EnvType::Secret => "secret".into(),
                    }),
                    remove: false,
                    restart: input.restart,
                    replace_app_key: input.replace_app_key.and_then(|answer| answer.parse().ok()),
                    written: None,
                };
                change.validate().await.map_err(|_| {
                    PanelError::InvalidInput(
                        "Use an uppercase key and a single-line value of at most 4096 characters.".into(),
                    )
                })?;
                let site = Box::pin(actions::environments::save(&user, &site, std::slice::from_ref(&change))).await.map_err(|error| {
                    if let Some(errors) = error.downcast_ref::<laravel::validation::InvalidInput>() {
                        PanelError::InvalidInput(if let Some(revision) = errors.errors().get("app_key_revision").and_then(|all| all.first()) {
                            format!("The site has another APP_KEY, and the app can’t read what it encrypted with that one after a change: ask the person, then send the same call with replace_app_key set to {revision}.")
                        } else if let Some(reason) = errors.errors().get("horizon").and_then(|all| all.first()) {
                            reason.to_string()
                        } else {
                            "Check the value and site status. Wait for active operations to finish before retrying.".into()
                        })
                    } else {
                        internal(error)
                    }
                })?;
                Ok(sokmo_mcp::EnvSaved {
                    key: actions::environments::metadata(change.key, &site.environment_config_keys),
                    restarts: site.environment_pending_at.is_some() && site.environment_restart,
                })
            })
            .await
    }

    async fn set_visitors(&self, caller: &Caller, input: sokmo_mcp::SetVisitors) -> Result<sokmo_mcp::Visitors> {
        self.context
            .clone()
            .scope(async move {
                let user = admin_user(&self.call, caller).await?;
                let server = team_server(caller, input.server_id).await?;
                Box::pin(visitors::set(&user, &server, caller, input)).await
            })
            .await
    }

    async fn set_arrival(&self, caller: &Caller, input: sokmo_mcp::SetArrival) -> Result<sokmo_mcp::Arrival> {
        self.context
            .clone()
            .scope(async move {
                let (user, site) = managed_site(&self.call, caller, input.site_id).await?;
                Box::pin(arrival::set(&user, &site, input)).await
            })
            .await
    }

    async fn get_protection(&self, caller: &Caller, site_id: i64) -> Result<sokmo_mcp::Protection> {
        self.context
            .clone()
            .scope(async move {
                let mut site = authorized_site(&self.call, caller, site_id, false).await?;
                site.load(Site::server).await.map_err(internal)?;
                Box::pin(protection::of(&site)).await
            })
            .await
    }

    async fn set_protection(&self, caller: &Caller, input: sokmo_mcp::SetProtection) -> Result<sokmo_mcp::Protection> {
        self.context
            .clone()
            .scope(async move {
                let (user, site) = managed_site(&self.call, caller, input.site_id).await?;
                Box::pin(protection::set(&user, &site, input)).await
            })
            .await
    }

    async fn get_build(&self, caller: &Caller, site_id: i64) -> Result<sokmo_mcp::Build> {
        self.context
            .clone()
            .scope(async move {
                let mut site = authorized_site(&self.call, caller, site_id, false).await?;
                site.load(Site::server).await.map_err(internal)?;
                Box::pin(builds::of(&site)).await
            })
            .await
    }

    async fn set_build(&self, caller: &Caller, input: sokmo_mcp::SetBuild) -> Result<sokmo_mcp::Build> {
        self.context
            .clone()
            .scope(async move {
                let (user, site) = managed_site(&self.call, caller, input.site_id).await?;
                Box::pin(builds::set(&user, &site, input)).await
            })
            .await
    }

    async fn list_repositories(&self, caller: &Caller, search: &str) -> Result<sokmo_mcp::RepositoryList> {
        self.context
            .clone()
            .scope(async {
                may_create_sites(&self.call, caller).await?;
                let github = laravel::resolve::<crate::services::github::GitHub>()
                    .await
                    .map_err(internal)?;
                let catalog = github
                    .repositories(team(caller), false, search)
                    .await
                    .map_err(lookup_error)?;
                Ok(sokmo_mcp::RepositoryList {
                    repositories: catalog
                        .repositories
                        .into_iter()
                        .map(|r| sokmo_mcp::Repository {
                            full_name: r.full_name,
                            private: r.private,
                            default_branch: r.default_branch,
                            pushed_at: r.pushed_at,
                        })
                        .collect(),
                })
            })
            .await
    }

    async fn list_branches(&self, caller: &Caller, repository: &str) -> Result<sokmo_mcp::BranchList> {
        self.context
            .clone()
            .scope(async {
                may_create_sites(&self.call, caller).await?;
                let github = laravel::resolve::<crate::services::github::GitHub>()
                    .await
                    .map_err(internal)?;
                let branches = github.branches(team(caller), repository).await.map_err(lookup_error)?;
                Ok(sokmo_mcp::BranchList { branches })
            })
            .await
    }

    async fn dns_status(&self, caller: &Caller, server_id: i64, domain: &str) -> Result<sokmo_mcp::DnsStatus> {
        use crate::services::dns;
        self.context
            .clone()
            .scope(async {
                may_create_sites(&self.call, caller).await?;
                let server = team_server(caller, server_id).await?;
                let resolver = laravel::resolve::<dyn dns::Resolver>().await.map_err(internal)?;
                let name = domain.to_ascii_lowercase();
                let answer = actions::site_domains::dns_of(&name, &server.public_addresses(), &*resolver)
                    .await
                    .map_err(lookup_error)?;
                Ok(sokmo_mcp::DnsStatus {
                    addresses: answer.addresses,
                    status: answer.status.into(),
                    name: answer.name,
                    record_type: answer.record_type.into(),
                    value: answer.value,
                    records: answer
                        .records
                        .into_iter()
                        .map(|record| sokmo_mcp::DnsRecord {
                            record_type: record.record_type.into(),
                            value: record.value,
                            optional: record.optional,
                            found: record.found,
                        })
                        .collect(),
                    wrong: answer
                        .wrong
                        .into_iter()
                        .map(|record| sokmo_mcp::WrongDnsRecord {
                            record_type: record.record_type.into(),
                            address: record.address,
                        })
                        .collect(),
                    advice: answer.advice,
                })
            })
            .await
    }

    async fn inspect_repository(
        &self,
        caller: &Caller,
        repository: &str,
        branch: Option<&str>,
        folder: Option<&str>,
    ) -> Result<sokmo_mcp::RepositoryApp> {
        self.context
            .clone()
            .scope(async {
                may_create_sites(&self.call, caller).await?;
                new_sites::inspect(caller, repository, branch, folder).await
            })
            .await
    }

    async fn create_site(&self, caller: &Caller, site: sokmo_mcp::NewSite) -> Result<sokmo_mcp::SiteCreated> {
        use crate::actions::sites::NewSite;
        use crate::models::SitePolicy;
        use laravel::prelude::*;
        use laravel::validation::Validate;
        self.context
            .clone()
            .scope(async move {
                let user = admin_user(&self.call, caller).await?;
                if !user.can(SitePolicy::create, ()).await.map_err(internal)? {
                    return Err(admin_required());
                }
                let project_id = match &site.project {
                    Some(name) => Some(
                        Project::for_team(team(caller))
                            .get()
                            .await
                            .map_err(internal)?
                            .into_iter()
                            .find(|project| project.name.to_lowercase() == name.trim().to_lowercase())
                            .ok_or_else(|| {
                                PanelError::InvalidInput(
                                    "No project has this name. list_servers and list_sites name them.".into(),
                                )
                            })?
                            .public_id,
                    ),
                    None => None,
                };
                let whole = Box::pin(new_sites::fill_in(caller, &site)).await?;
                if whole.server.known_status() != ServerStatus::Ready {
                    return Err(PanelError::Conflict("Choose a ready server.".into()));
                }
                let input = NewSite {
                    builds_on: Some(whole.builds_on),
                    project_id,
                    database: site.database.map(|choice| match choice {
                        sokmo_mcp::DatabaseChoice::Local => "local".into(),
                        sokmo_mcp::DatabaseChoice::Server => "server".into(),
                        sokmo_mcp::DatabaseChoice::None => "none".into(),
                    }),
                    database_server_id: match whole.database_server_id {
                        Some(id) => Some(team_server(caller, id).await?.public_id),
                        None => None,
                    },
                    database_kind: whole.database_kind.map(|kind| new_sites::kind_key(kind).to_owned()),
                    database_version: site.database_version,
                    user_name: None,
                    database_user: None,
                    share_with: None,
                    redis: None,
                    server_id: whole.server.public_id,
                    name: whole.name,
                    domain: site.domain.to_ascii_lowercase(),
                    repository: site.repository,
                    branch: whole.branch,
                    runtime: whole.runtime,
                    php_version: whole.php_version,
                    binary_name: whole.binary_name,
                    port: site.port,
                    health_path: whole.health_path,
                    aliases: site
                        .aliases
                        .into_iter()
                        .map(|alias| alias.to_ascii_lowercase())
                        .collect(),
                    www_redirect: site.www_redirect,
                    workers: site.workers.unwrap_or(1),
                    queues: site.queues,
                };
                let invalid = |error: laravel::Error| {
                    if let Some(errors) = error.downcast_ref::<laravel::validation::InvalidInput>() {
                        PanelError::InvalidInput(
                            errors
                                .errors()
                                .values()
                                .flatten()
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(" "),
                        )
                    } else {
                        internal(error)
                    }
                };
                input.validate().await.map_err(|e| invalid(e.into()))?;
                let (site, _) = Box::pin(actions::sites::create(&user, team(caller), input))
                    .await
                    .map_err(invalid)?;
                Ok(sokmo_mcp::SiteCreated {
                    site_id: signed(site.id),
                    server_id: signed(site.server_id),
                    runtime: new_sites::runtime(site.runtime),
                    binary_name: (site.runtime != Runtime::Php).then_some(site.binary_name),
                    php_version: site.php_version,
                    name: site.name,
                    branch: site.branch,
                    health_path: site.health_path,
                    builds_on: builds::told(site.builds_on)?,
                    to_do: whole.to_do,
                })
            })
            .await
    }

    async fn create_connect_command(
        &self,
        caller: &Caller,
        server: sokmo_mcp::NewServer,
    ) -> Result<sokmo_mcp::ConnectCommand> {
        use crate::models::ServerPolicy;
        use laravel::prelude::*;
        self.context
            .clone()
            .scope(async move {
                let user = admin_user(&self.call, caller).await?;
                if !user.can(ServerPolicy::create, ()).await.map_err(internal)? {
                    return Err(admin_required());
                }
                let web_server = match server.web_server {
                    sokmo_mcp::WebServer::Caddy => WebServer::Caddy,
                    sokmo_mcp::WebServer::Nginx => WebServer::Nginx,
                };
                let command = actions::connect::draft(&user, None, None, None, Default::default(), web_server, None)
                    .await
                    .map_err(internal)?;
                Ok(sokmo_mcp::ConnectCommand {
                    command: command.command,
                    wget_command: command.wget_command,
                    expires_at: time(command.expires_at),
                })
            })
            .await
    }

    async fn list_servers(&self, caller: &Caller) -> Result<Vec<sokmo_mcp::Server>> {
        let team = team(caller);
        self.context
            .clone()
            .scope(async move {
                let mut query = Server::query().filter(Server::team_id.eq(team));
                if let Some(sites) = allowed_sites(caller) {
                    let hosts = Site::query()
                        .filter(Site::team_id.eq(team) & Site::id.is_in(sites))
                        .get()
                        .await
                        .map_err(internal)?;
                    query = query.filter(Server::id.is_in(hosts.iter().map(|site| site.server_id).collect::<Vec<_>>()));
                }
                let servers = query
                    .with(Server::project)
                    .order_by(Server::name)
                    .get()
                    .await
                    .map_err(internal)?;
                let mut programs = Server::programs_of(&servers).await.map_err(internal)?;
                let mut answers = visitors::of(caller, &servers).await?;
                let ids: Vec<u64> = servers.iter().map(|server| server.id).collect();
                let stopped = actions::database_answers::stopped_on(&ids).await.map_err(internal)?;

                Ok(servers
                    .into_iter()
                    .map(|server| sokmo_mcp::Server {
                        status: match server.known_status() {
                            ServerStatus::Waiting => sokmo_mcp::ServerStatus::Waiting,
                            ServerStatus::Provisioning => sokmo_mcp::ServerStatus::Provisioning,
                            ServerStatus::Ready => sokmo_mcp::ServerStatus::Ready,
                            ServerStatus::Failed => sokmo_mcp::ServerStatus::Failed,
                            ServerStatus::Unknown => sokmo_mcp::ServerStatus::Unknown,
                        },
                        visitors: answers.remove(&server.id),
                        databases: programs
                            .remove(&server.id)
                            .unwrap_or_default()
                            .into_iter()
                            .map(|program| sokmo_mcp::ServerDatabase {
                                stopped: stopped
                                    .get(&server.id)
                                    .and_then(|list| list.iter().find(|monitor| monitor.program() == program.kind))
                                    .map(|monitor| {
                                        stopped_database(
                                            program.kind,
                                            monitor.runs(),
                                            &server.name,
                                            monitor.failing_since,
                                        )
                                    }),
                                kind: program.kind.key().to_owned(),
                                version: program.version,
                                state: match program.state {
                                    ProgramState::Installing => "installing",
                                    ProgramState::Ready => "ready",
                                    ProgramState::Unknown => "unknown",
                                    ProgramState::Failed | ProgramState::Unclear => "failed",
                                }
                                .to_owned(),
                            })
                            .collect(),
                        project: server.project.name.clone(),
                        id: signed(server.id),
                        name: server.name,
                        ip_address: if server.ip_address.is_unspecified() {
                            String::new()
                        } else {
                            server.ip_address.to_string()
                        },
                        second_ip_address: server.second_ip_address.map(|address| address.to_string()),
                        role: server
                            .role
                            .provisioning()
                            .map_or("unknown", |role| role.as_str())
                            .to_owned(),
                        provider: match server.provider {
                            crate::models::Provider::Digitalocean => sokmo_mcp::Provider::Digitalocean,
                            crate::models::Provider::Hetzner => sokmo_mcp::Provider::Hetzner,
                            crate::models::Provider::Aws => sokmo_mcp::Provider::Aws,
                            crate::models::Provider::Vultr => sokmo_mcp::Provider::Vultr,
                            crate::models::Provider::Akamai => sokmo_mcp::Provider::Akamai,
                            crate::models::Provider::Google => sokmo_mcp::Provider::Google,
                            crate::models::Provider::Upcloud => sokmo_mcp::Provider::Upcloud,
                            crate::models::Provider::Hostinger => sokmo_mcp::Provider::Hostinger,
                            crate::models::Provider::Contabo => sokmo_mcp::Provider::Contabo,
                            crate::models::Provider::Ovh => sokmo_mcp::Provider::Ovh,
                            crate::models::Provider::Alibaba => sokmo_mcp::Provider::Alibaba,
                            crate::models::Provider::Unknown(name) => sokmo_mcp::Provider::Unknown(name),
                            crate::models::Provider::Custom => sokmo_mcp::Provider::Custom,
                        },
                        size_label: Some(server.size_label).filter(|label| !label.is_empty()),
                        provision_step: u8::try_from(server.provision_step).unwrap_or_default(),
                    })
                    .collect())
            })
            .await
    }

    async fn list_sites(&self, caller: &Caller, server_id: Option<i64>) -> Result<Vec<sokmo_mcp::Site>> {
        let team = team(caller);
        self.context
            .clone()
            .scope(async move {
                let mut query = Site::query().filter(Site::team_id.eq(team));
                if let Some(sites) = allowed_sites(caller) {
                    query = query.filter(Site::id.is_in(sites));
                }
                if let Some(server_id) = server_id {
                    let exists = Server::query()
                        .filter(Server::id.eq(id(server_id)) & Server::team_id.eq(team))
                        .exists()
                        .await
                        .map_err(internal)?;
                    if !exists {
                        return Err(PanelError::NotFound(format!(
                            "server {server_id} was not found in this team"
                        )));
                    }
                    query = query.filter(Site::server_id.eq(id(server_id)));
                }

                let mut sites = query
                    .order_by(Site::domain)
                    .with((Site::server, Site::current_release))
                    .get()
                    .await
                    .map_err(internal)?;
                Site::load_latest_check(&mut sites).await.map_err(internal)?;

                show_unchecked(&mut sites).await.map_err(internal)?;
                let projects = project_names(team).await?;
                Ok(sites.iter().map(|site| site_summary(site, &projects)).collect())
            })
            .await
    }

    async fn site_status(&self, caller: &Caller, site_id: i64) -> Result<sokmo_mcp::SiteStatus> {
        let caller = caller.clone();
        self.context
            .clone()
            .scope(async move {
                let mut site = find_site(&caller, site_id).await?;
                show_unchecked(std::slice::from_mut(&mut site))
                    .await
                    .map_err(internal)?;
                let last_deployment = deployments::latest(&site).await.map_err(internal)?;
                let daemons = site.daemons().order_by(Daemon::id).get().await.map_err(internal)?;
                let kept = kept_releases(&site).await?;
                let choices = if site.runtime == Runtime::Unknown {
                    Vec::new()
                } else {
                    actions::deployments::rollback_choices(&site).await.map_err(internal)?
                };
                let coverage = SiteCoverage::load(Of::Site(site.id)).await.map_err(internal)?;
                let changed = WhatChanged::load(&site).await.map_err(internal)?;
                let stops = WhereItStops::load(&site).await.map_err(internal)?;

                let stopped = SiteDatabaseStopped::of(&site).await.map_err(internal)?;

                Ok(sokmo_mcp::SiteStatus {
                    database_stopped: stopped.map(|stopped| {
                        stopped_database(stopped.kind, stopped.runs, &stopped.server_name, stopped.since)
                    }),
                    backups: coverage.into_iter().next().map(backups),
                    database_server: match site.database_server_id {
                        Some(host) => Some(team_server(&caller, signed(host)).await?.name),
                        None if site.database == "local" => Some(site.server.name.clone()),
                        None => None,
                    },
                    database_network: if site.database == "local" {
                        Some("local".into())
                    } else {
                        site.database_network.clone()
                    },
                    setup: site_setup(&site).await?,
                    arrival: arrival::of(&site),
                    site: site_summary(&site, &project_names(site.team_id).await?),
                    current_release: site.current_release.as_ref().map(release),
                    release_unknown: site.release_unknown(),
                    running_sha: site.running_sha(),
                    last_deployment,
                    daemons: daemons
                        .into_iter()
                        .map(|daemon| sokmo_mcp::Daemon {
                            kind: match daemon.kind {
                                Kind::Web => DaemonKind::Web,
                                Kind::Worker => DaemonKind::Worker,
                                Kind::Scheduler => DaemonKind::Scheduler,
                                Kind::Unknown => DaemonKind::Unknown,
                            },
                            unit_name: daemon.unit_name,
                            last_run_at: daemon.last_run_at.map(time),
                            stopped_at: daemon.stopped_at.map(time),
                            status: serde_json::to_value(daemon.status)
                                .ok()
                                .and_then(|value| value.as_str().map(str::to_owned))
                                .unwrap_or_default(),
                        })
                        .collect(),
                    releases_kept: kept
                        .iter()
                        .map(|kept| sokmo_mcp::Release {
                            can_roll_back: Some(choices.iter().any(|choice| choice.id == kept.id)),
                            ..release(kept)
                        })
                        .collect(),
                    stops_at: stops.map(|stops| sokmo_mcp::StopsAt {
                        repair: stops.reason.as_ref().and_then(|reason| reason.repair.clone()),
                        reason: stops.reason.map(|reason| reason.text),
                        asked_at: stops.asked_at.map(time),
                        last_error_count: stops.said.as_ref().map(|said| said.count),
                        last_error: stops.said.map(|said| said.line),
                    }),
                    changed_before: changed.map(|changed| sokmo_mcp::ChangedBefore {
                        since: time(changed.since),
                        hours: changed.hours,
                        changes: changed
                            .changes
                            .into_iter()
                            .map(|change| sokmo_mcp::SiteChange {
                                at: time(change.at),
                                what: change.what,
                                note: change.note,
                                by: change.by,
                            })
                            .collect(),
                    }),
                })
            })
            .await
    }

    async fn deploy_log(&self, caller: &Caller, site_id: i64, deployment_id: Option<i64>) -> Result<DeployLog> {
        let caller = caller.clone();
        self.context
            .clone()
            .scope(async move {
                let site = find_site(&caller, site_id).await?;
                let mut query = site.deployments().with(Deployment::release);
                if let Some(deployment_id) = deployment_id {
                    query = query.filter(Deployment::id.eq(id(deployment_id)));
                }
                let found = query
                    .order_by(Deployment::created_at.desc())
                    .order_by(Deployment::id.desc())
                    .first()
                    .await
                    .map_err(internal)?
                    .ok_or_else(|| match deployment_id {
                        Some(deployment_id) => {
                            PanelError::NotFound(format!("deployment {deployment_id} was not found for site {site_id}"))
                        }
                        None => PanelError::NotFound(format!("site {site_id} has no deployments yet")),
                    })?;
                let steps = found
                    .steps()
                    .order_by(DeploymentStep::position)
                    .get()
                    .await
                    .map_err(internal)?;
                let redactor = Redactor::for_deploy(&site, &found);

                Ok(DeployLog {
                    deployment: deployment(&found, &redactor),
                    steps: steps
                        .into_iter()
                        .map(|step| sokmo_mcp::DeploymentStep {
                            position: step.position,
                            key: step.key,
                            label: step.label,
                            status: match step.status {
                                StepStatus::Pending => sokmo_mcp::StepStatus::Pending,
                                StepStatus::Running => sokmo_mcp::StepStatus::Running,
                                StepStatus::Ok => sokmo_mcp::StepStatus::Ok,
                                StepStatus::Failed => sokmo_mcp::StepStatus::Failed,
                                StepStatus::Skipped => sokmo_mcp::StepStatus::Skipped,
                                StepStatus::Unknown => sokmo_mcp::StepStatus::Unknown,
                            },
                            output: plain_output(&redactor.redact(&step.output)),
                            duration_ms: step.duration_ms.and_then(|ms| u64::try_from(ms).ok()),
                        })
                        .collect(),
                })
            })
            .await
    }

    async fn app_log(&self, caller: &Caller, site_id: i64, daemon: DaemonKind, lines: u32) -> Result<AppLog> {
        let caller = caller.clone();
        self.context
            .clone()
            .scope(async move {
                let site = find_site(&caller, site_id).await?;
                require_language(&site)?;
                let remote = laravel::resolve::<dyn Remote>().await.map_err(internal)?;
                let kind = kind(daemon)?;
                let lines = actions::site_logs::tail(&*remote, &site, kind, lines)
                    .await
                    .map_err(|error| {
                        PanelError::Conflict(format!(
                            "Sokmo could not read the journal: {}",
                            Redactor::for_site(&site).redact(&error.to_string())
                        ))
                    })?;

                Ok(AppLog {
                    site_id,
                    unit_name: kind.unit_name(&site.slug),
                    lines,
                })
            })
            .await
    }

    async fn deploy_site(&self, caller: &Caller, site_id: i64, sha: &str) -> Result<DeploymentStarted> {
        let caller = caller.clone();
        let sha = sha.to_owned();
        self.context
            .clone()
            .scope(async move {
                let site = authorized_site(&self.call, &caller, site_id, true).await?;
                builds::told(site.builds_on)?;
                let mut releases = site
                    .releases()
                    .filter(Release::sha.eq(&sha))
                    .order_by(Release::id.desc())
                    .get()
                    .await
                    .map_err(internal)?;
                // The server makes a release for each build, also for one that failed.
                let there = releases.iter().position(|release| !release.is_gone()).unwrap_or(0);
                let actor = Actor::Agent(&caller.token_name);
                let begun = if releases.is_empty() {
                    if !server_builds::builds_here(&site) {
                        return Err(PanelError::InvalidInput(format!(
                            "No build of {sha} is known. Check site_status."
                        )));
                    }
                    Box::pin(build_commit(&site, &sha, actor)).await?
                } else {
                    let release = releases.swap_remove(there);
                    if release.is_gone() {
                        let again = server_builds::again(&site, &release, Trigger::Mcp, actor, Help::Nothing);
                        Box::pin(again).await
                    } else {
                        actions::deployments::deploy(&site, &release, Trigger::Mcp, actor).await
                    }
                };

                Ok(started(&begun.map_err(queue_error)?))
            })
            .await
    }

    async fn rollback_site(&self, caller: &Caller, site_id: i64, release_id: Option<i64>) -> Result<DeploymentStarted> {
        let caller = caller.clone();
        self.context
            .clone()
            .scope(async move {
                let site = authorized_site(&self.call, &caller, site_id, true).await?;
                let kept = kept_releases(&site).await?;

                let count = kept.len();
                let target = match release_id {
                    Some(release_id) => kept
                        .into_iter()
                        .find(|release| release.id == id(release_id))
                        .ok_or_else(|| {
                            PanelError::InvalidInput(format!(
                                "release {release_id} is not one of the {count} releases kept for site {site_id}"
                            ))
                        })?,
                    None => actions::deployments::rollback_target(&site)
                        .await
                        .map_err(internal)?
                        .ok_or_else(|| {
                            PanelError::InvalidInput("No previous healthy release is available.".to_owned())
                        })?,
                };
                if site.current_release_id == Some(target.id) {
                    return Err(PanelError::InvalidInput(
                        "The site is already serving that release.".to_owned(),
                    ));
                }

                let deployment = actions::deployments::rollback(&site, &target, Actor::Agent(&caller.token_name))
                    .await
                    .map_err(queue_error)?;

                Ok(started(&deployment))
            })
            .await
    }

    async fn restart_daemon(&self, caller: &Caller, site_id: i64, daemon: DaemonKind) -> Result<DaemonRestarted> {
        let caller = caller.clone();
        self.context
            .clone()
            .scope(async move {
                let site = authorized_site(&self.call, &caller, site_id, true).await?;
                if daemon == DaemonKind::Scheduler {
                    return Err(PanelError::InvalidInput(
                        "The systemd timer runs the scheduler every minute. It picks up the current release automatically.".to_owned(),
                    ));
                }
                let remote = laravel::resolve::<dyn Remote>().await.map_err(internal)?;
                let user = token_user(&self.call, site.team_id).await?;
                let kind = kind(daemon)?;
                let done = actions::sites::restart_for(&user, &*remote, &site, &[kind]).await;
                let state = done
                    .and_then(|done| done.into_iter().map(|(_, state)| state).collect::<laravel::Result<String>>())
                    .map_err(|error| PanelError::Conflict(format!("Sokmo could not restart the unit: {error}")))?;

                Ok(DaemonRestarted {
                    site_id,
                    unit_name: kind.unit_name(&site.slug),
                    status: state,
                })
            })
            .await
    }
}

/// Requests a minute for each token or connected app: enough to follow a deploy, and a stop for a
/// loop that got away.
const REQUESTS_PER_MINUTE: u32 = 120;

async fn throttle(kind: &str, id: u64) -> laravel::Result<()> {
    rate_limit::attempt(&format!("mcp:{kind}:{id}"), Limit::per_minute(REQUESTS_PER_MINUTE)).await??;
    Ok(())
}

impl TokenVerifier for Tokens {
    async fn verify(&self, token: &str) -> std::result::Result<Option<Caller>, VerifyError> {
        let hash = AccessToken::hash(token);
        let call = Arc::clone(&self.call);
        self.context
            .clone()
            .scope(async move {
                let (credential, team_id, token_name, scope, sites) =
                    if let Some(mut found) = AccessToken::first_where(AccessToken::token_hash.eq(&hash)).await? {
                        if !found.is_active().await? {
                            return Ok(None);
                        }
                        throttle("token", found.id).await?;
                        update!(found {
                            last_used_at: laravel::now()
                        })
                        .await?;
                        let sites = found.allowed_sites().await?;
                        (
                            Credential::Personal(found.id),
                            found.team_id,
                            found.name,
                            found.scope,
                            sites,
                        )
                    } else if let Some(grant) = actions::oauth::verify(&hash).await? {
                        throttle("grant", grant.id).await?;
                        (
                            Credential::Grant(grant.id),
                            grant.team_id,
                            grant.client.name.clone(),
                            grant.scope,
                            None,
                        )
                    } else {
                        return Ok(None);
                    };
                let allowed = match scope {
                    TokenScope::Read => Scope::Read,
                    TokenScope::Deploy => Scope::Deploy,
                    TokenScope::Admin => Scope::Admin,
                    TokenScope::Unknown => return Ok(None),
                };
                call.set_token(credential, scope);
                Ok(Some(Caller {
                    team_id: signed(team_id),
                    token_name,
                    scope: allowed,
                    sites: sites.map(|sites| sites.into_iter().map(signed).collect()),
                }))
            })
            .await
            .map_err(|error: laravel::Error| match error.downcast_ref::<TooManyAttempts>() {
                Some(limited) => VerifyError::RateLimited {
                    retry_after: limited.retry_after().into(),
                },
                None => VerifyError::Unavailable(error.to_string().into()),
            })
    }
}

impl AuditSink for Audit {
    async fn record(&self, entry: AuditEntry) -> std::result::Result<(), AuditError> {
        let call = Arc::clone(&self.call);
        self.context
            .clone()
            .scope(async move {
                let team_id = id(entry.team_id);
                // Show the site's domain where the call names a site of this team.
                let target = match entry.target.as_deref().and_then(|target| target.strip_prefix("site:")) {
                    Some(site_id) => match site_id.parse::<u64>() {
                        Ok(site_id) => Site::query()
                            .filter(Site::id.eq(site_id) & Site::team_id.eq(team_id))
                            .value(Site::domain)
                            .await?
                            .or(entry.target.clone()),
                        Err(_) => entry.target.clone(),
                    },
                    None if matches!(entry.tool.as_str(), "server_metrics" | "server_security" | "server_tuning" | "apply_server_tuning" | "set_visitors") && entry.outcome == AuditOutcome::Succeeded => {
                        match entry.target.as_deref().and_then(|value| value.strip_prefix("server:")?.parse::<u64>().ok()) {
                            Some(server_id) => Server::query()
                                .filter(Server::id.eq(server_id) & Server::team_id.eq(team_id))
                                .value(Server::name)
                                .await?
                                .or(entry.target.clone()),
                            None => entry.target.clone(),
                        }
                    }
                    None => entry.target.clone(),
                };
                let reason = match entry.outcome {
                    AuditOutcome::Failed(kind) => Some(kind.as_str()),
                    AuditOutcome::Succeeded | AuditOutcome::Denied => None,
                };

                once(create!(AuditLog {
                    team_id,
                    actor_type: ActorType::Agent,
                    actor_name: &entry.actor_name,
                    action: entry.tool.chars().take(40).collect::<String>(),
                    target: target.unwrap_or_default(),
                    result: entry.outcome.as_str(),
                    meta: json!({
                        "via": "mcp",
                        "key": entry.environment_key,
                        "command": entry.command,
                        "reason": reason,
                        "target": entry.target,
                        // Nested, so the diary line (which shows the top-level values) stays short.
                        "call": {
                            "token_id": call.token_id(),
                            "grant_id": call.grant_id(),
                            "token_name": entry.actor_name,
                            "required_scope": entry.tool.parse::<ToolName>().ok().map(|tool| tool.required_scope().to_string()),
                            "held_scope": call.scope(),
                            "ip": call.ip,
                        },
                    }),
                }))
                .await?;

                Ok(())
            })
            .await
            .map_err(|error: laravel::Error| AuditError(error.to_string().into()))
    }
}
