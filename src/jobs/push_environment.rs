use laravel::container::Inject;
use laravel::model::create;
use laravel::queue::{Queueable, job};
use serde_json::json;

use crate::actions::environments;
use crate::models::{ActorType, AuditLog, Server, SetupStatus, Site};
use crate::services::remote::Remote;
use crate::support::redact::Redactor;

/// Writes the site's `.env` from the panel to `shared/.env` on its server. The app reads it at its
/// next restart.
#[derive(Queueable)]
pub struct PushEnvironment {
    pub site: Site,
}

#[job(name = "sites.push_environment", tries = 3, backoff = [10.seconds(), 60.seconds()], timeout = 2.minutes())]
impl PushEnvironment {
    async fn handle(self, remote: Inject<dyn Remote>) -> laravel::Result<()> {
        let mut site = self.site;
        // A site that is not set up yet gets its `.env` from the setup.
        if site.setup_status != SetupStatus::Ok {
            return Ok(());
        }

        let server = Server::find_or_fail(site.server_id).await?;
        let pushed = match remote.connect(&server).await {
            Ok(connection) => environments::push(&connection, &mut site).await,
            Err(error) => Err(error),
        };

        let (result, meta) = match &pushed {
            Ok(()) => ("succeeded", json!({})),
            Err(error) => (
                "failed",
                json!({ "reason": Redactor::for_site(&site).redact(&error.to_string()) }),
            ),
        };
        create!(AuditLog {
            team_id: site.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "environment.push",
            target: &site.domain,
            result,
            meta,
        })
        .await?;

        pushed
    }
}
