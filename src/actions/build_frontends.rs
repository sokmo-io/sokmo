//! The frontend of a site that its server builds: which Node.js and which package manager make it, with which
//! commands and values. The code says it, and a person can choose something else.

use std::collections::{BTreeMap, HashMap};

use laravel::db::Json;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::{cache, resolve};
use sokmo_engine::build::frontend::{MAX_VALUES, MAX_VALUES_SIZE, is_node_choice, is_value_name};
use sokmo_engine::build::{BUILD_AGENT, BuildReport, Frontend, NODE_AGENT, PackageManager};
use sokmo_engine::job::JobProblem;
use sokmo_mcp::EnvType;

use super::build_memory::memory_limit;
use super::environments;
use super::server_builds::{self, BUILD_STEPS, build_steps, builds_here};
use crate::models::{
    BuildTrouble, Deployment, DeploymentStep, FoundFrontend, FrontendChoice, Site, SiteBuild, TroubleCode,
};
use crate::services::github::GitHub;
use crate::services::recognise::node::{NODE, node_for};
use crate::support::dotenv;

/// Between the preparation of the app and the packing, and only for a build that has them.
pub const FRONTEND_STEPS: [(&str, &str); 2] = [
    ("build_node", "Install JavaScript packages"),
    ("build_frontend", "Build the frontend"),
];

/// What a person can choose, in the order of the page.
pub const MANAGERS: [PackageManager; 4] = [
    PackageManager::Npm,
    PackageManager::Pnpm,
    PackageManager::Yarn,
    PackageManager::Bun,
];

/// The steps of a build as `(key, label)`, in their order.
pub fn steps(frontend: bool) -> Vec<(&'static str, &'static str)> {
    let mut steps = BUILD_STEPS.to_vec();
    if frontend {
        let last = steps.len() - 1;
        steps.splice(last..last, FRONTEND_STEPS);
    }
    steps
}

/// Whether a build of the site makes a frontend, as far as Sokmo knows.
pub fn has_one(site: &Site) -> bool {
    site.frontend_found.as_ref().is_some_and(|found| found.builds)
}

/// The first agent that can build such an app.
pub const fn agent_for(frontend: bool) -> (u64, u64, u64) {
    if frontend { NODE_AGENT } else { BUILD_AGENT }
}

/// What the code says and what a person chose, together.
pub struct Plan<'a> {
    found: &'a FoundFrontend,
    choice: &'a FrontendChoice,
}

impl<'a> Plan<'a> {
    pub fn new(found: &'a FoundFrontend, choice: &'a FrontendChoice) -> Self {
        Self { found, choice }
    }

    /// What the code asks for, or the newest version with long-term support.
    pub fn automatic_node(&self) -> String {
        let asked = self.found.node.as_ref();
        asked.map_or_else(|| NODE.to_owned(), |asked| node_for(&asked.text))
    }

    pub fn node(&self) -> String {
        let chosen = self.choice.node.clone().filter(|chosen| is_node_choice(chosen));
        chosen.unwrap_or_else(|| self.automatic_node())
    }

    pub fn automatic_manager(&self) -> PackageManager {
        let named = self.found.manager.as_ref();
        named.map_or(PackageManager::Npm, |named| named.name)
    }

    pub fn manager(&self) -> PackageManager {
        self.choice.manager.unwrap_or_else(|| self.automatic_manager())
    }

    /// The exact version that the code names for this package manager.
    fn version_of(&self, manager: PackageManager) -> Option<&str> {
        let named = self.found.manager.as_ref().filter(|named| named.name == manager)?;
        named.version.as_deref()
    }

    /// The command that installs the packages when nobody wrote one.
    pub fn install_with(&self, manager: PackageManager) -> &'static str {
        let locked = self.found.lock_of(manager).is_some();
        match (manager, self.version_of(manager)) {
            // Its two generations have other options, and the server looks which one it is.
            (PackageManager::Yarn, None) => "yarn install",
            (_, version) => manager.install(version, locked),
        }
    }

    /// The request to the agent. It fills in the commands that nobody wrote.
    pub fn request(&self, values: BTreeMap<String, String>) -> Frontend {
        let manager = self.manager();
        Frontend {
            node: self.node(),
            manager,
            manager_version: self.version_of(manager).map(str::to_owned),
            install: self.choice.install.clone(),
            build: self.choice.build.clone(),
            values,
        }
    }
}

