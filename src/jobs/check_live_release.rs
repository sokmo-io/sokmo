use laravel::container::Inject;
use laravel::db;
use laravel::model::update;
use laravel::prelude::*;
use laravel::queue::{Queueable, job};
use laravel::time::ToSpan;

use crate::actions::{deployments, releases, site_protection, sites};
use crate::models::{Deployment, DeploymentStatus, Server, Site, SiteStatus, newest_of};
use crate::services::remote::Remote;

/// Asks a server which release is live after a deploy that did not say. The deploy may have stopped
/// between the switch and the restart, so a part of the app that still runs another release restarts first.

#[derive(Queueable)]
pub struct CheckLiveRelease {
    pub deployment_id: u64,
}

impl CheckLiveRelease {
    const RETRY_AFTER_MINUTES: i64 = 5;
    const GIVE_UP_AFTER_HOURS: i64 = 24;

    /// Asks again about releases that are still unknown: the server may have been restarting. And about
    /// apps that ran an old release the last time: a restart from elsewhere can have helped.
    pub(crate) async fn retry_unknown() -> laravel::Result<()> {
        let behind = Server::work_sites()
            .filter(Site::known_runtime())
            .filter(Site::running_release.is_not_null() & Site::removing_at.is_null())
            .get()
            .await?;
        for site in behind {
            if let Some(id) = Self::latest(&site).await? {
                Self::queue_for(id).await;
            }
        }
        let sites = Server::work_sites()
            .filter(Site::known_runtime())
            .filter(Site::current_release_id.is_null())
            // Down or unknown, as `release_unknown` says.
            .filter(Site::status.is_not_in([SiteStatus::Up, SiteStatus::Deploying, SiteStatus::Waiting]))
            .filter(Site::removing_at.is_null())
            .get()
            .await?;
        let mut newest = Vec::new();
        for site in &sites {
            newest.extend(Self::latest(site).await?);
        }
        if newest.is_empty() {
            return Ok(());
        }
        let runs = Deployment::query()
            .filter(
                Deployment::id.is_in(newest)
                    & Deployment::status.is_in([DeploymentStatus::Failed, DeploymentStatus::RolledBack]),
            )
            .filter(Deployment::finished_at.gt(laravel::now().minus(Self::GIVE_UP_AFTER_HOURS.hours())))
            .filter(Self::is_due())
            .pluck(Deployment::id)
            .await?;
        for id in runs {
            Self::queue_for(id).await;
        }
        Ok(())
    }

    /// Asks also when the checks of the first day have ended, because a person waits for the answer. Not again when the
    /// server was asked a moment ago.
    pub(crate) async fn ask_again(site: &Site) -> laravel::Result<()> {
        let Some(id) = Self::latest(site).await? else {
            return Ok(());
        };
        let last = Deployment::query().filter(Deployment::id.eq(id) & Self::is_due());
        if last.exists().await? {
            Self::queue_for(id).await;
        }
        Ok(())
    }

    /// Without a start the panel stopped before it could ask at all.
    fn is_due() -> db::Condition {
        Deployment::release_check_started_at.is_null()
            | Deployment::release_check_started_at.lt(laravel::now().minus(Self::RETRY_AFTER_MINUTES.minutes()))
    }

    pub(crate) async fn queue_for(deployment_id: u64) {
        if let Err(error) = (Self { deployment_id }).dispatch().await {
            tracing::warn!(deployment_id, %error, "could not queue live release check");
        }
    }

    async fn pending(&self, site: &Site) -> laravel::Result<bool> {
        if site.removing() || !(site.release_unknown() || site.running_release.is_some()) {
            return Ok(false);
        }
        Ok(Self::latest(site).await? == Some(self.deployment_id))
    }

    async fn latest(site: &Site) -> laravel::Result<Option<u64>> {
        newest_of(Deployment::query(), Deployment::site_id, site.id)
            .value(Deployment::id)
            .await
    }

