use laravel::container::Inject;
use laravel::db;
use laravel::model::create;
use laravel::queue::{Queueable, job};
use serde_json::json;
use sokmo_engine::agent::DatabaseIdentity;

use crate::actions::{databases, open_logins};
use crate::models::{ActorType, AuditLog, OpenDatabaseLogin, Server};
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
    /// The `OpenDatabaseLogin`, which has the next try. Missing in a job from before there were any: that
    /// one tries again by itself, and gets one when it gives up.
    #[serde(default)]
    pub login: Option<u64>,
    /// Which try this is. The row can be further when the queue is busy.
    #[serde(default)]
    pub attempt: i32,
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
        let Some(id) = self.login else {
            self.close(&*remote, &server).await?;
            return self.record("succeeded").await;
        };
        if !server.known() || OpenDatabaseLogin::find(id).await?.is_none() {
            return Ok(());
        }
        if let Err(error) = self.close(&*remote, &server).await {
            tracing::warn!(server_id = server.id, %error, "could not close a database login");
            if self.attempt == open_logins::TOLD_AFTER {
                self.record("failed").await?;
            }
            return Ok(());
        }
        db::transaction(async |_| {
            let closed = OpenDatabaseLogin::query()
                .filter(OpenDatabaseLogin::id.eq(id))
                .delete()
                .await?;
            if closed > 0 {
                self.record("succeeded").await?;
            }
            Ok(())
        })
        .await
    }

    pub async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        if self.login.is_some() {
            return Ok(());
        }
        db::transaction(async |_| {
            if open_logins::take_over(&self).await? {
                self.record("failed").await?;
            }
            Ok(())
        })
        .await
    }
}

impl RevokeDatabaseAccess {
    async fn close(&self, remote: &dyn Remote, server: &Server) -> laravel::Result<()> {
        let connection = remote.connect(server).await?;
        databases::revoke(&connection, self.database.clone()).await
    }

    async fn record(&self, result: &str) -> laravel::Result<()> {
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
