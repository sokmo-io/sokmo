//! What follows a run: reading the server again, telling people, and the jobs that look at the new release.
//! None of it can change how the deploy ended, so a failure here is only logged.

use super::Run;
use super::ending::{Ending, Live};
use crate::actions;
use crate::jobs::{CheckLiveRelease, FetchFavicon, NoteDeployChanges, ReadRelease};
use crate::models::DeploymentStatus;
use crate::services::remote::Connection;

impl Run {
    /// Reads what the run changed on the server. `finished` says that the engine came to an end of its plan.
    pub(super) async fn read_server(&self, connection: Option<&Connection>, finished: bool) {
        let site = &self.site;
        // When the run got as far as restarting the units, read what they are now, so the site
        // page is not stale. A run that stopped earlier left them as they were.
        if self.steps.restarted()
            && let Some(connection) = connection
            && let Err(error) = actions::sites::refresh_units(connection, site).await
        {
            tracing::warn!(site_id = site.id, %error, "could not read unit states after the deploy");
        }
        let finished = connection.filter(|_| finished);
        let listed = match finished {
            Some(connection) => Box::pin(actions::releases::refresh(connection, site)).await,
            None => Err(laravel::Error::msg("The deploy did not come that far.")),
        };
        if let Err(error) = listed {
            tracing::warn!(site_id = site.id, %error, "could not read kept releases");
            actions::releases::read_soon(site.id).await;
        }
        // A deploy makes a key when the server has none, and a restored database cannot be read without it. One that
        // failed later may have used it in a migration. The panel can have an older one.
        if let Some(connection) = finished
            && let Err(error) = Box::pin(actions::environments::take_app_key(connection, &mut site.clone())).await
        {
            tracing::warn!(site_id = site.id, %error, "could not save the app key");
        }
    }

    pub(super) async fn tell(&self, ending: &Ending) {
        let deployment_id = self.deployment.id;
        if matches!(ending.live, Live::Unknown) {
            CheckLiveRelease::queue_for(deployment_id).await;
        }
        let stopped = actions::deploy_news::Stopped {
            step: ending.failed_step.clone(),
            reason: ending
                .reason
                .as_deref()
                .map(|reason| self.steps.redactor.redact(reason)),
        };
        // The minute's check tries it again.
        if let Err(error) = Box::pin(actions::deploy_news::tell(deployment_id, Some(stopped))).await {
            tracing::error!(deployment_id, %error, "could not tell how the deploy ended");
        }
    }

    pub(super) async fn go_on(self, ending: &Ending) {
        let site_id = self.site.id;
        // A push that came meanwhile has its turn.
        actions::server_builds::go_on(site_id).await;

        // Also after a failed one: a PHP version that the app does not accept can be the reason.
        if self.is_rollback {
            let reading = actions::site_protection::read_code(&self.site).await;
            log_failure(site_id, reading, "could not queue the reading of the live release");
        } else {
            let reading = ReadRelease {
                site: self.site.clone(),
                release: self.release,
            };
            log_failure(
                site_id,
                reading.dispatch().await,
                "could not queue the reading of the release",
            );
        }
        if ending.works() {
            let deployment_id = self.deployment.id;
            let noting = NoteDeployChanges { deployment_id }.dispatch().await;
            log_failure(site_id, noting, "could not queue the list of what is new in the deploy");
        }
        if ending.status == DeploymentStatus::Succeeded {
            let fetching = FetchFavicon { site: self.site }.dispatch().await;
            log_failure(site_id, fetching, "could not queue the site favicon");
        }
    }
}

fn log_failure<T>(site_id: u64, result: laravel::Result<T>, what: &str) {
    if let Err(error) = result {
        tracing::warn!(site_id, %error, "{what}");
    }
}
