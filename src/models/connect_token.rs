use crate::actions::connect::Report;
use crate::models::{Server, ServerStatus, StepStatus};
use laravel::db::{Builder, exists};
use laravel::model::{model, update};
use laravel::time::Timestamp;
use serde_json::Value;
use std::net::{IpAddr, Ipv4Addr};

#[model]
pub struct ConnectToken {
    pub id: u64,
    pub team_id: u64,
    pub user_id: u64,
    pub server_id: u64,
    #[serde(skip)]
    pub token_hash: String,
    pub use_hostname: bool,
    #[default]
    pub detect_provider: bool,
    pub expires_at: Timestamp,
    pub used_at: Option<Timestamp>,
    #[serde(skip)]
    pub report: Option<Value>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl ConnectToken {
    pub fn confirmation(&self) -> Option<&Value> {
        self.report.as_ref()?.get("confirmation")
    }

    /// The confirmation for the page, with the SSH port that Sokmo will use. The server gets both only after the answer.
    pub fn question(&self) -> Option<Value> {
        let mut question = self.confirmation()?.clone();
        let facts = self.report.as_ref()?["facts"].clone();
        if let Ok(facts) = serde_json::from_value::<Report>(facts) {
            question["port"] = facts.port().into();
        }
        Some(question)
    }

    /// The server answered, and nothing it said stands in the way.
    pub fn passed(&self) -> bool {
        let failures = self.report.as_ref().and_then(|report| report["failures"].as_array());
        self.confirmation().is_none() && failures.is_some_and(Vec::is_empty)
    }

    /// Whether somebody signed in with this key lately, by the log of the server.
    pub fn signed_in(&self, fingerprint: &str) -> bool {
        let report = self.report.as_ref();
        let keys = report.and_then(|report| report["facts"]["signed_in_keys"].as_array());
        keys.is_some_and(|keys| keys.iter().any(|key| key == fingerprint))
    }

    /// Keeps a sign-in that the server told of after its report.
    pub async fn note_sign_in(&mut self, fingerprint: &str) -> laravel::Result<()> {
        let Some(mut report) = self.report.clone() else {
            return Ok(());
        };
        let known = report["facts"]["signed_in_keys"].as_array();
        let mut keys = known.cloned().unwrap_or_default();
        keys.push(fingerprint.into());
        report["facts"]["signed_in_keys"] = keys.into();
        update!(self { report: Some(report) }).await
    }

    /// What the server was asked, and whether it passed.
    pub fn checks(&self) -> Vec<(&'static str, StepStatus)> {
        self.report
            .as_ref()
            .and_then(|report| {
                let facts: Report = serde_json::from_value(report["facts"].clone()).ok()?;
                Some(facts.checks(report))
            })
            .unwrap_or_default()
    }

    /// Why Sokmo did not take it, in sentences.
    pub fn failures(&self) -> Vec<String> {
        let failures = self.report.as_ref().and_then(|report| report["failures"].as_array());
        let failures = failures.into_iter().flatten();
        failures
            .filter_map(|reason| reason.as_str().map(str::to_owned))
            .collect()
    }

    /// Renewal replaces the unique token. Even after a failed report and renewal,
    /// the size and address recorded on the server must keep it out of this set.
    pub fn unused_drafts() -> Builder<Self> {
        let draft = Server::query()
            .filter(Server::id.eq(Self::server_id) & Server::team_id.eq(Self::team_id))
            .filter(Server::with_status(ServerStatus::Waiting) & Server::runs_panel.eq(false))
            .filter(Server::ip_address.eq(IpAddr::V4(Ipv4Addr::UNSPECIFIED)) & Server::size_label.eq(""))
            .filter(
                Server::host_key.is_null()
                    & Server::host_key_fingerprint.is_null()
                    & Server::host_key_trusted_at.is_null(),
            )
            .filter(Server::ssh_user.eq("root") & Server::console_access.eq(false))
            .filter(Server::provision_step.eq(0) & Server::provision_error.is_null())
            .filter(
                Server::agent_phase.is_null() & Server::agent_version.is_null() & Server::agent_private_key.is_null(),
            )
            .doesnt_have(Server::sites)
            .doesnt_have(Server::provision_steps)
            .doesnt_have(Server::metrics)
            .select_column(Server::id);
        Self::query()
            .filter(Self::used_at.is_null() & Self::report.is_null())
            .filter(exists(draft))
    }

    pub async fn for_server(id: u64) -> laravel::Result<Option<Self>> {
        Self::first_where(Self::server_id.eq(id)).await
    }
}
