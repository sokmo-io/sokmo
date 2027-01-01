//! Servers in a list.

use std::collections::HashMap;

use laravel::db::Builder;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;

use super::metrics::METRICS_FRESH_SECONDS;
use crate::actions::updates::{self, UpdatesNote};
use crate::http::server_marks::ServerMarks;
use crate::models::{
    ConnectToken, Droplet, DropletState, Provider, Server, ServerMetric, ServerRole, ServerStatus, Site,
};

#[derive(Serialize)]
pub struct ServerCard {
    pub project_id: Uuid,
    pub id: Uuid,
    pub name: String,
    pub ip_address: String,
    pub size_label: String,
    pub provider: Provider,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    pub role: ServerRole,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database_count: Option<usize>,
    /// On a database server, the sites that keep their database there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hosted: Option<Vec<HostedSite>>,
    pub status: ServerStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unreachable_since: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metrics_error: Option<String>,
    pub open_alerts: Vec<&'static str>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub runs_panel: bool,
    pub provision_step: i16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command_expires_at: Option<Timestamp>,
    /// On the servers page, whose rows say the same as the server's own page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marks: Option<ServerMarks>,
    /// How far creating its droplet is, while the server has not connected.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub droplet_state: Option<DropletState>,
    /// The latest snapshot's 1-minute load per CPU, 0 to 100. The four metrics are left out when
    /// there is no snapshot from the last [`METRICS_FRESH_SECONDS`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_percent: Option<f32>,
    /// The fuller of `/` and `/home`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_used_percent: Option<i16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem_used_percent: Option<i16>,
    /// Used and total bytes of that disk and of the memory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_bytes: Option<(i64, i64)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem_bytes: Option<(i64, i64)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpus: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reboot_required: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metrics_at: Option<Timestamp>,
    /// The sokmo-agent version on a server run through the agent; missing on root servers and
    /// before the first check.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_version: Option<String>,
    #[serde(skip_serializing_if = "crate::models::AgentPhase::known")]
    pub agent_phase: Option<crate::models::AgentPhase>,
    /// The agent is out of date or its settings are not applied (the server page says why).
    pub agent_needs_attention: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updates: Option<UpdatesNote>,
}

/// A site whose database lives on another server.
#[derive(Serialize)]
pub struct HostedSite {
    pub site_id: Uuid,
    /// `private` or `public`.
    pub network: Option<String>,
}

impl ServerCard {
    /// These servers of the team, as the overview and the servers page show them. Their sites are
    /// [`SiteCard`](super::SiteCard)s of their own, so that a page can ask for the sites that changed.
    pub async fn load(team_id: u64, servers: Builder<Server>) -> laravel::Result<Vec<ServerCard>> {
        Self::list(team_id, servers, false).await
    }

    /// The same, each with the marks that decide its state.
    pub async fn with_marks(team_id: u64, servers: Builder<Server>) -> laravel::Result<Vec<ServerCard>> {
        Self::list(team_id, servers, true).await
    }

    async fn list(team_id: u64, servers: Builder<Server>, marked: bool) -> laravel::Result<Vec<ServerCard>> {
        let mut servers = servers
            .with(Server::project)
            .order_by(Server::name)
            .order_by(Server::id)
            .with(Server::hosted_databases.query(|sites| sites.filter(Site::team_id.eq(team_id)).order_by(Site::name)))
            .get()
            .await?;
        Server::load_latest_metric(&mut servers).await?;

        let mut notes = Box::pin(updates::notes(&servers)).await?;
        let mut marks = if marked {
            Box::pin(ServerMarks::load(team_id, &servers)).await?
        } else {
            HashMap::new()
        };
        let mut expiries = HashMap::new();
        let mut droplets = HashMap::new();
        if servers
            .iter()
            .any(|server| server.known_status() == ServerStatus::Waiting)
        {
            for token in ConnectToken::unused_drafts()
                .filter(ConnectToken::team_id.eq(team_id))
                .get()
                .await?
            {
                expiries.insert(token.server_id, token.expires_at);
            }
            let waiting: Vec<_> = servers
                .iter()
                .filter(|server| server.known_status() == ServerStatus::Waiting && server.host_key.is_none())
                .map(|server| server.id)
                .collect();
            for droplet in Droplet::query().filter(Droplet::server_id.is_in(waiting)).get().await? {
                droplets.insert(droplet.server_id, droplet.state);
            }
        }

        Ok(servers
            .into_iter()
            .map(|server| {
                let expires_at = expiries.remove(&server.id);
                let droplet_state = droplets.remove(&server.id);
                let updates = notes.remove(&server.id);
                let marks = marks.remove(&server.public_id);
                Self {
                    marks,
                    ..Self::new(server, expires_at, droplet_state, updates)
                }
            })
            .collect())
    }

    fn new(
        server: Server,
        command_expires_at: Option<Timestamp>,
        droplet_state: Option<DropletState>,
        updates: Option<UpdatesNote>,
    ) -> Self {
        let hosted: Option<Vec<_>> = (server.role == ServerRole::Database).then(|| {
            server
                .hosted_databases
                .iter()
                .map(|site| HostedSite {
                    site_id: site.public_id,
                    network: site.database_network.clone(),
                })
                .collect()
        });
        let now = laravel::now().timestamp();
        let fresh = server.latest_metric.as_ref().filter(|metric| {
            server.unreachable_since().is_none() && metric.captured_at.diff_in_seconds(&now) <= METRICS_FRESH_SECONDS
        });

        Self {
            project_id: server.project.public_id,
            open_alerts: server.metric_alerts.open(),
            unreachable_since: server.unreachable_since(),
            status: server.known_status(),
            metrics_error: server.unreachable_since().and(server.metrics_error),
            id: server.public_id,
            name: server.name,
            ip_address: if server.ip_address.is_unspecified() {
                String::new()
            } else {
                server.ip_address.to_string()
            },
            size_label: server.size_label,
            provider: server.provider,
            region: server.region,
            role: server.role,
            database_count: hosted.as_ref().map(Vec::len),
            hosted,
            runs_panel: server.runs_panel,
            provision_step: server.provision_step,
            command_expires_at,
            marks: None,
            droplet_state,
            cpu_percent: fresh.and_then(ServerMetric::cpu_percent),
            disk_used_percent: fresh.and_then(ServerMetric::disk_used_percent),
            mem_used_percent: fresh.and_then(|metric| metric.mem_used_percent),
            disk_bytes: fresh.and_then(ServerMetric::disk_bytes),
            mem_bytes: fresh.and_then(|metric| metric.mem_used_bytes.zip(metric.mem_total_bytes)),
            cpus: fresh.and_then(|metric| metric.cpus),
            reboot_required: fresh.and_then(|metric| metric.reboot_required),
            metrics_at: fresh.map(|metric| metric.captured_at),
            agent_phase: server.agent_phase,
            agent_version: (server.ssh_user == sokmo_engine::agent::USER)
                .then(|| server.agent_version.clone())
                .flatten(),
            agent_needs_attention: server.ssh_user == sokmo_engine::agent::USER && server.agent_update_error.is_some(),
            updates,
        }
    }
}
