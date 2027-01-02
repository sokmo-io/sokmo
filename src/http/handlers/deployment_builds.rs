//! The build of one deploy on the server of its site.

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::{InvalidInput, invalid};
use serde::Serialize;
use sokmo_engine::build::frontend::FRONTEND_MEMORY;
use sokmo_engine::job::JobProblem;
use sokmo_engine::php::extensions::Extension;

use crate::actions::build_memory::Memory;
use crate::actions::deployments::{Actor, NotSetUp, ReleaseChanged, SiteBusy};
use crate::actions::kept_packages::{NothingToLeaveOut, PackagesUsed};
use crate::actions::php_extensions::Ask;
use crate::actions::php_versions;
use crate::actions::server_builds::{self, Help, SiteChanged};
use crate::actions::{build_frontends, build_settings, kept_packages};
use crate::http::handlers::deployments;
use crate::models::{
    BuildState, BuildTrouble, BuildsOn, Deployment, DeploymentPolicy, Release, Server, Site, SiteBuild, SitePolicy,
    Trigger, TroubleCode, User,
};
use crate::services::remote::Remote;

#[laravel::input]
#[validate(authorize(DeploymentPolicy::deploy, route))]
pub struct BuildAgain {
    /// What the server can give decides, see [`build_settings::beyond`].
    pub memory_mib: Option<u32>,
    #[validate(max_length(32))]
    pub extension: Option<String>,
    /// Installs all packages again. It is a way of its own, so it goes with neither of the others.
    pub fresh: Option<bool>,
}

/// Builds the same commit once more, with what the last build lacked.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    deployment: Deployment,
    Valid(input): Valid<BuildAgain>,
) -> laravel::Result<Redirect> {
    let site = Site::find_or_fail(deployment.site_id).await?;
    if input.memory_mib.is_some() || input.extension.is_some() {
        user.authorize(SitePolicy::update, &site).await?;
    }
    crate::actions::site_move::check(&site, "build").await?;
    if site.builds_on == BuildsOn::Unknown {
        invalid!(build => BuildsOn::UNKNOWN);
    }
    let build = SiteBuild::of(deployment.id).await?;
    if input.fresh == Some(true) {
        if input.memory_mib.is_some() || input.extension.is_some() {
            invalid!(build => "A build without kept packages changes nothing else. Start one of the two.");
        }
        let possible = match &build {
            Some(build) => {
                let server = Server::find_or_fail(site.server_id).await?;
                kept_packages::can_do_without(build, &deployment, &site, &server).await?
            }
            None => false,
        };
        if !possible {
            invalid!(build => NothingToLeaveOut.to_string());
        }
        return begin(&user, &site, &deployment, Help::Fresh).await;
    }
    let Some(build) = build.filter(|build| matches!(build.state, BuildState::Failed | BuildState::Stopped)) else {
        invalid!(build => "Only a build that failed or was stopped can run again.");
    };
    if !server_builds::builds_here(&site) {
        invalid!(build => "This site builds with GitHub Actions now. Push a commit, or change it in its settings.");
    }
    if build.server_id != Some(site.server_id) && (input.memory_mib.is_some() || input.extension.is_some()) {
        invalid!(build => "This build ran on another server. Check the current build settings before trying again.");
    }
    let mut help = Help::Nothing;
    if let Some(memory_mib) = input.memory_mib {
        let server = Server::find_or_fail(site.server_id).await?;
        if let Some(reason) = build_settings::beyond(&server, Memory::of(server.id).await?, memory_mib) {
            invalid!(build => reason);
        }
        help = Help::Memory(memory_mib);
    } else if let Some(id) = &input.extension {
        let offered = build
            .problem
            .as_ref()
            .and_then(|trouble| server_builds::offered_extension(trouble));
        let Some(extension) = offered.filter(|extension| extension.id == id) else {
            invalid!(build => "This build did not ask for that extension.");
        };
        if !site.chosen_extensions().on.contains(extension.id) {
            let ask = Ask {
                add: vec![extension.id.to_owned()],
                remove: Vec::new(),
                again: Vec::new(),
                minutes: None,
            };
            if let Err(error) = Box::pin(php_versions::extend(&user, &site, &ask)).await {
                // The page of the build has no field for extensions.
                let Some(refused) = error.downcast_ref::<InvalidInput>() else {
                    return Err(error);
                };
                let reasons: Vec<_> = refused.errors().values().flatten().cloned().collect();
                invalid!(build => reasons.join(" "));
            }
        }
        help = Help::Extension;
    }
    begin(&user, &site, &deployment, help).await
}

async fn begin(user: &User, site: &Site, deployment: &Deployment, help: Help) -> laravel::Result<Redirect> {
    let release = Release::find_or_fail(deployment.release_id).await?;
    let begun = server_builds::again(site, &release, Trigger::Manual, Actor::User(user), help);
    let next = match Box::pin(begun).await {
        Err(error)
            if error.is::<SiteBusy>()
                || error.is::<NotSetUp>()
                || error.is::<ReleaseChanged>()
                || error.is::<SiteChanged>()
                || error.is::<NothingToLeaveOut>() =>
        {
            invalid!(build => error.to_string())
        }
        begun => begun?,
    };
    laravel::inertia::flash(
        "started",
        format!("Building {} again. This page shows each step.", release.short_sha()),
    )?;
    Ok(redirect!(deployments::show, &next))
}