    /// Restarts what still runs another release, once, and looks again. Later checks only look, and so does each
    /// one about a deploy from before a restore of the panel: the server can have gone on since. A site with a name
    /// that only a newer panel knows is only looked at too. `None` while another restart runs: a later check does it then.
    async fn finish_switch(
        &self,
        remote: &dyn Remote,
        site: &Site,
        run: &Deployment,
        seen: releases::Live,
    ) -> laravel::Result<Option<releases::Live>> {
        let old = |site: &Site| site.restored_at.is_some_and(|at| run.created_at <= at);
        if seen.behind.is_empty() || old(site) || site.is_unfamiliar() {
            return Ok(Some(seen));
        }
        let kinds: Vec<_> = seen.behind.iter().map(|(kind, _)| *kind).collect();
        // No deploy starts in the meantime: this would stop its new processes.
        let lock = deployments::restart_lock(site)?;
        let restart = lock.block(10.seconds()).get(async || {
            let fresh = Site::find_or_fail(site.id).await?;
            if old(&fresh) || fresh.is_unfamiliar() || !fresh.release_unknown() || !self.pending(&fresh).await? {
                return Ok(Vec::new());
            }
            sites::restart_alone(remote, site, &kinds, true).await
        });
        let busy = |error: &laravel::Error| error.is::<sites::RestartBusy>();
        match Box::pin(restart).await {
            Ok(done) if done.is_empty() => return Ok(Some(seen)),
            Ok(done) => {
                let errors: Vec<_> = done.into_iter().filter_map(|(_, state)| state.err()).collect();
                for error in &errors {
                    tracing::warn!(site_id = site.id, %error, "could not restart what runs an old release");
                }
                if errors.iter().any(busy) {
                    return Ok(None);
                }
            }
            Err(error) if busy(&error) => return Ok(None),
            Err(error) => {
                tracing::warn!(site_id = site.id, %error, "could not restart what runs an old release");
            }
        }
        Ok(Some(releases::live(remote, site).await?.unwrap_or(seen)))
    }
}

#[job(name = "deployments.check_live_release", queue = "background", tries = 1, timeout = 7.minutes(), unique_for = 10.minutes())]
impl CheckLiveRelease {
    fn unique_id(&self) -> u64 {
        self.deployment_id
    }

    async fn handle(self, remote: Inject<dyn Remote>) -> laravel::Result<()> {
        let claimed = update!(Deployment::query()
            .filter(Deployment::site_id.is_in(Site::work_ids()))
            .filter(Deployment::id.eq(self.deployment_id) & Deployment::status.is_in([DeploymentStatus::Failed, DeploymentStatus::RolledBack]))
            .filter(Self::is_due()) {
            release_check_started_at: laravel::now(),
        })
        .await?;
        if claimed == 0 {
            return Ok(());
        }
        let run = Deployment::find_or_fail(self.deployment_id).await?;
        let Some(site) = Server::work_sites()
            .filter(Site::known_runtime())
            .find(run.site_id)
            .await?
        else {
            return Ok(());
        };
        if !self.pending(&site).await? {
            return Ok(());
        }
        let Some(seen) = Box::pin(releases::live(&*remote, &site)).await? else {
            return Ok(());
        };
        let Some(seen) = Box::pin(self.finish_switch(&*remote, &site, &run, seen)).await? else {
            return Ok(());
        };
        if seen.says_nothing() {
            return Ok(());
        }
        let running = seen.running();

        db::transaction(async |_| {
            let Some(mut locked) = Site::for_work().lock_for_update().find(site.id).await? else {
                return Ok(());
            };
            if locked.server_id == site.server_id
                && locked.base_dir() == site.base_dir()
                && self.pending(&locked).await?
            {
                if locked.release_unknown() {
                    let status = if seen.release_id.is_some() {
                        SiteStatus::Down
                    } else {
                        SiteStatus::Waiting
                    };
                    update!(locked {
                        current_release_id: seen.release_id,
                        status: locked.status.replaced_by(status),
                    })
                    .await?;
                }
                update!(locked {
                    running_release: running
                })
                .await?;
                site_protection::read_code(&locked).await?;
            }
            Ok(())
        })
        .await
    }
}
