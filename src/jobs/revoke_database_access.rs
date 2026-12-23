use laravel::container::Inject;
use laravel::model::create;
use laravel::queue::{Queueable, job};
use serde_json::json;
use sokmo_engine::agent::DatabaseIdentity;

use crate::actions::databases;
use crate::models::{ActorType, AuditLog, Server};
use crate::services::remote::Remote;
use crate::support::writes::once;

/// Closes a removed site's access on its database server. The site's row is already gone, so the
/// job carries what it needs. The database itself stays.
#[derive(Clone, Queueable)]
pub struct RevokeDatabaseAccess {
    pub team_id: u64,
    pub server_id: u64,
    pub server: String,
    pub domain: String,
    pub database: DatabaseIdentity,
}

#[job(name = "databases.revoke", queue = "high", tries = 5, backoff = [30.seconds(), 2.minutes(), 10.minutes()], timeout = 3.minutes())]
impl RevokeDatabaseAccess {
    async fn handle(self, remote: Inject<dyn Remote>) -> laravel::Result<()> {
        let Some(server) = Server::query()
            .filter(Server::id.eq(self.server_id) & Server::team_id.eq(self.team_id))
            .first()
            .await?
        else {
            return Ok(());
        };
        let connection = remote.connect(&server).await?;
        databases::revoke(&connection, self.database.clone(), false).await?;
        self.record("succeeded").await
    }

    pub async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        self.record("failed").await
    }
}

impl RevokeDatabaseAccess {
    pub(crate) async fn record(&self, result: &str) -> laravel::Result<()> {
        once(create!(AuditLog {
            team_id: self.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "database.revoke",
            target: &self.domain,
            result,
            meta: json!({"server": self.server, "database": self.database.name}),
        }))
        .await?;
        Ok(())
    }
}
