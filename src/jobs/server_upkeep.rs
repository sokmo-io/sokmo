use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::{
    agent_updates, database_programs, database_sizes, environments, kept_databases, php_extensions, php_usage,
    protection_sums, security, server_visitors, site_keys, updates,
};
use crate::models::{Server, ServerStatus};
use crate::services::remote::Remote;

/// Keeps one server's sokmo-agent and SSH keys current, apart from the metrics poll because an agent
/// update can take many minutes.
#[derive(Queueable)]
pub struct ServerUpkeep {
    pub server_id: u64,
}

// The agent check can take 18 minutes with SSH grace, and the key writes 15. The lock also covers a 3-hour server setup that runs first;
// this queue runs one job at a time, so a longer wait cannot start two at once either.
#[job(name = "servers.upkeep", queue = "maintenance", tries = 1, timeout = 55.minutes(), unique_for = 4.hours())]
impl ServerUpkeep {
    fn unique_id(&self) -> u64 {
        self.server_id
    }

    async fn handle(self, remote: Inject<dyn Remote>) -> laravel::Result<()> {
        let Some(mut server) = Server::find(self.server_id).await? else {
            return Ok(());
        };
        if server.known_status() != ServerStatus::Ready || server.switch_holds_work() {
            return Ok(());
        }

        let connection = remote.connect(&server).await?;
        let version = Box::pin(agent_updates::keep_current(&connection, &mut server))
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(server_id = server.id, %error, "could not check the sokmo-agent version");
                None
            });
        if let Err(error) = Box::pin(updates::refresh(&connection, &server)).await {
            tracing::warn!(server_id = server.id, %error, "could not read which updates wait");
        }
        if let Err(error) = Box::pin(security::refresh(&connection, &server)).await {
            tracing::warn!(server_id = server.id, %error, "could not look at the security of the server");
        }
        if let Err(error) = Box::pin(php_usage::refresh(&connection, &server)).await {
            tracing::warn!(server_id = server.id, %error, "could not read what PHP used");
        }
        if let Err(error) = Box::pin(protection_sums::refresh(&connection, &server)).await {
            tracing::warn!(server_id = server.id, %error, "could not read what the sites refused");
        }
        if let Err(error) = Box::pin(php_extensions::refresh(&connection, &server)).await {
            tracing::warn!(server_id = server.id, %error, "could not read which PHP extensions there are");
        }
        if let Err(error) = Box::pin(database_programs::refresh(&connection, &server)).await {
            tracing::warn!(server_id = server.id, %error, "could not read what the database programs use");
        }
        if let Err(error) = Box::pin(database_sizes::refresh(&connection, &server)).await {
            tracing::warn!(server_id = server.id, %error, "could not read the sizes of the databases");
        }
        Box::pin(kept_databases::refresh(&server, &*connection.runner))
            .await
            .unwrap_or_else(
                |error| tracing::warn!(server_id = server.id, %error, "could not check the kept databases"),
            );
        if let Err(error) = Box::pin(environments::take_app_keys(&connection, &server)).await {
            tracing::warn!(server_id = server.id, %error, "could not look for app keys");
        }
        if let Err(error) = Box::pin(server_visitors::apply_waiting(&connection, &server)).await {
            tracing::warn!(server_id = server.id, %error, "could not set what visitors without a site get");
        }
        if let Err(error) = Box::pin(site_keys::reconcile(&connection, &mut server, version)).await {
            tracing::warn!(server_id = server.id, %error, "could not bring SSH keys in step");
        }
        Ok(())
    }
}
