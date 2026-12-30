//! In-memory [`PanelApi`], [`TokenVerifier`] and [`AuditSink`], for tests.
//!
//! They keep everything in a mutex and do no I/O. Use them to test the MCP endpoint without a
//! database; they are not meant for production.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::audit::{AuditEntry, AuditError, AuditSink};
use crate::auth::{TokenVerifier, VerifyError};
use crate::panel::{
    AppLog, Caller, DaemonKind, DaemonRestarted, DeployLog, Deployment, DeploymentStarted, DeploymentStatus, Member,
    MemberList, PanelApi, PanelError, Server, Site, SiteStatus, Trigger,
};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A test that panicked while holding the lock leaves usable data behind.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A team's site with its deployments and journal lines.
#[derive(Debug)]
struct SiteEntry {
    team_id: i64,
    status: SiteStatus,
    deployments: Vec<DeployLog>,
    journal: HashMap<DaemonKind, Vec<String>>,
}

#[derive(Debug, Default)]
struct State {
    servers: Vec<(i64, Server)>,
    sites: Vec<SiteEntry>,
    members: Vec<(i64, Member)>,
    next_deployment_id: i64,
}

impl State {
    fn site_mut(&mut self, caller: &Caller, site_id: i64) -> Result<&mut SiteEntry, PanelError> {
        find_site(&mut self.sites, caller, site_id)
    }

    fn server(&self, caller: &Caller, server_id: i64) -> Result<(), PanelError> {
        let there = self
            .servers
            .iter()
            .any(|(team, server)| *team == caller.team_id && server.id == server_id);
        let reached = caller.sites.is_none()
            || self.sites.iter().any(|entry| {
                entry.team_id == caller.team_id
                    && entry.status.site.server_id == server_id
                    && caller.may_reach(entry.status.site.id)
            });
        if there && reached {
            Ok(())
        } else {
            Err(PanelError::NotFound("Server not found in this team.".into()))
        }
    }

    fn queue(&mut self, caller: &Caller, site_id: i64, sha: Option<String>) -> Result<DeploymentStarted, PanelError> {
        let entry = find_site(&mut self.sites, caller, site_id)?;
        let busy = entry.deployments.last().is_some_and(|log| {
            matches!(
                log.deployment.status,
                DeploymentStatus::Queued | DeploymentStatus::Running
            )
        });
        if busy {
            return Err(PanelError::Conflict(format!(
                "site {site_id} already has a deploy queued or running; follow it with deploy_log"
            )));
        }
        self.next_deployment_id += 1;
        let deployment = Deployment {
            id: self.next_deployment_id,
            sha,
            message: None,
            built_with: None,
            trigger: Trigger::Mcp,
            actor: caller.token_name.clone(),
            status: DeploymentStatus::Queued,
            cause: None,
            build_stopped: false,
            findings: Vec::new(),
            finding_details: Vec::new(),
            restored_healthy: None,
            started_at: None,
            finished_at: None,
        };
        entry.status.last_deployment = Some(deployment.clone());
        entry.deployments.push(DeployLog {
            deployment,
            steps: Vec::new(),
        });
        Ok(DeploymentStarted {
            deployment_id: self.next_deployment_id,
            site_id,
            status: DeploymentStatus::Queued,
        })
    }
}

fn find_site<'a>(sites: &'a mut [SiteEntry], caller: &Caller, site_id: i64) -> Result<&'a mut SiteEntry, PanelError> {
    sites
        .iter_mut()
        .find(|entry| caller.may_reach(site_id) && entry.team_id == caller.team_id && entry.status.site.id == site_id)
        .ok_or_else(|| site_not_found(site_id))
}

fn site_not_found(site_id: i64) -> PanelError {
    PanelError::NotFound(format!("site {site_id} was not found in this team"))
}

/// A [`PanelApi`] over data held in memory, scoped by team like the real one.
#[derive(Debug, Default)]
pub struct InMemoryPanel {
    state: Mutex<State>,
}

impl InMemoryPanel {
    /// An empty panel.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a server owned by `team_id`.
    #[must_use]
    pub fn with_server(self, team_id: i64, server: Server) -> Self {
        lock(&self.state).servers.push((team_id, server));
        self
    }

    /// Add a person to `team_id`.
    #[must_use]
    pub fn with_member(self, team_id: i64, member: Member) -> Self {
        lock(&self.state).members.push((team_id, member));
        self
    }

