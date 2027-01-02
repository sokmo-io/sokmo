//! The server itself, as every tab of its page gets it.

use std::net::IpAddr;

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;

use super::setup::{Connecting, ConnectionState, RootKeyRow};
use super::tabs::{Open, ServerTab};
use crate::actions::droplets::STALLED_MINUTES;
use crate::actions::found_programs::FoundRow;
use crate::actions::sokmo_before::BeforeDetail;
use crate::models::{
    CheckState, Droplet, DropletProblem, DropletState, Provider, Server, ServerProgram, ServerRole, ServerStatus, User,
    WebServer,
};
use crate::notifications::AgentRepair;
use crate::services::digitalocean::SCOPES;
use crate::services::{remote::private_key, ssh_keys};
use crate::support::connection_problem::ConnectionProblem;

/// The droplet Sokmo creates or created for this server.
#[derive(Serialize)]
struct DropletDetail {
    state: DropletState,
    problem: Option<DropletProblem>,
    message: Option<&'static str>,
    detail: Option<String>,
    region: String,
    size: String,
    price_monthly: String,
    ip_address: Option<IpAddr>,
    tag: String,
    /// Its page at DigitalOcean, or the list of droplets.
    url: String,
    /// DigitalOcean named it, so there is one.
    created: bool,
    /// The number of the droplet at `url` that only looks like this server, so a person says what it is.
    similar: Option<i64>,
    /// It exists at DigitalOcean, or might.
    may_still_run: bool,
    /// The droplet should have reported by now.
    stalled: bool,
    /// What a new token needs, when only a new token helps.
    #[serde(skip_serializing_if = "Option::is_none")]
    scopes: Option<[&'static str; SCOPES.len()]>,
}

impl From<Droplet> for DropletDetail {
    fn from(droplet: Droplet) -> Self {
        let since = laravel::now().minus(STALLED_MINUTES.minutes()).timestamp();
        Self {
            message: droplet.problem.map(DropletProblem::message),
            tag: droplet.tag(),
            url: droplet.url(),
            created: droplet.is_named(),
            similar: droplet.similar(),
            may_still_run: droplet.may_still_run(),
            scopes: droplet.problem.filter(|problem| problem.needs_token()).map(|_| SCOPES),
            stalled: matches!(droplet.state, DropletState::Created | DropletState::Active)
                && droplet.sent_at.is_some_and(|sent| sent < since),
            state: droplet.state,
            problem: droplet.problem,
            detail: droplet.detail,
            region: droplet.region_name,
            size: droplet.size,
            price_monthly: droplet.price_monthly,
            ip_address: droplet.ip_address,
        }
    }
}

/// What ran on the server before Sokmo.
#[derive(Serialize)]
struct FoundDetail {
    programs: Vec<FoundRow>,
    /// Setup waits until somebody says what happens to them.
    asks: bool,
    /// It was in Sokmo before, and nobody agreed yet to connect it again.
    #[serde(skip_serializing_if = "Option::is_none")]
    before: Option<BeforeDetail>,
}

#[derive(Serialize)]
pub(super) struct ServerDetail {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    installations: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    found: Option<FoundDetail>,
    #[serde(skip_serializing_if = "Option::is_none")]
    droplet: Option<DropletDetail>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    runs_panel: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    new_sites: Option<bool>,
    project_id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    root_key_choices: Option<Vec<RootKeyRow>>,
    connection: Option<ConnectionState>,
    id: Uuid,
    name: String,
    ip_address: IpAddr,
    second_ip_address: Option<IpAddr>,
    /// `null` when the panel cannot tell.
    second_ip_answers: Option<bool>,
    ssh_port: i32,
    provider: Provider,
    role: ServerRole,
    /// `null` on a server without sites.
    web_server: Option<WebServer>,
    size_label: String,
    status: ServerStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    os_version: Option<String>,
    region: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unreachable_since: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    metrics_error: Option<String>,
    /// Only while it does not answer. `null` when its host key was verified and nobody tried since.
    #[serde(skip_serializing_if = "Option::is_none")]
    connection_problem: Option<Option<ConnectionProblem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    check: Option<CheckState>,
    open_alerts: Vec<&'static str>,
    provision_step: i16,
    /// The database programs it has or is getting, PostgreSQL first.
    programs: Vec<ServerProgram>,
    /// The line to add to `root`'s `authorized_keys` before provisioning starts...
    #[serde(skip_serializing_if = "Option::is_none")]
    public_key: Option<String>,
    /// Whether provisioning has run at least once...
    provision_started: bool,
    /// Its setup has a place in the queue and no worker has taken it yet.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    setup_waits: bool,
    console_access: bool,
    /// Setup starts by itself once an owner signed in with a key.
    waits_for_sign_in: bool,
    /// An owner's key is on root and somebody signed in with it, perhaps the key of another owner.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    access_proven: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    provision_error: Option<String>,
    ssh_user: String,
    #[serde(skip_serializing_if = "crate::models::AgentPhase::known")]
    agent_phase: Option<crate::models::AgentPhase>,
    switching_agent: bool,
    agent_error: Option<String>,
    /// The sokmo-agent version the server last reported.
    agent_version: Option<String>,
    /// Why the last agent update failed.
    agent_update_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_repair: Option<AgentRepair>,
    /// It answers, and it does not let Sokmo in.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    key_refused: bool,
    /// The command that puts Sokmo's key back, for who may manage the server.
    #[serde(skip_serializing_if = "Option::is_none")]
    key_repair: Option<String>,
    /// Its agent speaks a newer protocol than this panel.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    agent_too_new: bool,
    tuning_error: Option<String>,
    /// The oldest agent this panel works with, such as 0.3.0.
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_required: Option<String>,
    reboot_window: bool,
    postgres_restart_pending: bool,
    /// The pinned SSH host key's `SHA256:...` fingerprint, once Sokmo has connected...
    #[serde(skip_serializing_if = "Option::is_none")]
    host_key_fingerprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    host_key_trusted_at: Option<Timestamp>,
    created_at: Timestamp,
}

/// With the public key only.
fn key_repair(server: &Server) -> Option<String> {
    match private_key(server).and_then(ssh_keys::public_key) {
        Ok(key) => Some(ssh_keys::repair_command(&key)),
        Err(error) => {
            tracing::error!(server_id = server.id, %error, "could not make the command that puts the SSH key back");
            None
        }
    }
}

impl ServerDetail {
    /// `server` has its project loaded.
    pub(super) async fn of(
        user: &User,
        server: Server,
        open: Open,
        programs: Vec<ServerProgram>,
        can_manage: bool,
    ) -> laravel::Result<Self> {
        let connecting = Connecting::of(user, &server).await?;
        let status = server.known_status();
        let required = if server.known() && open.shows(ServerTab::Access) {
            Some(server.required_agent().await?)
        } else {
            None
        };
        // The dialog that removes the server says what stays at the provider.
        let droplet = if open.shows(ServerTab::Settings) {
            Droplet::for_server(server.id).await?.map(DropletDetail::from)
        } else {
            None
        };
        let away = server.unreachable_since();
        let setup_waits = server.setup_waits();
        let agent_too_new = server.newer_agent().is_some();
        let (programs_there, before) = if matches!(status, ServerStatus::Ready | ServerStatus::Unknown) {
            (Vec::new(), None)
        } else {
            (server.found_rows(), server.before().await?)
        };
        let key_refused = server.refuses_key();
        let on_access = open.shows(ServerTab::Access);
        Ok(Self {
            // A new agent does not help while the key is refused.
            agent_repair: (server.known() && on_access && !key_refused && server.agent_silent())
                .then(|| AgentRepair::on(&server)),
            key_repair: (server.known() && on_access && key_refused && can_manage)
                .then(|| key_repair(&server))
                .flatten(),
            key_refused,
            found: (!programs_there.is_empty() || before.is_some()).then(|| FoundDetail {
                before,
                asks: server.needs_an_answer(),
                programs: programs_there,
            }),
            installations: if can_manage && open.shows(ServerTab::Settings) {
                crate::actions::server_removal::installations(server.id).await?
            } else {
                Vec::new()
            },
            droplet,
            runs_panel: server.runs_panel,
            new_sites: server.runs_panel.then_some(server.new_site_refusal().is_none()),
            project_id: server.project.public_id,
            open_alerts: server.metric_alerts.open(),
            unreachable_since: away,
            connection_problem: away.map(|_| server.metrics_error.as_deref().map(ConnectionProblem::of)),
            check: away.map(|_| server.check_state()),
            metrics_error: away.and(server.metrics_error),
            root_key_choices: connecting.root_key_choices,
            connection: connecting.connection,
            public_key: server.ssh_public_key,
            provision_started: status != ServerStatus::Waiting,
            setup_waits,
            console_access: server.console_access,
            waits_for_sign_in: connecting.waits_for_sign_in,
            access_proven: connecting.access_proven,
            provision_error: server.provision_error,
            ssh_user: server.ssh_user,
            agent_phase: server.agent_phase,
            switching_agent: server.switching_agent,
            agent_too_new,
            agent_error: server.agent_error,
            agent_version: server.agent_version,
            os_version: server.os_version,
            region: server.region,
            agent_update_error: server.agent_update_error,
            tuning_error: server.tuning_error,
            reboot_window: server.reboot_window,
            postgres_restart_pending: server.postgres_restart_pending,
            agent_required: required.map(|(major, minor, patch)| format!("{major}.{minor}.{patch}")),
            host_key_fingerprint: server.host_key_fingerprint,
            host_key_trusted_at: server.host_key_trusted_at,
            id: server.public_id,
            name: server.name,
            ip_address: server.ip_address,
            second_ip_address: server.second_ip_address,
            second_ip_answers: server.second_ip_answers,
            ssh_port: server.ssh_port,
            provider: server.provider,
            role: server.role,
            web_server: server.role.can_create_site().then_some(server.web_server),
            size_label: server.size_label,
            status,
            provision_step: server.provision_step,
            programs,
            created_at: server.created_at,
        })
    }
}
