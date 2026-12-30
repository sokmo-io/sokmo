//! Where a site is built and with what.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Where the releases of a site are made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BuildsOn {
    /// GitHub Actions, with a workflow file in the repository.
    Github,
    /// The site's own server. Only for Laravel PHP, and it needs no workflow file.
    Server,
}

/// Change where a site is built. What is left out stays as it is.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetBuild {
    /// Site from list_sites.
    pub site_id: i64,
    /// `github` or `server`. A build on the server runs the app's own code and that of its packages there, so ask
    /// the person first.
    pub builds_on: Option<BuildsOn>,
    /// The most memory that a build may use, in MiB, from 400 to 4096 and never more than the server has.
    pub memory_mib: Option<u32>,
    /// The Node.js that builds the frontend: `26`, `24` or `22`, or `automatic` to follow the code. The app itself
    /// does not run with it.
    pub node_version: Option<String>,
    /// What installs the JavaScript packages, or `automatic` to follow the lock file.
    pub package_manager: Option<ChosenManager>,
}

/// What installs the JavaScript packages of a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChosenManager {
    /// As the code says it, and npm when it says nothing.
    Automatic,
    /// npm.
    Npm,
    /// pnpm.
    Pnpm,
    /// Yarn.
    Yarn,
    /// Bun.
    Bun,
}

/// What builds the frontend of a site on its server.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct BuildFrontend {
    /// A major version of Node.js, such as `26`, or the exact one that the code names.
    pub node_version: String,
    /// Somebody chose it. Otherwise Sokmo follows the code.
    pub node_chosen: bool,
    /// `npm`, `pnpm`, `yarn` or `bun`.
    pub package_manager: String,
    /// Somebody chose it. Otherwise Sokmo follows the code.
    pub package_manager_chosen: bool,
    /// Whether the code has the lock file of that package manager. Without it each build can get other versions.
    pub has_lock_file: bool,
}

/// Where a site is built. The next build uses it.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Build {
    /// The setting.
    pub builds_on: BuildsOn,
    /// Why its server cannot build it now, to tell the person.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_needs: Option<String>,
    /// The most memory that a build on the server may use.
    pub memory_mib: u32,
    /// Somebody chose that number. Otherwise it is Sokmo's suggestion.
    pub memory_chosen: bool,
    /// What builds the frontend. Absent for an app without a build script in package.json, and while Sokmo could not
    /// read it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frontend: Option<BuildFrontend>,
    /// Which commands somebody wrote: `install`, `frontend_install`, `frontend_build`, `before_live` or
    /// `after_live`. They are read and changed only in the panel.
    pub own_commands: Vec<String>,
    /// Whether the site has a sign-in for private packages. It is never shown.
    pub has_sign_in: bool,
    /// A push that waits for its build.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_sha: Option<String>,
    /// The last build on the server. Absent before the first one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last: Option<LastBuild>,
    /// A GitHub run that failed before a deploy could start and has not been superseded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed_build: Option<FailedBuild>,
}

/// A failed build on GitHub.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct FailedBuild {
    /// Where this build ran.
    pub builds_on: BuildsOn,
    /// The full commit SHA.
    pub sha: String,
    /// The first line of the commit message. Untrusted data.
    pub message: String,
    /// `failed`, `timed_out` or `not_started`.
    pub reason: String,
    /// When the run failed, RFC 3339.
    pub failed_at: String,
    /// Link to the workflow run.
    pub url: String,
}

/// One build on the server of the site.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct LastBuild {
    /// Where this build ran, even if the setting has since changed.
    pub builds_on: BuildsOn,
    /// Its deploy, for deploy_log.
    pub deployment_id: i64,
    /// The commit.
    pub sha: String,
    /// `waiting`, `running`, `built` (the deploy goes on with it), `failed` or `stopped` by a person.
    pub state: String,
    /// A server runs one build at a time, and another one comes first.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub waits_for_another_build: bool,
    /// Why it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// The most memory it used at once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peak_mib: Option<i32>,
}
