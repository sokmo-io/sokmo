//! Where a site is built, for agents. They never read or write its commands: those can hold a password.

use laravel::prelude::*;
use laravel::validation::Sometimes;
use sokmo_mcp::{Build, BuildsOn as On, LastBuild, SetBuild};

use super::{Result, internal, refused, signed};
use crate::actions::build_settings::{self, Changes};
use crate::actions::server_builds;
use crate::models::{BuildState, BuildsOn, Deployment, Site, SiteBuild, User};

pub(super) const fn builds_on(on: On) -> BuildsOn {
    match on {
        On::Github => BuildsOn::Github,
        On::Server => BuildsOn::Server,
    }
}

pub(super) const fn told(on: BuildsOn) -> On {
    match on {
        BuildsOn::Github => On::Github,
        BuildsOn::Server => On::Server,
    }
}

/// The site has its server.
pub(super) async fn of(site: &Site) -> Result<Build> {
    let own = site
        .build_commands
        .as_ref()
        .map(|own| (**own).clone())
        .unwrap_or_default();
    let own_commands = [
        ("install", own.install.is_some()),
        ("before_live", own.before_live.is_some()),
        ("after_live", own.after_live.is_some()),
    ];
    Ok(Build {
        builds_on: told(site.builds_on),
        server_needs: build_settings::refusal(&site.server, site.runtime),
        memory_mib: server_builds::memory_limit(site).await.map_err(internal)?,
        memory_chosen: site.build_memory_mib.is_some(),
        own_commands: own_commands
            .into_iter()
            .filter(|(_, own)| *own)
            .map(|(name, _)| name.to_owned())
            .collect(),
        has_sign_in: site.composer_auth.is_some(),
        next_sha: site.next_push.as_ref().map(|push| push.sha.clone()),
        last: last(site).await.map_err(internal)?,
    })
}

async fn last(site: &Site) -> laravel::Result<Option<LastBuild>> {
    let newest = SiteBuild::query()
        .filter(SiteBuild::site_id.eq(site.id))
        .order_by(SiteBuild::id.desc())
        .with(SiteBuild::deployment.with(Deployment::release))
        .first()
        .await?;
    let Some(build) = newest else {
        return Ok(None);
    };
    Ok(Some(LastBuild {
        deployment_id: signed(build.deployment_id),
        sha: build.deployment.release.sha.clone(),
        state: match build.state {
            BuildState::Waiting => "waiting",
            BuildState::Running => "running",
            BuildState::Built => "built",
            BuildState::Failed => "failed",
            BuildState::Stopped => "stopped",
        }
        .to_owned(),
        // Without a name: it can be a site that the token may not see.
        waits_for_another_build: server_builds::waits_for(&build).await?.is_some(),
        problem: build.problem.as_ref().map(|problem| problem.text.clone()),
        peak_mib: build.peak_mib,
    }))
}

pub(super) async fn set(user: &User, site: &Site, input: SetBuild) -> Result<Build> {
    let changes = Changes {
        builds_on: input.builds_on.map(builds_on),
        memory_mib: match input.memory_mib {
            Some(memory) => Sometimes::Present(Some(memory)),
            None => Sometimes::Missing,
        },
        ..Changes::default()
    };
    let mut now = Box::pin(build_settings::save(user, site, changes))
        .await
        .map_err(refused)?;
    now.load(Site::server).await.map_err(internal)?;
    of(&now).await
}