#[laravel::input]
#[validate(authorize(DeploymentPolicy::deploy, route))]
pub struct StopBuild {}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    remote: Inject<dyn Remote>,
    deployment: Deployment,
    Valid(_): Valid<StopBuild>,
) -> laravel::Result<Redirect> {
    crate::actions::site_move::check_sites(&[deployment.site_id], "build").await?;
    if let Err(reason) = Box::pin(server_builds::stop(&*remote, &user, &deployment)).await? {
        invalid!(build => reason);
    }
    laravel::inertia::flash("success", "Stopped the build. The live release was not touched.")?;
    Ok(redirect!(deployments::show, &deployment))
}

#[derive(Serialize)]
pub struct DeploymentBuild {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    another_server: bool,
    state: BuildState,
    waits_for: Option<WaitsFor>,
    can_stop: bool,
    stopped_by: Option<String>,
    memory_mib: i32,
    peak_mib: Option<i32>,
    problem: Option<BuildTrouble>,
    offer: Option<Offer>,
    /// The file that asks for a Node.js version that does not exist. Automatic would take the same one again.
    node_file: Option<String>,
    packages: Vec<PackagesUsed>,
    /// The reader can build the same commit again without the packages that the server keeps.
    can_build_fresh: bool,
}

#[derive(Serialize)]
struct WaitsFor {
    site_id: Option<Uuid>,
    name: String,
}

/// What can make the same commit build.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Offer {
    Memory {
        memory_mib: u32,
        /// The part that comes from the disk of the server.
        from_disk_mib: Option<u32>,
    },
    Extension {
        id: &'static str,
        name: &'static str,
    },
    Token,
    Github,
    Again,
}

impl DeploymentBuild {
    /// `None` when GitHub Actions built it, or when it only takes a release that is there.
    pub async fn load(user: &User, deployment: &Deployment, build: Option<SiteBuild>) -> laravel::Result<Option<Self>> {
        let Some(build) = build else {
            return Ok(None);
        };
        let site = &*deployment.site;
        let waits_for = match server_builds::waits_for(&build).await? {
            Some(other) => {
                let other = Site::find_or_fail(other.site_id).await?;
                let seen = user.can(SitePolicy::view, &other).await?;
                Some(WaitsFor {
                    site_id: seen.then_some(other.public_id),
                    name: if seen { other.name } else { "another site".to_owned() },
                })
            }
            None => None,
        };
        let problem = build.problem.as_ref().map(|problem| problem.0.clone());
        let offer = match (&problem, build.server_id) {
            (Some(trouble), Some(id)) if id == site.server_id => offer(trouble, &build, site, Memory::of(id).await?),
            _ => None,
        };
        let server = Server::find_or_fail(site.server_id).await?;
        let no_such_node = problem.as_ref().and_then(|trouble| trouble.said) == Some(JobProblem::NodeVersion);
        Ok(Some(Self {
            another_server: build.server_id != Some(site.server_id),
            node_file: build_frontends::node_file(&build, deployment).filter(|_| no_such_node),
            packages: kept_packages::used(build.state, build.packages.as_deref()),
            can_build_fresh: kept_packages::can_do_without(&build, deployment, site, &server).await?
                && user.can(SitePolicy::deploy, site).await?,
            can_stop: BuildState::OPEN.contains(&build.state) && user.can(SitePolicy::deploy, site).await?,
            state: build.state,
            waits_for,
            // Before that it is only a wish.
            stopped_by: build.stopped_by.filter(|_| build.state == BuildState::Stopped),
            memory_mib: build.memory_mib,
            peak_mib: build.peak_mib,
            problem,
            offer,
        }))
    }
}

fn offer(trouble: &BuildTrouble, build: &SiteBuild, site: &Site, memory: Memory) -> Option<Offer> {
    match trouble.said {
        Some(JobProblem::NeedsNode) => return Some(Offer::Again),
        // The sign-in of the site is for Composer.
        Some(JobProblem::FrontendSignIn) => return Some(Offer::Github),
        // The text says what to change first.
        Some(JobProblem::NodeVersion | JobProblem::NodeLibrary) => return None,
        _ => {}
    }
    Some(match trouble.code {
        TroubleCode::Memory => {
            let had = u32::try_from(build.memory_mib).unwrap_or_default();
            // Twice as much is more than most servers have, when it was 1 GB.
            let more = if had < FRONTEND_MEMORY && build_frontends::made_by(build).is_some() {
                FRONTEND_MEMORY
            } else if had >= FRONTEND_MEMORY {
                had / 2 * 3
            } else {
                had * 2
            };
            let more = more.min(memory.most());
            if more <= had {
                return Some(Offer::Github);
            }
            let from_disk = memory.free.map(|free| more.saturating_sub(free));
            Offer::Memory {
                memory_mib: more,
                from_disk_mib: from_disk
                    .zip(memory.swap)
                    .map(|(more, swap)| more.min(swap))
                    .filter(|mib| *mib > 0),
            }
        }
        TroubleCode::Extension => {
            let extension: &Extension = server_builds::offered_extension(trouble)?;
            if site.chosen_extensions().on.contains(extension.id) {
                return Some(Offer::Again);
            }
            Offer::Extension {
                id: extension.id,
                name: extension.called(),
            }
        }
        TroubleCode::Token => Offer::Token,
        TroubleCode::Node | TroubleCode::CodeParts => Offer::Github,
        TroubleCode::Php | TroubleCode::Lock | TroubleCode::App => return None,
        TroubleCode::ServerMemory
        | TroubleCode::Disk
        | TroubleCode::Time
        | TroubleCode::Command
        | TroubleCode::Code
        | TroubleCode::Network
        | TroubleCode::Interrupted
        | TroubleCode::User
        | TroubleCode::Server
        | TroubleCode::Unknown => Offer::Again,
    })
}
