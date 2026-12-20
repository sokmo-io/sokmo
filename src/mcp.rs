//! The `sokmo-mcp` server over the panel's models: [`Panel`] answers the tools, [`Tokens`] checks
//! access tokens, and [`Audit`] writes one audit log row per tool call.
//!
//! The MCP transport may run tool calls on tasks of its own, where the application context (the
//! database connection, config, the container) is missing. Each of the three holds the context of
//! the HTTP request that carried the call and runs its work inside it.

use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};

use laravel::context::Context;
use laravel::model::{create, update};
use laravel::time::Timestamp;
use serde_json::json;
use sokmo_mcp::{
    AppLog, AuditEntry, AuditError, AuditOutcome, AuditSink, Caller, DaemonKind, DaemonRestarted, DeployLog,
    DeploymentStarted, PanelApi, PanelError, Scope, TokenVerifier, ToolName, VerifyError,
};

use crate::actions;
use crate::actions::deployments::{Actor, SiteBusy};
use crate::models::{
    AccessToken, ActorType, AuditLog, Daemon, DaemonKind as Kind, Deployment, DeploymentStatus as Status,
    DeploymentStep, HealthCheck, RELEASES_KEPT, Release, Runtime, Server, ServerStatus, Site, SiteStatus, StepStatus,
    TokenScope, Trigger,
};
use crate::services::remote::Remote;
use crate::support::redact::Redactor;

type Result<T> = std::result::Result<T, PanelError>;

pub struct Panel {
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
    token: Mutex<Option<(u64, TokenScope)>>,
}

impl Call {
    pub fn new(ip: Option<IpAddr>) -> Self {
        Self {
            ip,
            token: Mutex::default(),
        }
    }

