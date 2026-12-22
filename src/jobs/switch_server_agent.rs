use laravel::container::Inject;
use laravel::model::{create, update};
use laravel::queue::{Queueable, job};
use serde_json::json;

use crate::actions::server_agents;
use crate::models::{ActorType, AuditLog, Server};
use crate::services::remote::Remote;

#[derive(Queueable)]
pub struct SwitchServerAgent {
    pub server: Server,
}

#[job(name = "servers.agent", queue = "maintenance", tries = 1, timeout = 3.hours(), unique_for = 3.hours())]
impl SwitchServerAgent {
    fn unique_id(&self) -> u64 {
        self.server.id
    }

    async fn handle(self, remote: Inject<dyn Remote>) -> laravel::Result<()> {
        let mut server = Server::find_or_fail(self.server.id).await?;
        if !server.can_switch_agent() {
            return Ok(());
        }
        let (result, meta) = match Box::pin(server_agents::enroll(&*remote, &mut server)).await {
            Ok(()) => {
                laravel::db::transaction(async |_| server_agents::finish(&mut server).await).await?;
                ("succeeded", json!({}))
            }
            Err(error) => {
                let reason = error.to_string();
                update!(server {
                    agent_error: Some(reason.as_str()),
                    switching_agent: false
                })
                .await?;
                ("failed", json!({"reason":reason}))
            }
        };
        create!(AuditLog {
            team_id: server.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "server.agent",
            target: &server.name,
            result,
            meta,
        })
        .await?;
        Ok(())
    }
}
