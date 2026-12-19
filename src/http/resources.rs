//! Response structs shared by several pages. Pages get these, never whole models.

use std::net::IpAddr;

use laravel::model::IntoEager;
use laravel::prelude::*;
use laravel::time::{Dates, Timestamp};
use serde::Serialize;
use serde_json::Value;

use crate::models::{
    ActorType, AuditLog, Deployment, DeploymentStatus, Runtime, Server, ServerMetric, ServerStatus, SetupStatus, Site,
    SiteStatus, short_sha,
};

#[derive(Serialize)]
pub struct ServerCard {
    pub id: u64,
    pub name: String,
    pub ip_address: IpAddr,
    pub size_label: String,
    pub status: ServerStatus,
    pub provision_step: i16,
    /// The latest snapshot's 1-minute load per CPU, 0 to 100. The four metrics are left out when
    /// there is no snapshot from the last [`METRICS_FRESH_SECONDS`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_percent: Option<f32>,
    /// The fuller of `/` and `/home`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_used_percent: Option<i16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem_used_percent: Option<i16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reboot_required: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metrics_at: Option<Timestamp>,
    pub sites: Vec<SiteCard>,
}

/// How old a snapshot may be for the server cards to show it: three missed runs.
pub const METRICS_FRESH_SECONDS: i64 = 20 * 60;

/// The server page's metrics: the latest snapshot and the last 24 hours.
#[derive(Serialize)]
pub struct ServerMetrics {
    pub latest: MetricsSnapshot,
    /// Oldest first, one point per snapshot (every 5 minutes).
    pub series: Vec<MetricsPoint>,
}

/// One snapshot. A value is `null` when its script failed (see `errors`); the update counts are
/// also `null` when the server could not tell.
#[derive(Serialize)]
pub struct MetricsSnapshot {
    pub captured_at: Timestamp,
    pub cpu_percent: Option<f32>,
    pub disk_used_percent: Option<i16>,
    pub root_total_bytes: Option<i64>,
    pub root_used_bytes: Option<i64>,
    pub root_free_bytes: Option<i64>,
    pub root_used_percent: Option<i16>,
    pub root_inodes_used_percent: Option<i16>,
    pub home_same_fs: Option<bool>,
    pub home_total_bytes: Option<i64>,
    pub home_used_bytes: Option<i64>,
    pub home_free_bytes: Option<i64>,
    pub home_used_percent: Option<i16>,
    pub home_inodes_used_percent: Option<i16>,
    pub mem_total_bytes: Option<i64>,
    pub mem_used_bytes: Option<i64>,
    pub mem_available_bytes: Option<i64>,
    pub mem_used_percent: Option<i16>,
    pub swap_total_bytes: Option<i64>,
    pub swap_used_bytes: Option<i64>,
    pub swap_used_percent: Option<i16>,
    pub load_1m: Option<f64>,
    pub load_5m: Option<f64>,
    pub load_15m: Option<f64>,
    pub cpus: Option<i32>,
    pub reboot_required: Option<bool>,
    /// The packages that asked for the reboot.
    pub reboot_required_packages: Vec<String>,
    pub kernel_running: Option<String>,
    pub updates_pending: Option<i32>,
    pub security_updates_pending: Option<i32>,
    pub services_need_restart: Option<i32>,
    pub uptime_seconds: Option<i64>,
    /// One line per script that failed, such as `memory.sh: exit status 1: [err] ...`.
    pub errors: Vec<String>,
}

#[derive(Serialize)]
pub struct MetricsPoint {
    pub captured_at: Timestamp,
    pub cpu_percent: Option<f32>,
    pub load_1m: Option<f64>,
    pub disk_used_percent: Option<i16>,
    pub mem_used_percent: Option<i16>,
    pub swap_used_percent: Option<i16>,
}

impl ServerMetrics {
    /// The latest snapshot and the last 24 hours, or `None` before the first snapshot.
    pub async fn for_server(server_id: u64) -> laravel::Result<Option<Self>> {
        let Some(latest) = ServerMetric::query()
            .filter(ServerMetric::server_id.eq(server_id))
            .order_by(ServerMetric::captured_at.desc())
            .order_by(ServerMetric::id.desc())
            .first()
            .await?
        else {
            return Ok(None);
        };

        let since = laravel::now().minus(24.hours());
        let series = ServerMetric::query()
            .filter(ServerMetric::server_id.eq(server_id) & ServerMetric::captured_at.ge(since))
            .order_by(ServerMetric::captured_at)
            .order_by(ServerMetric::id)
            .get()
            .await?
            .iter()
            .map(MetricsPoint::from)
            .collect();

        Ok(Some(Self {
            latest: MetricsSnapshot::from(latest),
            series,
        }))
    }
}

