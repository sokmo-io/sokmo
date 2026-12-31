use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::security;
use crate::models::{Server, ServerStatus};
use crate::services::remote::Remote;

/// Looks at the security of one server now, because a person asked.
#[derive(Queueable)]
pub struct LookAtSecurity {
    pub server_id: u64,
}

#[job(name = "servers.look-at-security", queue = "high", tries = 1, timeout = 3.minutes(), unique_for = 4.minutes())]
impl LookAtSecurity {
    fn unique_id(&self) -> u64 {
        self.server_id
    }

    async fn handle(self, remote: Inject<dyn Remote>) -> laravel::Result<()> {
        let Some(server) = Server::find(self.server_id).await? else {
            return Ok(());
        };
        if server.known_status() != ServerStatus::Ready || !security::supported(&server) {
            return Ok(());
        }
        let connection = match remote.connect(&server).await {
            Ok(connection) => connection,
            Err(error) => {
                security::note_silence(&server).await?;
                return Err(error);
            }
        };
        Box::pin(security::look(&connection, &server, true)).await
    }
}
