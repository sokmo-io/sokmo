//! The setup of a server: the report it sent, how a person gets in later, and the steps.

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::actions::connect;
use crate::models::{
    ConnectToken, PROVISION_STEPS, ProvisionStep, Server, ServerPolicy, ServerStatus, SshKey, StepStatus, User,
};

#[derive(Serialize)]
pub(super) struct ConnectionState {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    found_keys: Vec<connect::ReportedRootKey>,
    expires_at: Timestamp,
    reported: bool,
    active: bool,
    host_changed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    confirmation: Option<serde_json::Value>,
    failures: Vec<String>,
    checks: Vec<(&'static str, StepStatus)>,
}

#[derive(Serialize)]
pub(super) struct RootKeyRow {
    /// Only for a key that the person saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<Uuid>,
    name: String,
    fingerprint: String,
    on_root: bool,
    signed_in: bool,
}

#[derive(Serialize)]
pub(in crate::http::handlers) struct ProvisionStepRow {
    position: i16,
    label: String,
    status: StepStatus,
    /// Only while it runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    started_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i32>,
    /// What the step printed. It can name programs, addresses and settings of the server, so only people
    /// who manage servers get it.
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<String>,
    /// The server restarts in this step, or did.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    restarts: bool,
}

/// What the page asks before the setup starts.
pub(super) struct Connecting {
    pub(super) connection: Option<ConnectionState>,
    pub(super) root_key_choices: Option<Vec<RootKeyRow>>,
    pub(super) waits_for_sign_in: bool,
    pub(super) access_proven: bool,
}

impl Connecting {
    pub(super) async fn of(user: &User, server: &Server) -> laravel::Result<Self> {
        let token = if matches!(server.known_status(), ServerStatus::Ready | ServerStatus::Unknown) {
            None
        } else {
            ConnectToken::for_server(server.id).await?
        };
        let root_key_choices = root_key_choices(user, server, token.as_ref()).await?;
        let confirmation = match token.as_ref().and_then(ConnectToken::question) {
            Some(question) if user.can(ServerPolicy::confirm_report, server).await? => Some(question),
            Some(_) => Some(serde_json::json!({})),
            None => None,
        };
        let no_key_on_root = root_key_choices
            .as_ref()
            .is_some_and(|keys| !keys.iter().any(|key| key.on_root));
        Ok(Self {
            waits_for_sign_in: connect::waits_for_sign_in(server, token.as_ref()).await?,
            access_proven: connect::access_proven(server, token.as_ref()).await?,
            connection: token.map(|token| ConnectionState {
                found_keys: if no_key_on_root {
                    connect::claimable_keys(server, &token)
                } else {
                    Vec::new()
                },
                expires_at: token.expires_at,
                reported: token.report.is_some(),
                confirmation,
                active: token.used_at.is_none() && token.expires_at > laravel::now().timestamp(),
                host_changed: token.report.as_ref().is_some_and(|r| r["host_changed"] == true),
                checks: token.checks(),
                failures: token.failures(),
            }),
            root_key_choices,
        })
    }
}

/// The keys that can be put on root, while that is the question and this person may answer it.
async fn root_key_choices(
    user: &User,
    server: &Server,
    token: Option<&ConnectToken>,
) -> laravel::Result<Option<Vec<RootKeyRow>>> {
    let asked = server.known_status() == ServerStatus::Waiting
        && server.provision_step < 4
        && !server.console_access
        && server.ssh_user == "root"
        && !server.ip_address.is_unspecified();
    if !asked || !user.can(ServerPolicy::add_root_key, server).await? {
        return Ok(None);
    }
    let keys = SshKey::query()
        .filter(SshKey::user_id.eq(user.id))
        .order_by(SshKey::id)
        .get()
        .await?;
    let reported = token
        .map(|token| connect::claimable_keys(server, token))
        .unwrap_or_default();
    // Picked on this page by this person. The other ones are among the saved keys.
    let claimed: Vec<_> = reported
        .into_iter()
        .filter(|found| server.claimed_by(user.id, &found.fingerprint))
        .filter(|found| !keys.iter().any(|key| key.fingerprint == found.fingerprint))
        .map(|found| RootKeyRow {
            id: None,
            name: found.name(server),
            on_root: true,
            signed_in: token.is_some_and(|token| token.signed_in(&found.fingerprint)),
            fingerprint: found.fingerprint,
        })
        .collect();
    Ok(Some(
        keys.into_iter()
            .map(|key| RootKeyRow {
                on_root: server.has_root_key(token, &key.fingerprint),
                signed_in: token.is_some_and(|token| token.signed_in(&key.fingerprint)),
                id: Some(key.public_id),
                name: key.name,
                fingerprint: key.fingerprint,
            })
            .chain(claimed)
            .collect(),
    ))
}

/// The steps as they went, or those that come. Only people who manage servers see what a step printed.
pub(in crate::http::handlers) async fn steps(
    server: &Server,
    can_manage: bool,
) -> laravel::Result<Vec<ProvisionStepRow>> {
    let rows = server.provision_steps().order_by(ProvisionStep::position).get().await?;
    if rows.is_empty() {
        return Ok(steps_to_come(server));
    }
    let setup_waits = server.setup_waits();
    Ok(rows
        .into_iter()
        .map(|step| ProvisionStepRow {
            position: step.position,
            label: step.label,
            // The step that failed is the first one of the retry.
            status: match step.status {
                StepStatus::Failed if setup_waits => StepStatus::Pending,
                status => status,
            },
            started_at: step.started_at.filter(|_| step.status == StepStatus::Running),
            duration_ms: step.duration_ms,
            output: can_manage.then_some(step.output),
            restarts: step.restarts,
        })
        .collect())
}

/// The steps before provisioning first runs: the first `provision_step` are done, the rest wait...
fn steps_to_come(server: &Server) -> Vec<ProvisionStepRow> {
    let count = if server.known_status() == ServerStatus::Ready && server.ssh_user == "root" {
        7
    } else {
        PROVISION_STEPS.len()
    };
    let (Ok(role), Ok(web)) = (server.role.provisioning(), server.web_server.engine()) else {
        return Vec::new();
    };
    let steps = role.steps(web);
    let next = i16::from(role.progress(server.provision_step.clamp(0, 8) as u8)) + 1;
    let steps = if server.runs_panel {
        &crate::actions::local_server::STEPS[..]
    } else {
        &steps[..count]
    };
    steps
        .iter()
        .zip(1..)
        .map(|((key, label), position)| {
            let status = match server.known_status() {
                _ if !role.needs(key) => StepStatus::Skipped,
                ServerStatus::Ready => StepStatus::Ok,
                _ if position <= server.provision_step => StepStatus::Ok,
                ServerStatus::Failed if position == next => StepStatus::Failed,
                ServerStatus::Provisioning if position == next && !server.setup_waits() => StepStatus::Running,
                _ => StepStatus::Pending,
            };

            ProvisionStepRow {
                position,
                label: (*label).to_owned(),
                status,
                started_at: None,
                duration_ms: None,
                output: None,
                restarts: false,
            }
        })
        .collect()
}
