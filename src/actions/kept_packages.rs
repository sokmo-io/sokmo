//! The packages that a server keeps from an earlier good build of a site: whether a build used them, and the one way to
//! build without them. See `docs/decisions/0042-installed-packages.md`.

use laravel::db::Json;
use laravel::model::update;
use serde::Serialize;
use sokmo_engine::build::{BuildReport, PACKAGES_AGENT, Packages};

use super::log_sources::has_agent;
use super::server_builds::builds_here;
use crate::models::{
    BuildPackages, BuildState, Deployment, DeploymentStatus, Release, Server, Site, SiteBuild, oldest_of,
};

/// Saves what the agent says about them, as soon as it says it.
pub(super) async fn note(build: &mut SiteBuild, report: &BuildReport) -> laravel::Result<()> {
    let said = BuildPackages {
        php: report.php_packages,
        frontend: report.frontend_packages,
    };
    if said == BuildPackages::default() || build.packages.as_deref() == Some(&said) {
        return Ok(());
    }
    update!(build {
        packages: Some(Json(said))
    })
    .await
}

/// Where the packages of one kind came from, for a page.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct PackagesUsed {
    kind: &'static str,
    /// They are those of an earlier build.
    kept: bool,
    text: &'static str,
}

/// One for each kind that the agent said something about. Before the end of a build it can still change.
pub fn used(state: BuildState, packages: Option<&BuildPackages>) -> Vec<PackagesUsed> {
    let Some(packages) = packages.filter(|_| BuildState::ENDED.contains(&state)) else {
        return Vec::new();
    };
    [("php", packages.php), ("frontend", packages.frontend)]
        .into_iter()
        .filter_map(|(kind, packages)| {
            packages.map(|packages| PackagesUsed {
                kind,
                kept: packages == Packages::Kept,
                text: packages.message(),
            })
        })
        .collect()
}

/// Whether the same commit can be built again without them. Only the last build of a site can say that something is
/// odd with its packages, and only when it used kept ones.
pub async fn can_do_without(
    build: &SiteBuild,
    deployment: &Deployment,
    site: &Site,
    server: &Server,
) -> laravel::Result<bool> {
    let used = build
        .packages
        .as_deref()
        .is_some_and(|packages| [packages.php, packages.frontend].contains(&Some(Packages::Kept)));
    if !used || !BuildState::ENDED.contains(&build.state) || !builds_here(site) || deployment.site_id != site.id {
        return Ok(false);
    }
    // An old commit does not take the place of the live one, only because its build is the last one.
    let stays = match deployment.status {
        DeploymentStatus::Succeeded => site.current_release_id == Some(deployment.release_id),
        DeploymentStatus::Failed | DeploymentStatus::RolledBack => true,
        DeploymentStatus::Queued | DeploymentStatus::Running | DeploymentStatus::Unknown => false,
    };
    if !stays {
        return Ok(false);
    }
    let later = oldest_of(Deployment::query(), Deployment::site_id, site.id)
        .filter(Deployment::id.gt(deployment.id))
        .value(Deployment::id)
        .await?
        .is_some();
    Ok(
        !later
            && build.server_id == Some(server.id)
            && site.server_id == server.id
            && has_agent(server, PACKAGES_AGENT),
    )
}

/// Something changed after the page had offered it.
#[derive(Debug, thiserror::Error)]
#[error("Only the last build of a site can run again without kept packages, and only when it used some.")]
pub struct NothingToLeaveOut;

/// Whether the next build of this release uses none of them. The caller holds the site and its server.
pub(super) async fn leaves_out(asked: bool, release: &Release, site: &Site, server: &Server) -> laravel::Result<bool> {
    let deployments = Deployment::query().filter(Deployment::release_id.eq(release.id));
    let build = SiteBuild::query()
        .filter(SiteBuild::deployment_id.is_in(deployments.select_column(Deployment::id)))
        .order_by(SiteBuild::id.desc())
        .first()
        .await?;
    if !asked {
        // Somebody asked before, and only a good build proves that the server removed them.
        return Ok(build.is_some_and(|build| {
            build.server_id == Some(server.id) && build.without_kept && build.state != BuildState::Built
        }));
    }
    if let Some(build) = build {
        let deployment = Deployment::find_or_fail(build.deployment_id).await?;
        if can_do_without(&build, &deployment, site, server).await? {
            return Ok(true);
        }
    }
    Err(NothingToLeaveOut.into())
}
