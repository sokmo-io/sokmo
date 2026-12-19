//! Token scopes and the scope check for each tool.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::tools::ToolName;

/// The scope of a personal access token.
///
/// Each level includes the ones before it: `read` < `deploy` < `admin`. The derived ordering
/// follows the declaration order, so a larger scope compares greater.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// Read servers, sites, deploy logs and app logs.
    Read,
    /// Everything in `read`, plus deploy, roll back and restart.
    Deploy,
    /// Everything in `deploy`, plus the admin tools planned for v0.2.
    Admin,
}

impl Scope {
    /// The name stored in `access_tokens.scope`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Deploy => "deploy",
            Self::Admin => "admin",
        }
    }
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The text was not `read`, `deploy` or `admin`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown token scope `{0}`; expected read, deploy or admin")]
pub struct ParseScopeError(String);

impl FromStr for Scope {
    type Err = ParseScopeError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "read" => Ok(Self::Read),
            "deploy" => Ok(Self::Deploy),
            "admin" => Ok(Self::Admin),
            other => Err(ParseScopeError(other.to_owned())),
        }
    }
}

/// Whether a token with `scope` may call `tool`.
#[must_use]
pub fn authorize(scope: Scope, tool: ToolName) -> bool {
    scope >= tool.required_scope()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_scope_includes_the_ones_before_it() {
        assert!(Scope::Read < Scope::Deploy);
        assert!(Scope::Deploy < Scope::Admin);
    }

    #[test]
    fn read_tokens_call_only_read_tools() {
        for tool in ToolName::ALL {
            let allowed = authorize(Scope::Read, tool);
            assert_eq!(allowed, tool.required_scope() == Scope::Read, "{tool}");
        }
    }

    #[test]
    fn deploy_and_admin_tokens_call_every_v0_1_tool() {
        for tool in ToolName::ALL {
            assert!(authorize(Scope::Deploy, tool), "{tool}");
            assert!(authorize(Scope::Admin, tool), "{tool}");
        }
    }

    #[test]
    fn scopes_round_trip_through_text() {
        for scope in [Scope::Read, Scope::Deploy, Scope::Admin] {
            assert_eq!(scope.as_str().parse::<Scope>(), Ok(scope));
        }
        assert!("owner".parse::<Scope>().is_err());
    }
}
