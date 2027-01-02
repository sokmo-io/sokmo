//! What can be live while the server did not say yet which release is.

use laravel::model::update;

use super::{Build, may_have_switched, newer_build_deployed, server_built_since, started_again_since, went_live};
use crate::models::{Deployment, Release, Site};

/// Whether newer code than this build can be live. The server did not say yet which release is, so the build waits for
/// that. Its job has an end, and says then that the build was not deployed.
pub(super) async fn may_be_older(site: &Site, build: Build) -> laravel::Result<bool> {
    if !site.release_unknown() {
        return Ok(false);
    }
    for release_id in can_be_live(site).await? {
        let perhaps = Site {
            current_release_id: Some(release_id),
            ..site.clone()
        };
        if newer_build_deployed(&perhaps, build).await? || server_built_since(&perhaps, build).await? {
            return Ok(true);
        }
        if let Some(found) = build.found
            && started_again_since(&perhaps, found).await?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The releases of the deploys that can have switched since Sokmo last knew what was live. A deploy that did not know
/// it either can have failed without a change, so it does not hide the one before it.
async fn can_be_live(site: &Site) -> laravel::Result<Vec<u64>> {
    let knew = Deployment::previous_release_id.is_not_null() | Deployment::was_live.eq(true) | Deployment::worked();
    let knew = site.deployments().filter(knew).order_by(Deployment::id.desc());
    let since = knew.value(Deployment::id).await?.unwrap_or_default();
    let mut releases = may_have_switched(site)
        .filter(Deployment::id.ge(since))
        .pluck(Deployment::release_id)
        .await?;
    releases.sort_unstable();
    releases.dedup();
    Ok(releases)
}

/// The live release. While nobody knows which one it is: the last that surely went live, and the one of the last deploy
/// that can have changed that.
pub async fn perhaps_live(site: &Site) -> laravel::Result<Vec<Release>> {
    let ids = if let Some(live) = site.current_release_id {
        vec![live]
    } else if site.release_unknown() {
        let before = site.deployments().filter(went_live(site));
        let before = before.order_by(Deployment::id.desc()).first().await?;
        let last = may_have_switched(site).order_by(Deployment::id.desc()).first().await?;
        before.into_iter().chain(last).map(|deploy| deploy.release_id).collect()
    } else {
        return Ok(Vec::new());
    };
    site.releases().filter(Release::id.is_in(ids)).get().await
}

/// For a rollback: what was built before it would put back what the person leaves. So would a push that waits, and that
/// was compared with the release from before.
pub(super) async fn leave_older_code(site: &mut Site) -> laravel::Result<()> {
    let mut next_push = site.next_push.clone();
    if let Some(push) = &mut next_push {
        push.0.unsure_since.get_or_insert(laravel::now().timestamp());
    }
    update!(site {
        next_push,
        builds_since: laravel::now()
    })
    .await
}