/// The values of the site's environment that go into the frontend.
#[derive(Default)]
struct BrowserValues {
    given: BTreeMap<String, String>,
    /// Marked Secret. Everybody who opens the site could read it.
    secret: Vec<String>,
    /// More than one build takes.
    beyond: Vec<String>,
}

impl BrowserValues {
    /// `config` has the names that are no secret.
    fn of(environment: &HashMap<String, String>, config: &[String]) -> Self {
        let mut names: Vec<&String> = environment.keys().filter(|name| is_value_name(name)).collect();
        names.sort_unstable();
        let mut values = Self::default();
        let mut size = 0;
        for name in names {
            let value = environment[name].replace('\0', "");
            let more = size + name.len() + value.len();
            if environments::metadata(name.clone(), config).kind == EnvType::Secret {
                values.secret.push(name.clone());
            } else if values.given.len() == MAX_VALUES || more > MAX_VALUES_SIZE {
                values.beyond.push(name.clone());
            } else {
                size = more;
                values.given.insert(name.clone(), value);
            }
        }
        values
    }

    /// Which of them are not in the build, for its log. Never a value.
    fn left_out(&self) -> Option<String> {
        let mut said = Vec::new();
        if !self.secret.is_empty() {
            said.push(format!(
                "Not in this build, because the Environment page has it as Secret: {}. Save it as Config there if every \
                 visitor may read it.",
                environments::diary_keys(&self.secret)
            ));
        }
        if !self.beyond.is_empty() {
            said.push(format!(
                "Not in this build, because one build takes at most {MAX_VALUES} values with {} KB: {}. Remove some \
                 VITE_ values on the Environment page.",
                MAX_VALUES_SIZE / 1024,
                environments::diary_keys(&self.beyond)
            ));
        }
        (!said.is_empty()).then(|| said.join("\n"))
    }
}

/// Gives a deploy the steps of its build, in place of those that it has.
pub(super) async fn place_steps(deployment: &Deployment, frontend: bool) -> laravel::Result<()> {
    let wanted = steps(frontend);
    let there = build_steps(deployment.id).await?;
    if there
        .iter()
        .map(|step| step.key.as_str())
        .eq(wanted.iter().map(|(key, _)| *key))
    {
        return Ok(());
    }
    deployment
        .steps()
        .filter(DeploymentStep::position.le(0))
        .delete()
        .await?;
    let first = 1 - i16::try_from(wanted.len())?;
    for (position, (key, label)) in (first..).zip(wanted) {
        create!(deployment.steps() {
            position,
            key,
            label,
            command: "",
        })
        .await?;
    }
    Ok(())
}

/// How long the page waits before it asks GitHub once more for what it did not say.
const ASK_AGAIN: i64 = 60;

/// What the code of the site says about its frontend. Without an answer from before it asks GitHub, for the page of a
/// site that no build has read yet. `None`: nobody knows.
pub async fn found(site: &Site) -> laravel::Result<Option<FoundFrontend>> {
    if let Some(found) = &site.frontend_found {
        return Ok(Some(found.0.clone()));
    }
    if !builds_here(site) || !cache::add(&format!("frontend:asked:{}", site.id), &true, ASK_AGAIN.seconds()).await? {
        return Ok(None);
    }
    match resolve::<GitHub>().await?.frontend_of(site).await {
        Ok(found) => {
            // A build or another branch can have been faster.
            let unread = Site::query()
                .filter(Site::id.eq(site.id) & Site::branch.eq(site.branch.as_str()))
                .filter(Site::frontend_found.is_null());
            update!(unread {
                frontend_found: Some(Json(found.clone()))
            })
            .await?;
            Ok(Some(found))
        }
        Err(error) => {
            tracing::warn!(site_id = site.id, %error, "could not read how the frontend is built");
            Ok(None)
        }
    }
}