    fn token(&self) -> Option<(u64, TokenScope)> {
        *self.token.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn scope(&self) -> Option<TokenScope> {
        self.token().map(|(_, scope)| scope)
    }

    /// The token's id, so the agents page counts its calls even after a rename.
    fn token_id(&self) -> Option<u64> {
        self.token().map(|(id, _)| id)
    }

    fn set_token(&self, token: &AccessToken) {
        *self.token.lock().unwrap_or_else(PoisonError::into_inner) = Some((token.id, token.scope));
    }
}

impl Panel {
    pub fn new(context: Context) -> Self {
        Self { context }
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

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn time(timestamp: Timestamp) -> String {
    timestamp.to_string()
}

async fn find_site(caller: &Caller, site_id: i64) -> Result<Site> {
    Site::query()
        .filter(Site::id.eq(id(site_id)) & Site::team_id.eq(team(caller)))
        .with((Site::server, Site::current_release, Site::latest_check))
        .first()
        .await
        .map_err(internal)?
        .ok_or_else(|| PanelError::NotFound(format!("site {site_id} was not found in this team")))
}

fn kind(daemon: DaemonKind) -> Kind {
    match daemon {
        DaemonKind::Web => Kind::Web,
        DaemonKind::Worker => Kind::Worker,
        DaemonKind::Scheduler => Kind::Scheduler,
    }
}

fn site_summary(site: &Site) -> sokmo_mcp::Site {
    sokmo_mcp::Site {
        id: signed(site.id),
        domain: site.domain.clone(),
        server_id: signed(site.server_id),
        server_name: site.server.name.clone(),
        repository: site.repository.clone(),
        branch: site.branch.clone(),
        runtime: match site.runtime {
            Runtime::Rust => sokmo_mcp::Runtime::Rust,
            Runtime::Go => sokmo_mcp::Runtime::Go,
            Runtime::Php => sokmo_mcp::Runtime::Php,
        },
        status: match site.status {
            SiteStatus::Up => sokmo_mcp::SiteState::Up,
            SiteStatus::Down => sokmo_mcp::SiteState::Down,
            SiteStatus::Deploying => sokmo_mcp::SiteState::Deploying,
            SiteStatus::Waiting => sokmo_mcp::SiteState::Waiting,
        },
        current_release_sha: site.current_release.as_ref().map(|release| release.sha.clone()),
        last_check: site.latest_check.as_ref().map(check),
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
        created_at: time(release.created_at),
    }
}

fn deployment(deployment: &Deployment, release: Option<&Release>) -> sokmo_mcp::Deployment {
    sokmo_mcp::Deployment {
        id: signed(deployment.id),
        sha: release.map(|release| release.sha.clone()),
        message: release.map(|release| release.message.lines().next().unwrap_or_default().to_owned()),
        trigger: match deployment.trigger {
            Trigger::Push => sokmo_mcp::Trigger::Push,
            Trigger::Manual => sokmo_mcp::Trigger::Manual,
            Trigger::Mcp => sokmo_mcp::Trigger::Mcp,
        },
        actor: deployment.actor.clone(),
        status: status(deployment.status),
        cause: deployment.cause.clone(),
        findings: deployment
            .findings
            .iter()
            .flat_map(|items| items.iter())
            .map(|item| item.message.clone())
            .collect(),
        restored_healthy: deployment.restored_healthy,
        started_at: deployment.started_at.map(time),
        finished_at: deployment.finished_at.map(time),
    }
}

fn status(status: Status) -> sokmo_mcp::DeploymentStatus {
    match status {
        Status::Queued => sokmo_mcp::DeploymentStatus::Queued,
        Status::Running => sokmo_mcp::DeploymentStatus::Running,
        Status::Succeeded => sokmo_mcp::DeploymentStatus::Succeeded,
        Status::Failed => sokmo_mcp::DeploymentStatus::Failed,
        Status::RolledBack => sokmo_mcp::DeploymentStatus::RolledBack,
    }
}

fn started(deployment: &Deployment) -> DeploymentStarted {
    DeploymentStarted {
        deployment_id: signed(deployment.id),
        site_id: signed(deployment.site_id),
        status: status(deployment.status),
    }
}

/// Maps the errors of queueing a deploy: a busy site is a conflict the agent can wait out.
fn queue_error(error: laravel::Error) -> PanelError {
    if error.is::<SiteBusy>() {
        PanelError::Conflict(
            "This site already has a deploy queued or running; follow it with deploy_log and try again after."
                .to_owned(),
        )
    } else {
        internal(error)
    }
}

/// The kept releases of a site, newest first.
async fn kept_releases(site: &Site) -> Result<Vec<Release>> {
    site.releases()
        .order_by(Release::created_at.desc())
        .order_by(Release::id.desc())
        .limit(RELEASES_KEPT)
        .get()
        .await
        .map_err(internal)
}

impl PanelApi for Panel {
    async fn list_servers(&self, caller: &Caller) -> Result<Vec<sokmo_mcp::Server>> {
        let team = team(caller);
        self.context
            .clone()
            .scope(async move {
                let servers = Server::query()
                    .filter(Server::team_id.eq(team))
                    .order_by(Server::name)
                    .get()
                    .await
                    .map_err(internal)?;

                Ok(servers
                    .into_iter()
                    .map(|server| sokmo_mcp::Server {
                        id: signed(server.id),
                        name: server.name,
                        ip_address: server.ip_address.to_string(),
                        provider: match server.provider {
                            crate::models::Provider::Digitalocean => sokmo_mcp::Provider::Digitalocean,
                            crate::models::Provider::Hetzner => sokmo_mcp::Provider::Hetzner,
                            crate::models::Provider::Aws => sokmo_mcp::Provider::Aws,
                            crate::models::Provider::Custom => sokmo_mcp::Provider::Custom,
                        },
                        size_label: Some(server.size_label).filter(|label| !label.is_empty()),
                        status: match server.status {
                            ServerStatus::Provisioning => sokmo_mcp::ServerStatus::Provisioning,
                            ServerStatus::Ready => sokmo_mcp::ServerStatus::Ready,
                            ServerStatus::Failed => sokmo_mcp::ServerStatus::Failed,
                        },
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

                let sites = query
                    .order_by(Site::domain)
                    .with((Site::server, Site::current_release, Site::latest_check))
                    .get()
                    .await
                    .map_err(internal)?;

                Ok(sites.iter().map(site_summary).collect())
            })
            .await
    }

    async fn site_status(&self, caller: &Caller, site_id: i64) -> Result<sokmo_mcp::SiteStatus> {
        let caller = caller.clone();
        self.context
            .clone()
            .scope(async move {
                let site = find_site(&caller, site_id).await?;
                let last = site
                    .deployments()
                    .with(Deployment::release)
                    .order_by(Deployment::created_at.desc())
                    .order_by(Deployment::id.desc())
                    .first()
                    .await
                    .map_err(internal)?;
                let daemons = site.daemons().order_by(Daemon::id).get().await.map_err(internal)?;
                let kept = kept_releases(&site).await?;

                Ok(sokmo_mcp::SiteStatus {
                    site: site_summary(&site),
                    current_release: site.current_release.as_ref().map(release),
                    last_deployment: last.as_ref().map(|last| deployment(last, Some(&last.release))),
                    daemons: daemons
                        .into_iter()
                        .map(|daemon| sokmo_mcp::Daemon {
                            kind: match daemon.kind {
                                Kind::Web => DaemonKind::Web,
                                Kind::Worker => DaemonKind::Worker,
                                Kind::Scheduler => DaemonKind::Scheduler,
                            },
                            unit_name: daemon.unit_name,
                            status: serde_json::to_value(daemon.status)
                                .ok()
                                .and_then(|value| value.as_str().map(str::to_owned))
                                .unwrap_or_default(),
                        })
                        .collect(),
                    releases_kept: kept.iter().map(release).collect(),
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
                let redactor = Redactor::for_site(&site);

                Ok(DeployLog {
                    deployment: deployment(&found, Some(&found.release)),
                    steps: steps
                        .into_iter()
                        .map(|step| sokmo_mcp::DeploymentStep {
                            position: u16::try_from(step.position).unwrap_or_default(),
                            key: step.key,
                            label: step.label,
                            status: match step.status {
                                StepStatus::Pending => sokmo_mcp::StepStatus::Pending,
                                StepStatus::Running => sokmo_mcp::StepStatus::Running,
                                StepStatus::Ok => sokmo_mcp::StepStatus::Ok,
                                StepStatus::Failed => sokmo_mcp::StepStatus::Failed,
                                StepStatus::Skipped => sokmo_mcp::StepStatus::Skipped,
                            },
                            output: redactor.redact(&step.output),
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
                let remote = laravel::resolve::<dyn Remote>().await.map_err(internal)?;
                let lines = actions::sites::journal(&*remote, &site, kind(daemon), lines)
                    .await
                    .map_err(|error| PanelError::Conflict(format!("Sokmo could not read the journal: {error}")))?;

                Ok(AppLog {
                    site_id,
                    unit_name: kind(daemon).unit_name(&site.slug()),
                    lines,
                })
            })
            .await
    }

    async fn deploy_site(&self, caller: &Caller, site_id: i64, sha: Option<&str>) -> Result<DeploymentStarted> {
        let caller = caller.clone();
        let sha = sha.map(str::to_lowercase);
        self.context
            .clone()
            .scope(async move {
                let site = find_site(&caller, site_id).await?;
                let releases = site
                    .releases()
                    .order_by(Release::created_at.desc())
                    .order_by(Release::id.desc())
                    .get()
                    .await
                    .map_err(internal)?;

                let release = match &sha {
                    Some(sha) => {
                        let matching: Vec<&Release> = releases
                            .iter()
                            .filter(|release| release.sha.starts_with(sha.as_str()))
                            .collect();
                        match matching.as_slice() {
                            [release] => (*release).clone(),
                            [] => {
                                return Err(PanelError::InvalidInput(format!(
                                    "No build of {sha} is known. Releases come from the GitHub Actions workflow: \
                                     push the commit to {} and deploy once its run succeeds.",
                                    site.branch
                                )));
                            }
                            _ => {
                                return Err(PanelError::InvalidInput(format!(
                                    "{sha} matches more than one release; give more of the SHA."
                                )));
                            }
                        }
                    }
                    None => releases
                        .iter()
                        .find(|release| release.github_artifact_id.is_some() || release.github_run_id.is_some())
                        .cloned()
                        .ok_or_else(|| {
                            PanelError::InvalidInput(
                                "This site has no build yet. Push to its branch so the workflow builds one.".to_owned(),
                            )
                        })?,
                };

                let deployment =
                    actions::deployments::deploy(&site, &release, Trigger::Mcp, Actor::Agent(&caller.token_name))
                        .await
                        .map_err(queue_error)?;

                Ok(started(&deployment))
            })
            .await
    }

    async fn rollback_site(&self, caller: &Caller, site_id: i64, release_id: Option<i64>) -> Result<DeploymentStarted> {
        let caller = caller.clone();
        self.context
            .clone()
            .scope(async move {
                let site = find_site(&caller, site_id).await?;
                let kept = kept_releases(&site).await?;

                let target = match release_id {
                    Some(release_id) => kept.into_iter().find(|release| release.id == id(release_id)).ok_or_else(|| {
                        PanelError::InvalidInput(format!(
                            "release {release_id} is not one of the {RELEASES_KEPT} releases kept for site {site_id}"
                        ))
                    })?,
                    None => {
                        let current = site.current_release_id;
                        kept.into_iter()
                            .skip_while(|release| Some(release.id) != current)
                            .nth(1)
                            .ok_or_else(|| {
                                PanelError::InvalidInput(
                                    "There is no earlier release kept on the server to roll back to.".to_owned(),
                                )
                            })?
                    }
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
                let site = find_site(&caller, site_id).await?;
                if daemon == DaemonKind::Scheduler {
                    return Err(PanelError::InvalidInput(
                        "The systemd timer runs the scheduler every minute. It picks up the current release automatically.".to_owned(),
                    ));
                }
                let remote = laravel::resolve::<dyn Remote>().await.map_err(internal)?;
                let state = actions::sites::restart(&*remote, &site, kind(daemon))
                    .await
                    .map_err(|error| PanelError::Conflict(format!("Sokmo could not restart the unit: {error}")))?;

                Ok(DaemonRestarted {
                    site_id,
                    unit_name: kind(daemon).unit_name(&site.slug()),
                    status: state,
                })
            })
            .await
    }
}

impl TokenVerifier for Tokens {
    async fn verify(&self, token: &str) -> std::result::Result<Option<Caller>, VerifyError> {
        let hash = AccessToken::hash(token);
        let call = Arc::clone(&self.call);
        self.context
            .clone()
            .scope(async move {
                let Some(mut found) = AccessToken::first_where(AccessToken::token_hash.eq(&hash)).await? else {
                    return Ok(None);
                };
                update!(found {
                    last_used_at: laravel::now()
                })
                .await?;
                call.set_token(&found);

                Ok(Some(Caller {
                    team_id: signed(found.team_id),
                    token_name: found.name,
                    scope: match found.scope {
                        TokenScope::Read => Scope::Read,
                        TokenScope::Deploy => Scope::Deploy,
                        TokenScope::Admin => Scope::Admin,
                    },
                }))
            })
            .await
            .map_err(|error: laravel::Error| VerifyError(error.to_string().into()))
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
                    None => entry.target.clone(),
                };
                let reason = match entry.outcome {
                    AuditOutcome::Failed(kind) => Some(kind.as_str()),
                    AuditOutcome::Succeeded | AuditOutcome::Denied => None,
                };

                create!(AuditLog {
                    team_id,
                    actor_type: ActorType::Agent,
                    actor_name: &entry.actor_name,
                    action: entry.tool.chars().take(40).collect::<String>(),
                    target: target.unwrap_or_default(),
                    result: entry.outcome.as_str(),
                    meta: json!({
                        "via": "mcp",
                        "reason": reason,
                        "target": entry.target,
                        // Nested, so the diary line (which shows the top-level values) stays short.
                        "call": {
                            "token_id": call.token_id(),
                            "token_name": entry.actor_name,
                            "required_scope": entry.tool.parse::<ToolName>().ok().map(|tool| tool.required_scope().to_string()),
                            "held_scope": call.scope(),
                            "ip": call.ip,
                        },
                    }),
                })
                .await?;

                Ok(())
            })
            .await
            .map_err(|error: laravel::Error| AuditError(error.to_string().into()))
    }
}
