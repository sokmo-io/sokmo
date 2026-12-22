use std::time::Duration;

use laravel::container::Inject;
use laravel::db;
use laravel::model::update;
use laravel::prelude::*;
use laravel::queue::{Queueable, job};
use laravel::time::ToSpan;

use crate::models::{Deployment, DeploymentStatus, Server, Site, SiteStatus};
use crate::services::{commands, remote::Remote};

#[derive(Queueable)]
pub struct CheckLiveRelease {
    pub deployment_id: u64,
}

impl CheckLiveRelease {
    const RETRY_AFTER_MINUTES: i64 = 5;
    const GIVE_UP_AFTER_HOURS: i64 = 24;

    /// Asks again about releases that are still unknown: the server may have been restarting.
    pub(crate) async fn retry_unknown() -> laravel::Result<()> {
        let sites = Site::query()
            .filter(Site::status.eq(SiteStatus::Down) & Site::current_release_id.is_null())
            .filter(Site::removing_at.is_null())
            .pluck(Site::id)
            .await?;
        if sites.is_empty() {
            return Ok(());
        }
        let runs = Deployment::query()
            .filter(
                Deployment::site_id.is_in(sites)
                    & Deployment::status.is_in([DeploymentStatus::Failed, DeploymentStatus::RolledBack]),
            )
            .filter(Deployment::finished_at.gt(laravel::now().minus(Self::GIVE_UP_AFTER_HOURS.hours())))
            .filter(Deployment::release_check_started_at.lt(laravel::now().minus(Self::RETRY_AFTER_MINUTES.minutes())))
            .pluck(Deployment::id)
            .await?;
        for id in runs {
            Self::queue_for(id).await;
        }
        Ok(())
    }

    pub(crate) async fn queue_for(deployment_id: u64) {
        if let Err(error) = (Self { deployment_id }).dispatch().await {
            tracing::warn!(deployment_id, %error, "could not queue live release check");
        }
    }

    async fn pending(&self, site: &Site) -> laravel::Result<bool> {
        if !site.release_unknown() || site.removing() {
            return Ok(false);
        }
        let latest = site
            .deployments()
            .order_by(Deployment::id.desc())
            .value(Deployment::id)
            .await?;
        Ok(latest == Some(self.deployment_id))
    }
}

#[job(name = "deployments.check_live_release", queue = "background", tries = 1, timeout = 15.seconds(), unique_for = 10.minutes())]
impl CheckLiveRelease {
    fn unique_id(&self) -> u64 {
        self.deployment_id
    }

    async fn handle(self, remote: Inject<dyn Remote>) -> laravel::Result<()> {
        let claimed = update!(Deployment::query()
            .filter(Deployment::id.eq(self.deployment_id) & Deployment::status.is_in([DeploymentStatus::Failed, DeploymentStatus::RolledBack]))
            .filter(
                Deployment::release_check_started_at.is_null()
                    | Deployment::release_check_started_at.lt(laravel::now().minus(Self::RETRY_AFTER_MINUTES.minutes())),
            ) {
            release_check_started_at: laravel::now(),
        })
        .await?;
        if claimed == 0 {
            return Ok(());
        }
        let run = Deployment::find_or_fail(self.deployment_id).await?;
        let Some(site) = Site::find(run.site_id).await? else {
            return Ok(());
        };
        if !self.pending(&site).await? {
            return Ok(());
        }
        let Some(current) = Box::pin(read_current(&*remote, &site)).await? else {
            return Ok(());
        };
        let release_id = match current {
            Current::Absent => None,
            Current::Release(id) => Some(id),
        };

        db::transaction(async |_| {
            let Some(mut locked) = Site::query().lock_for_update().find(site.id).await? else {
                return Ok(());
            };
            if locked.server_id == site.server_id
                && locked.base_dir() == site.base_dir()
                && self.pending(&locked).await?
            {
                update!(locked {
                    current_release_id: release_id,
                    status: if release_id.is_some() {
                        SiteStatus::Down
                    } else {
                        SiteStatus::Waiting
                    },
                })
                .await?;
            }
            Ok(())
        })
        .await
    }
}

enum Current {
    Absent,
    Release(u64),
}

async fn read_current(remote: &dyn Remote, site: &Site) -> laravel::Result<Option<Current>> {
    let server = Server::query()
        .filter(Server::id.eq(site.server_id) & Server::team_id.eq(site.team_id))
        .first_or_fail()
        .await?;
    let read = async {
        let connection = remote.connect_for_poll(&server).await?;
        let command = commands::read_current(&site.target()?, connection.agent());
        commands::capture_data(&*connection.runner, &command).await
    };
    let Ok(Ok(output)) = tokio::time::timeout(Duration::from_secs(8), read).await else {
        return Ok(None);
    };
    let [target] = output.lines.as_slice() else {
        return Ok(None);
    };
    if !output.succeeded {
        return Ok(None);
    }
    if target == "absent" {
        return Ok(Some(Current::Absent));
    }
    let absolute = format!("{}/releases/", site.base_dir());
    let Some(folder) = target
        .strip_prefix("releases/")
        .or_else(|| target.strip_prefix(&absolute))
    else {
        return Ok(None);
    };
    let id = crate::actions::releases::id_for_folder(site, folder).await?;
    Ok(id.map(Current::Release))
}
