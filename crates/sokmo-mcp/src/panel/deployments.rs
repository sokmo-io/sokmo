//! What happened during a deploy.

use schemars::JsonSchema;
use serde::Serialize;

use super::{DeploymentStatus, Trigger};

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
    /// The same findings with the action for each, in order.
    pub finding_details: Vec<Finding>,
    /// Whether a restored release passed its health check.
    pub restored_healthy: Option<bool>,
    /// When it started, RFC 3339.
    pub started_at: Option<String>,
    /// When it finished, RFC 3339.
    pub finished_at: Option<String>,
}

/// Advice from the deploy page.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Finding {
    /// What happened.
    pub message: String,
    /// What the person can do.
    pub action: String,
}
