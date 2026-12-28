use laravel::container::Inject;
use laravel::model::{create, update};
use laravel::queue::{Queueable, job};
use serde_json::json;

use crate::actions::server_agents;
use crate::models::{ActorType, AuditLog, Server};
use crate::services::remote::Remote;
use crate::support::writes::once;

#[derive(Queueable)]
pub struct SwitchServerAgent {
    pub server: Server,
    #[serde(default)]
    pub maintenance_id: Option<laravel::str::Uuid>,
}

impl SwitchServerAgent {
    pub fn new(server: Server) -> Self {
        Self {
            maintenance_id: server.maintenance_id,
            server,
        }
    }
}

#[job(name = "servers.agent", queue = "maintenance", tries = 1, timeout = 3.hours())]
impl SwitchServerAgent {
    async fn handle(self, remote: Inject<dyn Remote>) -> laravel::Result<()> {
        let Some(mut server) = laravel::db::transaction(async |_| {
            let mut server = Server::query().lock_for_update().find_or_fail(self.server.id).await?;
            if !server.switching_agent
                || !server.can_switch_agent()
                || server.maintenance_claimed
                || server.maintenance_id != self.maintenance_id
            {
                return Ok(None);
            }
            update!(server {
                maintenance_claimed: true,
                agent_switch_started_at: laravel::now(),
            })
            .await?;
            Ok(Some(server))
        })
        .await?
        else {
            return Ok(());
        };

        let (result, meta) = match Box::pin(server_agents::enroll(&*remote, &mut server)).await {
            Ok(()) => {
                laravel::db::transaction(async |_| server_agents::finish(&mut server).await).await?;
                ("succeeded", json!({ "server_id": server.id }))
            }
            Err(error) => {
                let reason = error.to_string();
                update!(server {
                    agent_error: Some(reason.as_str()),
                    switching_agent: false,
                    agent_switch_started_at: None::<laravel::time::Timestamp>,
                    maintenance_id: None::<laravel::str::Uuid>,
                    maintenance_claimed: false,
                })
                .await?;
                ("failed", json!({ "server_id": server.id, "reason": reason }))
            }
        };
        once(create!(AuditLog {
            team_id: server.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "server.agent",
            target: &server.name,
            result,
            meta,
        }))
        .await?;
        Ok(())
    }
}