    /// Add a site owned by `team_id`, with its past deployments (oldest first).
    #[must_use]
    pub fn with_site(self, team_id: i64, status: SiteStatus, deployments: Vec<DeployLog>) -> Self {
        {
            let mut state = lock(&self.state);
            let highest = deployments.iter().map(|log| log.deployment.id).max().unwrap_or(0);
            state.next_deployment_id = state.next_deployment_id.max(highest);
            state.sites.push(SiteEntry {
                team_id,
                status,
                deployments,
                journal: HashMap::new(),
            });
        }
        self
    }

    /// Set the journal lines of one of a site's units.
    #[must_use]
    pub fn with_journal(self, site_id: i64, daemon: DaemonKind, lines: Vec<String>) -> Self {
        if let Some(entry) = lock(&self.state)
            .sites
            .iter_mut()
            .find(|entry| entry.status.site.id == site_id)
        {
            entry.journal.insert(daemon, lines);
        }
        self
    }
}

impl PanelApi for InMemoryPanel {
    async fn list_members(&self, caller: &Caller) -> Result<MemberList, PanelError> {
        let state = lock(&self.state);
        Ok(MemberList {
            members: state
                .members
                .iter()
                .filter(|(team, _)| *team == caller.team_id)
                .map(|(_, member)| member.clone())
                .collect(),
        })
    }

    async fn server_metrics(
        &self,
        caller: &Caller,
        server_id: i64,
        window: crate::MetricsWindow,
    ) -> Result<crate::ServerMetrics, PanelError> {
        lock(&self.state).server(caller, server_id)?;
        Ok(crate::ServerMetrics {
            server_id,
            window,
            status: crate::MeasurementStatus::Missing,
            latest: None,
            history: vec![],
            installed: vec![],
        })
    }

    async fn server_security(&self, caller: &Caller, server_id: i64) -> Result<crate::ServerSecurity, PanelError> {
        lock(&self.state).server(caller, server_id)?;
        Ok(crate::ServerSecurity {
            server_id,
            looked_at: None,
            old: false,
            agent_needed: None,
            to_look_at: 0,
            not_read: 0,
            things: None,
            accepted: None,
            fine: None,
        })
    }

    async fn run_command(
        &self,
        caller: &Caller,
        site_id: i64,
        _: crate::AppCommand,
    ) -> Result<crate::CommandResult, PanelError> {
        lock(&self.state).site_mut(caller, site_id)?;
        Err(PanelError::Conflict("No application in memory.".into()))
    }

    async fn create_database(&self, caller: &Caller, site_id: i64) -> Result<crate::DatabaseQueued, PanelError> {
        lock(&self.state).site_mut(caller, site_id)?;
        Err(PanelError::Conflict("No database in memory.".into()))
    }

    async fn list_env(&self, caller: &Caller, site_id: i64) -> Result<crate::EnvList, PanelError> {
        lock(&self.state).site_mut(caller, site_id)?;
        Ok(crate::EnvList { keys: vec![] })
    }
    async fn get_env(&self, _: &Caller, _: i64, _: &str) -> Result<crate::EnvValue, PanelError> {
        Err(PanelError::NotFound("No environment in memory".into()))
    }
    async fn set_env(&self, _: &Caller, _: crate::SetEnv) -> Result<crate::EnvSaved, PanelError> {
        Err(PanelError::Conflict("No environment in memory".into()))
    }

    async fn server_tuning(&self, caller: &Caller, server_id: i64) -> Result<crate::ServerTuning, PanelError> {
        lock(&self.state).server(caller, server_id)?;
        Ok(crate::ServerTuning {
            server_id,
            can_change: Vec::new(),
            direct: Vec::new(),
            can_go_back: Vec::new(),
            stay: Vec::new(),
            refused: None,
            last_run: None,
        })
    }

    async fn apply_server_tuning(&self, _: &Caller, _: crate::ApplyTuning) -> Result<crate::ServerTuning, PanelError> {
        Err(PanelError::Conflict("No database in memory".into()))
    }

    async fn set_visitors(&self, _: &Caller, _: crate::SetVisitors) -> Result<crate::Visitors, PanelError> {
        Err(PanelError::Conflict("No web server in memory".into()))
    }

    async fn set_arrival(&self, _: &Caller, _: crate::SetArrival) -> Result<crate::Arrival, PanelError> {
        Err(PanelError::Conflict("No web server in memory".into()))
    }

    async fn get_protection(&self, _: &Caller, _: i64) -> Result<crate::Protection, PanelError> {
        Err(PanelError::Conflict("No web server in memory".into()))
    }

