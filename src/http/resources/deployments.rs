//! What a site serves, and how its last deploy went.

use crate::models::{DeploymentStatus, Site};

pub fn release_sha(site: &Site) -> Option<String> {
    site.current_release
        .as_ref()
        .map(|release| release.short_sha().to_owned())
}

/// One line about the site's last deploy...
pub(super) fn note(site: &Site) -> String {
    if site.release_unknown() {
        return "Live release unknown. Check current on the server.".into();
    }
    let current = release_sha(site);

    let Some(deployment) = site.latest_deployment.as_ref() else {
        return match current {
            Some(sha) => format!("Serving {sha}"),
            None => "Waiting for its first deploy".to_owned(),
        };
    };

    let sha = deployment.release.short_sha();

    match deployment.status {
        DeploymentStatus::Queued | DeploymentStatus::Running => format!("Deploying {sha}"),
        _ if deployment.build_stopped => format!("The build of {sha} was stopped"),
        _ if deployment.restored_healthy == Some(false) => {
            "Rolled back, but the previous release is failing too".into()
        }
        DeploymentStatus::Failed
            if deployment.cause.as_deref() == Some("server")
                && site.current_release_id == Some(deployment.release_id) =>
        {
            "Not rolled back: the server has a problem".into()
        }
        DeploymentStatus::Failed if deployment.out_of_reach() => {
            format!("{sha} is live, but visitors did not reach it")
        }
        DeploymentStatus::RolledBack => match current {
            Some(current) => format!("{sha} failed its health check; rolled back to {current}"),
            None => format!("{sha} failed its health check and was rolled back"),
        },
        DeploymentStatus::Failed => format!("Deploy of {sha} failed"),
        DeploymentStatus::Succeeded => format!("Deployed {sha}"),
    }
}