impl From<&ServerMetric> for MetricsPoint {
    fn from(metric: &ServerMetric) -> Self {
        Self {
            captured_at: metric.captured_at,
            cpu_percent: metric.cpu_percent(),
            load_1m: metric.load_1m,
            disk_used_percent: metric.disk_used_percent(),
            mem_used_percent: metric.mem_used_percent,
            swap_used_percent: metric.swap_used_percent,
        }
    }
}

impl From<ServerMetric> for MetricsSnapshot {
    fn from(metric: ServerMetric) -> Self {
        let list = |text: Option<String>, separator: char| -> Vec<String> {
            text.map(|text| {
                text.split(separator)
                    .filter(|item| !item.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
        };

        Self {
            captured_at: metric.captured_at,
            cpu_percent: metric.cpu_percent(),
            disk_used_percent: metric.disk_used_percent(),
            root_total_bytes: metric.root_total_bytes,
            root_used_bytes: metric.root_used_bytes,
            root_free_bytes: metric.root_free_bytes,
            root_used_percent: metric.root_used_percent,
            root_inodes_used_percent: metric.root_inodes_used_percent,
            home_same_fs: metric.home_same_fs,
            home_total_bytes: metric.home_total_bytes,
            home_used_bytes: metric.home_used_bytes,
            home_free_bytes: metric.home_free_bytes,
            home_used_percent: metric.home_used_percent,
            home_inodes_used_percent: metric.home_inodes_used_percent,
            mem_total_bytes: metric.mem_total_bytes,
            mem_used_bytes: metric.mem_used_bytes,
            mem_available_bytes: metric.mem_available_bytes,
            mem_used_percent: metric.mem_used_percent,
            swap_total_bytes: metric.swap_total_bytes,
            swap_used_bytes: metric.swap_used_bytes,
            swap_used_percent: metric.swap_used_percent,
            load_1m: metric.load_1m,
            load_5m: metric.load_5m,
            load_15m: metric.load_15m,
            cpus: metric.cpus,
            reboot_required: metric.reboot_required,
            reboot_required_packages: list(metric.reboot_required_packages, ','),
            kernel_running: metric.kernel_running,
            updates_pending: metric.updates_pending,
            security_updates_pending: metric.security_updates_pending,
            services_need_restart: metric.services_need_restart,
            uptime_seconds: metric.uptime_seconds,
            errors: list(metric.errors, '\n'),
        }
    }
}

#[derive(Serialize)]
pub struct SiteCard {
    pub id: u64,
    pub domain: String,
    pub runtime: Runtime,
    pub status: SiteStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_ms: Option<i32>,
    pub note: String,
}

/// A site as the site, environment and deployment pages show it...
#[derive(Serialize)]
pub struct SiteDetail {
    pub id: u64,
    pub domain: String,
    pub repository: String,
    pub branch: String,
    pub runtime: Runtime,
    pub binary_name: String,
    pub port: i32,
    pub health_path: String,
    pub status: SiteStatus,
    pub server_id: u64,
    pub server_name: String,
    pub server_ip: IpAddr,
    /// `pending`, `running`, `ok` or `failed`: whether the units, Caddy, cron and database are on
    /// the server yet...
    pub setup_status: SetupStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_ms: Option<i32>,
    /// Other domains that serve the app...
    pub aliases: Vec<String>,
    /// Whether the `www` counterpart redirects to `domain`...
    pub www_redirect: bool,
    /// The host that redirects, such as `www.shop.example.com`, when `www_redirect` is on...
    #[serde(skip_serializing_if = "Option::is_none")]
    pub www_redirect_from: Option<String>,
    /// Queue worker processes, 1 to 8...
    pub workers: i16,
    /// Queues in priority order; empty means the default queue...
    pub queues: Vec<String>,
}

impl SiteDetail {
    /// What a site detail reads besides the site's own columns...
    pub fn relations() -> impl IntoEager<Site> {
        (Site::server, Site::current_release, Site::latest_check)
    }
}

impl From<&Site> for SiteDetail {
    fn from(site: &Site) -> Self {
        Self {
            id: site.id,
            domain: site.domain.clone(),
            repository: site.repository.clone(),
            branch: site.branch.clone(),
            runtime: site.runtime,
            binary_name: site.binary_name.clone(),
            port: site.port,
            health_path: site.health_path.clone(),
            status: site.status,
            server_id: site.server.id,
            server_name: site.server.name.clone(),
            server_ip: site.server.ip_address,
            setup_status: site.setup_status,
            setup_error: site.setup_error.clone(),
            release_sha: release_sha(site),
            response_ms: site.latest_check.as_ref().and_then(|check| check.response_ms),
            aliases: site.aliases.0.clone(),
            www_redirect: site.www_redirect,
            www_redirect_from: site.www_redirect.then(|| sokmo_engine::www_counterpart(&site.domain)),
            workers: site.workers,
            queues: site.queues.0.clone(),
        }
    }
}

impl ServerCard {
    /// The team's servers with their sites, as the overview and the servers page show them...
    pub async fn for_team(team_id: u64) -> laravel::Result<Vec<ServerCard>> {
        let servers = Server::query()
            .filter(Server::team_id.eq(team_id))
            .order_by(Server::name)
            .order_by(Server::id)
            .with(
                Server::sites
                    .query(|sites| sites.order_by(Site::domain))
                    .with(SiteCard::relations()),
            )
            .with(Server::latest_metric)
            .get()
            .await?;

        Ok(servers.into_iter().map(ServerCard::from).collect())
    }
}

impl From<Server> for ServerCard {
    fn from(server: Server) -> Self {
        let sites = server.sites.iter().map(SiteCard::from).collect();
        let now = laravel::now().timestamp();
        let fresh = server
            .latest_metric
            .as_ref()
            .filter(|metric| metric.captured_at.diff_in_seconds(&now) <= METRICS_FRESH_SECONDS);

        Self {
            id: server.id,
            name: server.name,
            ip_address: server.ip_address,
            size_label: server.size_label,
            status: server.status,
            provision_step: server.provision_step,
            cpu_percent: fresh.and_then(ServerMetric::cpu_percent),
            disk_used_percent: fresh.and_then(ServerMetric::disk_used_percent),
            mem_used_percent: fresh.and_then(|metric| metric.mem_used_percent),
            reboot_required: fresh.and_then(|metric| metric.reboot_required),
            metrics_at: fresh.map(|metric| metric.captured_at),
            sites,
        }
    }
}

impl SiteCard {
    /// What a site card reads: its current release, last health check and last deployment...
    pub fn relations() -> impl IntoEager<Site> {
        (
            Site::current_release,
            Site::latest_check,
            Site::latest_deployment.with(Deployment::release),
        )
    }
}

impl From<&Site> for SiteCard {
    fn from(site: &Site) -> Self {
        Self {
            id: site.id,
            domain: site.domain.clone(),
            runtime: site.runtime,
            status: site.status,
            release_sha: release_sha(site),
            response_ms: site.latest_check.as_ref().and_then(|check| check.response_ms),
            note: note(site),
        }
    }
}

pub fn release_sha(site: &Site) -> Option<String> {
    site.current_release
        .as_ref()
        .map(|release| release.short_sha().to_owned())
}

/// One line about the site's last deploy, written as Oyen would say it...
fn note(site: &Site) -> String {
    let current = release_sha(site);

    let Some(deployment) = site.latest_deployment.as_ref() else {
        return match current {
            Some(sha) => format!("Serving {sha}"),
            None => "Waiting for its first deploy".to_owned(),
        };
    };

    let sha = deployment.release.short_sha();

    match deployment.status {
        DeploymentStatus::Queued | DeploymentStatus::Running => format!("Deploying {sha}"),
        DeploymentStatus::RolledBack => match current {
            Some(current) => format!("{sha} failed its health check; rolled back to {current}"),
            None => format!("{sha} failed its health check and was rolled back"),
        },
        DeploymentStatus::Failed => format!("Deploy of {sha} failed"),
        DeploymentStatus::Succeeded => format!("Deployed {sha} {}", deployment.created_at.compact_for_humans()),
    }
}

/// A diary line for the overview: the audit entry, told as a sentence...
#[derive(Serialize)]
pub struct DiaryEntry {
    pub id: u64,
    pub actor_type: ActorType,
    pub actor_name: String,
    pub text: String,
    pub time: Timestamp,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

impl From<AuditLog> for DiaryEntry {
    fn from(entry: AuditLog) -> Self {
        Self {
            id: entry.id,
            text: describe(&entry),
            actor_type: entry.actor_type,
            actor_name: entry.actor_name,
            time: entry.created_at,
            meta: entry.meta,
        }
    }
}

/// What the actor did, as the words after their name: "Oyen rolled shop.example.com back..."
fn describe(entry: &AuditLog) -> String {
    let sha = entry
        .meta
        .as_ref()
        .and_then(|meta| meta.get("sha"))
        .and_then(Value::as_str)
        .map(short_sha)
        .unwrap_or("a release");
    let target = &entry.target;
    let over_mcp = if entry.actor_type == ActorType::Agent {
        " over MCP"
    } else {
        ""
    };

    match (entry.action.as_str(), entry.result.as_str()) {
        ("deploy", "queued") => format!("started a deploy of {sha} to {target}{over_mcp}."),
        ("deploy", "succeeded") => format!("deployed {sha} to {target}."),
        ("deploy", "rolled_back") => format!("saw {sha} fail its health check on {target} and rolled it back."),
        ("deploy", _) => format!("couldn't deploy {sha} to {target}."),
        ("rollback", "queued") => format!("asked to roll {target} back to {sha}{over_mcp}."),
        ("rollback", "succeeded") => format!("rolled {target} back to {sha}."),
        ("rollback", _) => format!("couldn't roll {target} back to {sha}."),
        ("server.create", _) => format!("added the server {target}."),
        ("team.create", _) => format!("created the team {target}."),
        ("server.provision", "succeeded") => format!("finished setting up {target}."),
        ("server.provision", "failed") => format!("couldn't finish setting up {target}."),
        ("server.provision", _) => format!("is setting up {target}."),
        ("site.create", _) => format!("created the site {target}."),
        ("environment.update", _) => format!("changed the environment of {target}."),
        ("token.create", _) => format!("created the access token {target}."),
        ("token.revoke", _) => format!("revoked the access token {target}."),
        ("two_factor.enable", _) => "turned on two-factor sign-in.".to_owned(),
        ("two_factor.disable", _) => "turned off two-factor sign-in.".to_owned(),
        ("github.register", "succeeded") => format!("registered the GitHub App {target}."),
        ("github.register", _) => "couldn't register the GitHub App.".to_owned(),
        ("github.install", _) => format!("installed the GitHub App {target}."),
        ("site.setup", "queued") => format!("asked Oyen to set up {target} again."),
        ("site.setup", "succeeded") => format!("set up {target} on its server."),
        ("site.setup", "failed") => format!("couldn't set up {target} on its server."),
        ("site.setup", _) => format!("is setting up {target} on its server."),
        ("environment.push", "succeeded") => format!("wrote the new .env of {target} to its server."),
        ("environment.push", _) => format!("couldn't write the .env of {target} to its server."),
        ("daemon.restart", "succeeded") => format!("restarted a process of {target}{over_mcp}."),
        ("daemon.restart", _) => format!("couldn't restart a process of {target}{over_mcp}."),
        // MCP tool calls are logged by tool name.
        ("list_servers", _) => format!("listed the servers{over_mcp}."),
        ("list_sites", _) => format!("listed the sites{over_mcp}."),
        ("site_status", "succeeded") => format!("checked {target}{over_mcp}."),
        ("deploy_log", "succeeded") => format!("read the deploy log of {target}{over_mcp}."),
        ("app_log", "succeeded") => format!("read the app log of {target}{over_mcp}."),
        ("deploy_site", "succeeded") => format!("asked Oyen to deploy {target}{over_mcp}."),
        ("rollback_site", "succeeded") => format!("asked Oyen to roll {target} back{over_mcp}."),
        ("restart_daemon", "succeeded") => format!("restarted a process of {target}{over_mcp}."),
        ("deploy_site" | "rollback_site" | "restart_daemon", "denied") => {
            format!("tried to change {target}{over_mcp}, but its token may only read.")
        }
        (action, result) => format!("{action} {target} ({result})."),
    }
}