    async fn set_protection(&self, _: &Caller, _: crate::SetProtection) -> Result<crate::Protection, PanelError> {
        Err(PanelError::Conflict("No web server in memory".into()))
    }

    async fn get_build(&self, _: &Caller, _: i64) -> Result<crate::Build, PanelError> {
        Err(PanelError::Conflict("No builds in memory".into()))
    }

    async fn set_build(&self, _: &Caller, _: crate::SetBuild) -> Result<crate::Build, PanelError> {
        Err(PanelError::Conflict("No builds in memory".into()))
    }

    async fn list_repositories(&self, _: &Caller, _: &str) -> Result<crate::RepositoryList, PanelError> {
        Ok(crate::RepositoryList { repositories: vec![] })
    }
    async fn list_branches(&self, _: &Caller, _: &str) -> Result<crate::BranchList, PanelError> {
        Err(PanelError::NotFound("No GitHub installation".into()))
    }
    async fn inspect_repository(
        &self,
        _: &Caller,
        _: &str,
        _: Option<&str>,
        _: Option<&str>,
    ) -> Result<crate::RepositoryApp, PanelError> {
        Err(PanelError::NotFound("No GitHub installation".into()))
    }
    async fn dns_status(&self, caller: &Caller, server_id: i64, domain: &str) -> Result<crate::DnsStatus, PanelError> {
        let server = self
            .list_servers(caller)
            .await?
            .into_iter()
            .find(|s| s.id == server_id)
            .ok_or_else(|| PanelError::NotFound("Unknown server".into()))?;
        let value: std::net::IpAddr = server.ip_address.parse().map_err(PanelError::internal)?;
        let record_type = if value.is_ipv4() { "A" } else { "AAAA" };
        Ok(crate::DnsStatus {
            addresses: vec![],
            status: "missing".into(),
            name: domain.into(),
            value,
            record_type: record_type.into(),
            records: vec![crate::DnsRecord {
                record_type: record_type.into(),
                value,
                optional: false,
                found: false,
            }],
            wrong: vec![],
            advice: None,
        })
    }
    async fn create_site(&self, _: &Caller, _: crate::NewSite) -> Result<crate::SiteCreated, PanelError> {
        Err(PanelError::Conflict("No server setup in memory".into()))
    }
    async fn create_connect_command(
        &self,
        _: &Caller,
        _: crate::NewServer,
    ) -> Result<crate::ConnectCommand, PanelError> {
        Ok(crate::ConnectCommand {
            command: "curl -fsSL https://panel.test/connect/example | sudo bash".into(),
            wget_command: "wget -qO- https://panel.test/connect/example | sudo bash".into(),
            expires_at: "2030-01-01T00:00:00Z".into(),
        })
    }
    async fn list_servers(&self, caller: &Caller) -> Result<Vec<Server>, PanelError> {
        Ok(lock(&self.state)
            .servers
            .iter()
            .filter(|(team_id, _)| *team_id == caller.team_id)
            .map(|(_, server)| server.clone())
            .collect())
    }

    async fn list_sites(&self, caller: &Caller, server_id: Option<i64>) -> Result<Vec<Site>, PanelError> {
        Ok(lock(&self.state)
            .sites
            .iter()
            .filter(|entry| entry.team_id == caller.team_id)
            .map(|entry| &entry.status.site)
            .filter(|site| server_id.is_none_or(|server| site.server_id == server))
            .cloned()
            .collect())
    }

    async fn queue_status(&self, caller: &Caller, site_id: i64) -> Result<crate::QueueStatus, PanelError> {
        lock(&self.state).site_mut(caller, site_id)?;
        Ok(crate::QueueStatus {
            state: crate::QueueState::Ready,
            connection: Some("database".into()),
            driver: crate::QueueDriver::Database,
            waits_for_restart: false,
            failed_store: crate::FailedStore::Here,
            missing_tables: vec![],
            origins: Some(vec![]),
            queues: vec![],
            failed: vec![],
        })
    }

    async fn retry_failed_job(
        &self,
        caller: &Caller,
        site_id: i64,
        _job_id: &str,
    ) -> Result<crate::JobRetried, PanelError> {
        lock(&self.state).site_mut(caller, site_id)?;
        Err(PanelError::NotFound("No failed jobs".into()))
    }

    async fn site_status(&self, caller: &Caller, site_id: i64) -> Result<SiteStatus, PanelError> {
        Ok(lock(&self.state).site_mut(caller, site_id)?.status.clone())
    }

