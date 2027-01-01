//! Where a site is built, for agents. They never read or write its commands: those can hold a password.

use laravel::prelude::*;
use laravel::validation::Sometimes;
use sokmo_engine::build::PackageManager;
use sokmo_mcp::{Build, BuildFrontend, BuildsOn as On, ChosenManager, FailedBuild, LastBuild, SetBuild};

use super::{Result, internal, refused, signed, time};
use crate::actions::build_frontends::{self, Plan};
use crate::actions::build_memory::{self, Memory};
use crate::actions::build_settings::{self, Changes};
use crate::actions::failed_builds;
use crate::actions::frontend_choice::FrontendChanges;
use crate::actions::server_builds;
use crate::models::{
    BuildFailure, BuildState, BuildsOn, Deployment, FoundFrontend, FrontendChoice, Site, SiteBuild, User, newest_of,
};
use crate::support::outside::one_line;
use crate::support::redact::Redactor;

pub(super) const fn builds_on(on: On) -> BuildsOn {
    match on {
        On::Github => BuildsOn::Github,
        On::Server => BuildsOn::Server,
    }
}

pub(super) fn told(on: BuildsOn) -> Result<On> {
    match on {
        BuildsOn::Github => Ok(On::Github),
        BuildsOn::Server => Ok(On::Server),
        BuildsOn::Unknown => Err(sokmo_mcp::PanelError::Conflict(BuildsOn::UNKNOWN.into())),
    }
}

/// The site has its server.
pub(super) async fn of(site: &Site) -> Result<Build> {
    let builds_on = told(site.builds_on)?;
    let own = site
        .build_commands
        .as_ref()
        .map(|own| (**own).clone())
        .unwrap_or_default();
    let own_commands = [
        ("install", own.install.is_some()),
        ("frontend_install", own.frontend.install.is_some()),
        ("frontend_build", own.frontend.build.is_some()),
        ("before_live", own.before_live.is_some()),
        ("after_live", own.after_live.is_some()),
    ];
    let found = build_frontends::found(site).await.map_err(internal)?;
    let found = found.as_ref().filter(|found| found.builds);
    let memory = Memory::of(site.server_id).await.map_err(internal)?;
    let refusal = build_settings::refusal(&site.server, site.runtime, found.is_some());
    Ok(Build {
        builds_on,
        server_needs: refusal
            .or_else(|| found.and_then(|found| build_memory::too_small(&site.server, memory, found.library))),
        memory_mib: memory.limit(site.build_memory_mib, found.is_some()),
        memory_chosen: site.build_memory_mib.is_some(),
        frontend: found.map(|found| frontend(found, &own.frontend)),
        own_commands: own_commands
            .into_iter()
            .filter(|(_, own)| *own)
            .map(|(name, _)| name.to_owned())
            .collect(),
        has_sign_in: site.composer_auth.is_some(),
        next_sha: site.next_push.as_ref().map(|push| push.sha.clone()),
        last: last(site).await.map_err(internal)?,
        failed_build: failed_build(site).await.map_err(internal)?,
    })
}

fn frontend(found: &FoundFrontend, choice: &FrontendChoice) -> BuildFrontend {
    let plan = Plan::new(found, choice);
    BuildFrontend {
        node_version: plan.node(),
        node_chosen: choice.node.is_some(),
        package_manager: plan.manager().name().to_owned(),
        package_manager_chosen: choice.manager.is_some(),
        has_lock_file: found.lock_of(plan.manager()).is_some(),
    }
}

async fn failed_build(site: &Site) -> laravel::Result<Option<FailedBuild>> {
    let open = failed_builds::open(site.team_id, None, Some(site.id)).await?;
    Ok(open.into_iter().next().map(|run| FailedBuild {
        builds_on: On::Github,
        sha: run.full_sha,
        message: one_line(&Redactor::for_site(site).redact(&run.message), 200),
        reason: match run.reason {
            BuildFailure::Failed => "failed",
            BuildFailure::TimedOut => "timed_out",
            BuildFailure::NotStarted => "not_started",
        }
        .to_owned(),
        failed_at: time(run.failed_at),
        url: run.url,
    }))
}

async fn last(site: &Site) -> laravel::Result<Option<LastBuild>> {
    let newest = newest_of(SiteBuild::query(), SiteBuild::site_id, site.id)
        .with(SiteBuild::deployment.with(Deployment::release))
        .first()
        .await?;
    let Some(build) = newest else {
        return Ok(None);
    };
    Ok(Some(LastBuild {
        builds_on: On::Server,
        deployment_id: signed(build.deployment_id),
        sha: build.deployment.release.sha.clone(),
        state: match build.state {
            BuildState::Waiting => "waiting",
            BuildState::Running => "running",
            BuildState::Built => "built",
            BuildState::Failed => "failed",
            BuildState::Stopped => "stopped",
            BuildState::Unknown => "unknown",
        }
        .to_owned(),
        // Without a name: it can be a site that the token may not see.
        waits_for_another_build: server_builds::waits_for(&build).await?.is_some(),
        problem: build.problem.as_ref().map(|problem| problem.text.clone()),
        peak_mib: build.peak_mib,
    }))
}

/// `None` follows the code.
const fn manager_of(chosen: ChosenManager) -> Option<PackageManager> {
    match chosen {
        ChosenManager::Automatic => None,
        ChosenManager::Npm => Some(PackageManager::Npm),
        ChosenManager::Pnpm => Some(PackageManager::Pnpm),
        ChosenManager::Yarn => Some(PackageManager::Yarn),
        ChosenManager::Bun => Some(PackageManager::Bun),
    }
}

pub(super) async fn set(user: &User, site: &Site, input: SetBuild) -> Result<Build> {
    let changes = Changes {
        builds_on: input.builds_on.map(builds_on),
        memory_mib: match input.memory_mib {
            Some(memory) => Sometimes::Present(Some(memory)),
            None => Sometimes::Missing,
        },
        frontend: FrontendChanges {
            node: match input.node_version {
                Some(version) => Sometimes::Present(Some(version).filter(|version| version != "automatic")),
                None => Sometimes::Missing,
            },
            manager: match input.package_manager {
                Some(manager) => Sometimes::Present(manager_of(manager)),
                None => Sometimes::Missing,
            },
            ..FrontendChanges::default()
        },
        ..Changes::default()
    };
    let mut now = Box::pin(build_settings::save(user, site, changes))
        .await
        .map_err(refused)?;
    now.load(Site::server).await.map_err(internal)?;
    of(&now).await
}
