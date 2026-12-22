//! The audit trail: one entry for every tool call.

use std::error::Error as StdError;
use std::future::Future;

use serde::Serialize;

use crate::panel::FailureKind;

/// One tool call, as written to `audit_logs`.
///
/// It holds ids, names and the outcome only: no argument values, tokens or log output, so it
/// is safe to show in the panel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AuditEntry {
    /// The caller's team.
    pub team_id: i64,
    /// The token's name (`audit_logs.actor_name`; `actor_type` is `agent`).
    pub actor_name: String,
    /// The tool that was called, such as `deploy_site` (`audit_logs.action`). For an unknown
    /// tool, the name as called, cut to 64 characters, with anything but ASCII letters, digits
    /// and `_-./:` replaced by `?`.
    pub tool: String,
    /// What the call was about, such as `site:12` or `server:3`, when the arguments name it.
    pub target: Option<String>,
    /// Verified key name for a successful environment read or write.
    pub environment_key: Option<String>,
    /// Only the fixed command name, never its output or any rejected input.
    pub command: Option<crate::AppCommand>,
    /// How the call ended.
    pub outcome: AuditOutcome,
}

/// How a tool call ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "result", content = "reason", rename_all = "snake_case")]
pub enum AuditOutcome {
    /// The tool ran and returned its result.
    Succeeded,
    /// The token scope or the owner's current role denied the call.
    Denied,
    /// The tool ran, or tried to, and failed.
    Failed(FailureKind),
}

impl AuditOutcome {
    /// The value for `audit_logs.result`: `succeeded`, `denied` or `failed`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Denied => "denied",
            Self::Failed(_) => "failed",
        }
    }
}

/// Writing an audit entry failed.
#[derive(Debug, thiserror::Error)]
#[error("could not write the audit entry: {0}")]
pub struct AuditError(#[source] pub Box<dyn StdError + Send + Sync>);

/// Where audit entries go. The backend writes them to `audit_logs`.
///
/// It is called after every tool call, including denied ones and calls to unknown tools. A
/// failure is logged with `tracing` and does not change the tool's result, because the action
/// has already happened by then.
pub trait AuditSink: Send + Sync + 'static {
    /// Record one entry.
    fn record(&self, entry: AuditEntry) -> impl Future<Output = Result<(), AuditError>> + Send;
}