/// Saves what the code of a build says, before it is sent. The site and its build are locked. Until now the steps and
/// the memory could only follow the commit before.
pub(super) async fn learn(
    site: &mut Site,
    build_id: u64,
    deployment: &Deployment,
    found: &FoundFrontend,
) -> laravel::Result<()> {
    place_steps(deployment, found.builds).await?;
    update!(site {
        frontend_found: Some(Json(found.clone()))
    })
    .await?;
    update!(SiteBuild::query().filter(SiteBuild::id.eq(build_id)) {
        memory_mib: i32::try_from(memory_limit(site).await?)?
    })
    .await
    .map(|_| ())
}

/// What the agent gets for the frontend, as the site and its deploy have it now. `None` for an app without one, and
/// while nobody could read the code: then the agent says whether it needs one.
pub(super) async fn request(site: &Site, deployment: &Deployment) -> laravel::Result<Option<Frontend>> {
    let Some(found) = site.frontend_found.as_ref().filter(|found| found.builds) else {
        return Ok(None);
    };
    let values = BrowserValues::of(&dotenv::read(&environments::whole(site)), &site.environment_config_keys);
    if let Some(said) = values.left_out() {
        server_builds::say_in(deployment.id, FRONTEND_STEPS[1].0, &said).await?;
    }
    Ok(Some(Plan::new(found, &chosen(deployment)).request(values.given)))
}

/// What somebody had chosen when the deploy began.
fn chosen(deployment: &Deployment) -> FrontendChoice {
    let own = deployment.build_commands.as_ref();
    own.map(|own| own.frontend.clone()).unwrap_or_default()
}

/// The log of a build says it when the app has no lock file, because a person who begins does not know what is missing.
pub(super) async fn tell_of_no_lock_file(
    build: &SiteBuild,
    site: &Site,
    report: Option<&BuildReport>,
) -> laravel::Result<()> {
    let found = site.frontend_found.as_ref();
    let Some(found) = found.filter(|_| report.is_some_and(BuildReport::has_no_lock_file)) else {
        return Ok(());
    };
    let deployment = Deployment::find_or_fail(build.deployment_id).await?;
    let manager = Plan::new(found, &chosen(&deployment)).manager();
    let file = lock_file(manager);
    let text = format!(
        "Your code has no {file}, so each build can get other versions of the packages. Run {} install on your computer \
         and push {file}.",
        manager.name()
    );
    server_builds::say_in(deployment.id, FRONTEND_STEPS[0].0, &text).await
}

/// The lock file that this package manager writes today.
pub const fn lock_file(manager: PackageManager) -> &'static str {
    match manager {
        PackageManager::Npm => "package-lock.json",
        PackageManager::Pnpm => "pnpm-lock.yaml",
        PackageManager::Yarn => "yarn.lock",
        PackageManager::Bun => "bun.lock",
    }
}

/// Why the frontend made no release. `None` for a problem of another part.
pub(super) fn trouble(problem: JobProblem, report: Option<&BuildReport>) -> Option<BuildTrouble> {
    let code = match problem {
        JobProblem::NeedsNode | JobProblem::NodeVersion | JobProblem::NodeLibrary => TroubleCode::Node,
        JobProblem::NodeSource => TroubleCode::Network,
        JobProblem::NodeNotSaved => TroubleCode::Server,
        JobProblem::FrontendLockMismatch => TroubleCode::Lock,
        JobProblem::FrontendSignIn => TroubleCode::Token,
        JobProblem::PackageManagerFailed | JobProblem::FrontendPackagesFailed | JobProblem::FrontendFailed => {
            TroubleCode::Command
        }
        _ => return None,
    };
    let text = report.map_or_else(|| problem.message_for_build(), |report| report.message(problem));
    Some(BuildTrouble {
        said: Some(problem),
        ..server_builds::trouble(code, text)
    })
}

#[cfg(test)]
mod tests;
