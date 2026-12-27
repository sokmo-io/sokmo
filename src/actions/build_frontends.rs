//! The frontend of a site that its server builds: which Node.js and which package manager make it, with which
//! commands and values. The code says it, and a person can choose something else.

use std::collections::BTreeMap;

use laravel::db::Json;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::{cache, resolve};
use sokmo_engine::build::frontend::{is_node_choice, is_node_version};
use sokmo_engine::build::{BUILD_AGENT, BuildReport, Frontend, NODE_AGENT, PackageManager};
use sokmo_engine::job::JobProblem;

use super::browser_values::BrowserValues;
use super::build_memory::memory_limit;
use super::server_builds::{self, BUILD_STEPS, build_steps, builds_here};
use crate::models::{
    AskedNode, BuildState, BuildTrouble, Deployment, DeploymentStep, FoundFrontend, FrontendChoice, Release, Site,
    SiteBuild, StepStatus, Trigger, TroubleCode,
};
use crate::services::github::GitHub;
use crate::services::recognise::node::{Wanted, node_for};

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

/// Whether the site has a frontend, as far as Sokmo knows. A commit can be the first one with it or without it, so what
/// a build does follows from the build itself.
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
    pub fn automatic_node(&self) -> Wanted {
        self.asked_node().unwrap_or_else(Wanted::newest)
    }

    fn asked_node(&self) -> Option<Wanted> {
        node_for(&self.found.node.as_ref()?.text)
    }

    /// The code asks for something, and no version is that.
    pub fn no_such_node(&self) -> bool {
        self.found.node.is_some() && self.asked_node().is_none()
    }

    fn chosen_node(&self) -> Option<&str> {
        self.choice.node.as_deref().filter(|chosen| is_node_choice(chosen))
    }

    pub fn node(&self) -> String {
        let chosen = self.chosen_node().map(str::to_owned);
        chosen.unwrap_or_else(|| self.automatic_node().version)
    }

    /// For the log, when the version is not plainly the one that the code names.
    fn about_node(&self) -> Option<String> {
        if self.chosen_node().is_some() {
            return None;
        }
        let AskedNode { text, file } = self.found.node.as_ref()?;
        let Some(Wanted { version, .. }) = self.asked_node() else {
            return Some(format!(
                "Sokmo found no version of Node.js for what {file} asks for, so this build uses {}, the newest \
                 long-term one. You can choose another one in the build settings of the site.",
                Wanted::newest().version
            ));
        };
        let same = text.trim().trim_start_matches(['v', 'V', '=']) == version;
        (is_node_version(&version) && !same).then(|| {
            format!(
                "{file} asks for a part of the versions of Node.js, so this build uses exactly {version}: newer ones may \
                 not be in it."
            )
        })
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
        let from = self.chosen_node().map_or_else(|| self.automatic_node().least, |_| None);
        Frontend {
            node: self.node(),
            node_from: from,
            manager,
            manager_version: self.version_of(manager).map(str::to_owned),
            install: self.choice.install.clone(),
            build: self.choice.build.clone(),
            values,
        }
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
                .filter(Site::repository.eq(site.repository.as_str()))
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
/// the memory could only follow the commit before. `said` is `None` when GitHub never answered for this commit.
pub(super) async fn learn(
    site: &mut Site,
    build: &mut SiteBuild,
    deployment: &Deployment,
    release: &Release,
    said: Option<&FoundFrontend>,
) -> laravel::Result<()> {
    if let Some(found) = said {
        update!(build {
            frontend: Some(Json(found.clone()))
        })
        .await?;
        if is_newest(site, deployment, release).await? {
            update!(site {
                frontend_found: Some(Json(found.clone()))
            })
            .await?;
        }
    }
    let frontend = made_by(build).is_some();
    place_steps(deployment, frontend).await?;
    update!(build {
        memory_mib: memory_limit(site, frontend).await?
    })
    .await
}

/// Whether the pages of the site can follow this commit. Somebody can build an older one again, also one of a branch that
/// the site no longer follows. A push is always the newest.
async fn is_newest(site: &Site, deployment: &Deployment, release: &Release) -> laravel::Result<bool> {
    if release.branch.as_ref().is_some_and(|branch| *branch != site.branch) {
        return Ok(false);
    }
    if deployment.trigger == Trigger::Push {
        return Ok(true);
    }
    let known = || {
        let of_the_branch = Release::branch.eq(site.branch.as_str()) & Release::outdated.eq(false);
        site.releases().filter(of_the_branch)
    };
    // Each build has a release of its own, so the first one says when the commit came.
    let first = known()
        .filter(Release::sha.eq(release.sha.as_str()))
        .order_by(Release::id);
    let came = first.value(Release::id).await?.unwrap_or(release.id);
    let newer = known().filter(Release::sha.ne(release.sha.as_str()) & Release::id.gt(came));
    Ok(!newer.exists().await?)
}

/// The frontend that this build makes, as far as its own commit says it.
pub fn made_by(build: &SiteBuild) -> Option<&FoundFrontend> {
    build.frontend.as_deref().filter(|found| found.builds)
}

/// What the agent gets for the frontend, as the site and its deploy have it now. `None` for an app without one, and
/// while nobody could read the code: then the agent says whether it needs one.
pub(super) async fn request(
    site: &Site,
    build: &SiteBuild,
    deployment: &Deployment,
) -> laravel::Result<Option<Frontend>> {
    let Some(found) = made_by(build) else {
        return Ok(None);
    };
    let (values, choice) = (BrowserValues::of(site), chosen(deployment));
    let plan = Plan::new(found, &choice);
    for ((key, _), said) in FRONTEND_STEPS.iter().zip([plan.about_node(), values.said()]) {
        if let Some(said) = said {
            server_builds::say_in(deployment.id, key, &said).await?;
        }
    }
    Ok(Some(plan.request(values.given)))
}

/// The server did not take the build, so nothing ran and what [`request`] wrote in its log is no longer true: a newer
/// commit can take its place. The next request writes it again.
pub(super) async fn take_back(deployment_id: u64) -> laravel::Result<()> {
    let steps = DeploymentStep::query()
        .filter(DeploymentStep::deployment_id.eq(deployment_id))
        .filter(DeploymentStep::key.is_in(FRONTEND_STEPS.map(|(key, _)| key)));
    update!(steps { output: "" }).await?;
    Ok(())
}

/// When the server began with the build that made the JavaScript of this release. `None` when no build of it did: then
/// the files are the ones of the commit.
pub async fn made_at(release_id: u64) -> laravel::Result<Option<Timestamp>> {
    let deployments = Deployment::query()
        .filter(Deployment::release_id.eq(release_id))
        .pluck(Deployment::id)
        .await?;
    let with_it = DeploymentStep::query()
        .filter(DeploymentStep::deployment_id.is_in(deployments))
        .filter(DeploymentStep::key.eq(FRONTEND_STEPS[1].0) & DeploymentStep::status.eq(StepStatus::Ok))
        .pluck(DeploymentStep::deployment_id)
        .await?;
    let build = SiteBuild::query()
        .filter(SiteBuild::deployment_id.is_in(with_it) & SiteBuild::state.eq(BuildState::Built))
        .order_by(SiteBuild::id.desc())
        .first()
        .await?;
    Ok(build.and_then(|build| build.sent_at))
}

/// What somebody had chosen when the deploy began.
fn chosen(deployment: &Deployment) -> FrontendChoice {
    let own = deployment.build_commands.as_ref();
    own.map(|own| own.frontend.clone()).unwrap_or_default()
}

/// The file that named the Node.js of this build. `None` when somebody chose it, or no file asks for one that Sokmo knows.
pub fn node_file(build: &SiteBuild, deployment: &Deployment) -> Option<String> {
    let (found, choice) = (made_by(build)?, chosen(deployment));
    let plan = Plan::new(found, &choice);
    let follows_it = plan.chosen_node().is_none() && plan.asked_node().is_some();
    found
        .node
        .as_ref()
        .filter(|_| follows_it)
        .map(|asked| asked.file.clone())
}

/// The log of a build says it when the app has no lock file, because a person who begins does not know what is missing.
pub(super) async fn tell_of_no_lock_file(build: &SiteBuild, report: Option<&BuildReport>) -> laravel::Result<()> {
    let Some(found) = made_by(build).filter(|_| report.is_some_and(BuildReport::has_no_lock_file)) else {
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
