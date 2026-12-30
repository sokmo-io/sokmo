//! A version check can fail even though SSH works. Only a readable version ends the warning.

use laravel::db;
use laravel::model::update;
use laravel::time::{Dates, ToSpan};

use crate::models::Server;
use crate::notifications::{agent_recovered, agent_silent, notify};

use super::agent_updates::update_lock;

pub(super) async fn missed(server: &mut Server) -> laravel::Result<()> {
    let Some(at) = server.reached_at else {
        return Ok(());
    };
    let now = laravel::now().timestamp();
    if at < now.minus(10.minutes()) {
        return Ok(());
    }
    db::transaction(async |_| {
        let Some(mut current) = Server::query().lock_for_update().find(server.id).await? else {
            return Ok(());
        };
        if !current.checks_agent()
            || current.reached_at != Some(at)
            || current.metric_alerts.agent.is_some_and(|run| run.last >= at)
            || current.metric_alerts.agent_silent()
            || current.agent_update_tried_at != server.agent_update_tried_at
            || update_lock(current.id)?.is_locked().await?
        {
            return Ok(());
        }
        let mut alerts = current.metric_alerts;
        let tell = alerts.missed_agent(now);
        update!(current { metric_alerts: alerts }).await?;
        if tell {
            Box::pin(notify(agent_silent(&current))).await?;
        }
        server.metric_alerts = alerts;
        Ok(())
    })
    .await
}

pub(super) async fn answered(server: &Server) {
    if server.metric_alerts.agent.is_some()
        && let Err(error) = Box::pin(clear(server.id)).await
    {
        tracing::warn!(server_id = server.id, %error, "could not record the agent's reply");
    }
}

async fn clear(id: u64) -> laravel::Result<()> {
    db::transaction(async |_| {
        let Some(mut server) = Server::query().lock_for_update().find(id).await? else {
            return Ok(());
        };
        if !server.checks_agent() || server.metric_alerts.agent.is_none() {
            return Ok(());
        }
        let mut alerts = server.metric_alerts;
        let tell = alerts.heard_agent();
        update!(server { metric_alerts: alerts }).await?;
        if tell {
            Box::pin(notify(agent_recovered(&server))).await?;
        }
        Ok(())
    })
    .await
}