    async fn deploy_log(
        &self,
        caller: &Caller,
        site_id: i64,
        deployment_id: Option<i64>,
    ) -> Result<DeployLog, PanelError> {
        let mut state = lock(&self.state);
        let entry = state.site_mut(caller, site_id)?;
        let log = match deployment_id {
            None => entry.deployments.last(),
            Some(id) => entry.deployments.iter().find(|log| log.deployment.id == id),
        };
        log.cloned().ok_or_else(|| match deployment_id {
            None => PanelError::NotFound(format!("site {site_id} has no deployments yet")),
            Some(id) => PanelError::NotFound(format!("deployment {id} was not found for site {site_id}")),
        })
    }

    async fn app_log(
        &self,
        caller: &Caller,
        site_id: i64,
        daemon: DaemonKind,
        lines: u32,
    ) -> Result<AppLog, PanelError> {
        let mut state = lock(&self.state);
        let entry = state.site_mut(caller, site_id)?;
        let unit_name = entry
            .status
            .daemons
            .iter()
            .find(|unit| unit.kind == daemon)
            .map(|unit| unit.unit_name.clone())
            .ok_or_else(|| PanelError::NotFound(format!("site {site_id} has no {} unit", daemon.as_str())))?;
        let journal = entry.journal.get(&daemon).map(Vec::as_slice).unwrap_or_default();
        let wanted = usize::try_from(lines).unwrap_or(usize::MAX);
        let skip = journal.len().saturating_sub(wanted);
        Ok(AppLog {
            site_id,
            unit_name,
            lines: journal.iter().skip(skip).cloned().collect(),
        })
    }

    async fn deploy_site(&self, caller: &Caller, site_id: i64, sha: &str) -> Result<DeploymentStarted, PanelError> {
        lock(&self.state).queue(caller, site_id, Some(sha.to_owned()))
    }

    async fn rollback_site(
        &self,
        caller: &Caller,
        site_id: i64,
        release_id: Option<i64>,
    ) -> Result<DeploymentStarted, PanelError> {
        let mut state = lock(&self.state);
        let kept = &state.site_mut(caller, site_id)?.status.releases_kept;
        let release = match release_id {
            None => kept.get(1).ok_or_else(|| {
                PanelError::NotFound(format!("site {site_id} keeps no release older than the live one"))
            })?,
            Some(id) => kept
                .iter()
                .find(|release| release.id == id)
                .ok_or_else(|| PanelError::NotFound(format!("release {id} is not kept for site {site_id}")))?,
        };
        let sha = release.sha.clone();
        state.queue(caller, site_id, Some(sha))
    }

    async fn restart_daemon(
        &self,
        caller: &Caller,
        site_id: i64,
        daemon: DaemonKind,
    ) -> Result<DaemonRestarted, PanelError> {
        let mut state = lock(&self.state);
        let entry = state.site_mut(caller, site_id)?;
        let unit = entry
            .status
            .daemons
            .iter_mut()
            .find(|unit| unit.kind == daemon)
            .ok_or_else(|| PanelError::NotFound(format!("site {site_id} has no {} unit", daemon.as_str())))?;
        "active".clone_into(&mut unit.status);
        Ok(DaemonRestarted {
            site_id,
            unit_name: unit.unit_name.clone(),
            status: unit.status.clone(),
        })
    }
}

/// A [`TokenVerifier`] over a fixed list of plain tokens.
#[derive(Debug, Default)]
pub struct InMemoryVerifier {
    tokens: HashMap<String, Caller>,
}

impl InMemoryVerifier {
    /// A verifier that knows no tokens.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Accept `token` as `caller`.
    #[must_use]
    pub fn with_token(mut self, token: impl Into<String>, caller: Caller) -> Self {
        self.tokens.insert(token.into(), caller);
        self
    }
}

impl TokenVerifier for InMemoryVerifier {
    async fn verify(&self, token: &str) -> Result<Option<Caller>, VerifyError> {
        Ok(self.tokens.get(token).cloned())
    }
}

/// An [`AuditSink`] that keeps the entries in memory.
#[derive(Debug, Default)]
pub struct InMemoryAudit {
    entries: Mutex<Vec<AuditEntry>>,
}

impl InMemoryAudit {
    /// An empty audit log.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The entries so far, oldest first.
    #[must_use]
    pub fn entries(&self) -> Vec<AuditEntry> {
        lock(&self.entries).clone()
    }
}

impl AuditSink for InMemoryAudit {
    async fn record(&self, entry: AuditEntry) -> Result<(), AuditError> {
        lock(&self.entries).push(entry);
        Ok(())
    }
}
