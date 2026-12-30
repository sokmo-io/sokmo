//! What has to be so on the server before a deploy may begin.

use sokmo_engine::agent::MIGRATE_LIVE_AGENT;

use super::{OwnCommands, Run, Services};
use crate::actions;
use crate::models::{Runtime, Server, Site};
use crate::services::remote::{Connection, Remote};

impl Run {
    /// The way to the server, once its agent can do what this run asks of it. Otherwise the reason that a person reads.
    pub(super) async fn make_ready(
        &mut self,
        services: &Services<'_>,
        own: &OwnCommands,
    ) -> laravel::Result<Result<Connection, String>> {
        // Without migrations it does no harm to the two databases.
        if !Box::pin(actions::restores::wait_for_switch(&self.site)).await? && !self.is_rollback {
            let held = actions::restores::held_by_switch(&self.site).await?;
            return Ok(Err(held.unwrap_or(actions::deployments::SiteBusy::Switch).to_string()));
        }
        let connection = match services.remote.connect(&self.server).await {
            Ok(connection) => connection,
            Err(error) => return Ok(Err(error.to_string())),
        };
        Ok(self
            .ready_agent(&connection, services.remote, own)
            .await
            .map(|()| connection.of_site(None, &self.site)))
    }

    async fn ready_agent(
        &mut self,
        connection: &Connection,
        remote: &dyn Remote,
        own: &OwnCommands,
    ) -> Result<(), String> {
        let (server, site) = (&mut self.server, &self.site);
        Box::pin(actions::agent_updates::ready_to_deploy(connection, server, site)).await?;
        if self.is_rollback {
            return Ok(());
        }
        if settings_changed(site) && live_release(remote, server, site, self.unknown).await? == Some(self.release.id) {
            Box::pin(actions::agent_updates::ready_to_migrate_live(connection, server)).await?;
        }
        if *own != (None, None) {
            Box::pin(actions::agent_updates::ready_for_commands(connection, server)).await?;
        }
        Ok(())
    }
}

/// The live release of a PHP site has a cached configuration from before the last change of `.env`.
fn settings_changed(site: &Site) -> bool {
    site.runtime == Runtime::Php && matches!(site.environment_status(), Some("saved" | "failed"))
}

/// Asks the server only when the panel does not know it and the agent is too old to migrate any release.
async fn live_release(remote: &dyn Remote, server: &Server, site: &Site, unknown: bool) -> Result<Option<u64>, String> {
    if !unknown || actions::log_sources::has_agent(server, MIGRATE_LIVE_AGENT) {
        return Ok(site.current_release_id);
    }
    match Box::pin(actions::releases::live(remote, site)).await {
        Ok(Some(live)) => Ok(live.release_id),
        _ => Err(
            "Sokmo could not read which build is live, and the settings changed since. Try again in a minute."
                .to_owned(),
        ),
    }
}
