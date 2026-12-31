use laravel::config::Section;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::config::sokmo::Sokmo;
use crate::http::handlers::servers;
use crate::models::{AuditLog, MetricLimits, Server, ServerPolicy, User};

#[laravel::input]
#[validate(authorize(ServerPolicy::provision, route))]
pub struct Limits {
    #[validate(max_value(100))]
    cpu: u8,
    #[validate(max_value(100))]
    memory: u8,
    #[validate(max_value(100))]
    disk: u8,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    server: Server,
    config: Section<Sokmo>,
    Valid(input): Valid<Limits>,
) -> laravel::Result<Redirect> {
    // An alert clears 5 points below its limit, so a tiny limit could never clear.
    let tiny = |limit: u8| (1..10).contains(&limit);
    let range = "Use 10 to 100, or 0 to turn the alert off.";
    if tiny(input.cpu) {
        invalid!(cpu => range);
    }
    if tiny(input.memory) {
        invalid!(memory => range);
    }
    if tiny(input.disk) {
        invalid!(disk => range);
    }

    let limits = MetricLimits {
        cpu: input.cpu,
        memory: input.memory,
        disk: input.disk,
    };
    laravel::db::transaction(async |_| {
        let mut current = Server::query().lock_for_update().find_or_fail(server.id).await?;
        if !current.known() {
            invalid!(server => Server::UNKNOWN);
        }
        let mut alerts = current.metric_alerts;
        alerts.configure(limits, config.disk_alert_percent, laravel::now().timestamp());
        update!(current { metric_alerts: alerts }).await?;
        AuditLog::on_server(
            &user,
            &current,
            "server.update",
            "succeeded",
            Some(serde_json::json!({ "metric_limits": limits })),
        )
        .await?;
        Ok(())
    })
    .await?;

    inertia::flash("success", "Alert limits saved.")?;
    Ok(redirect!(servers::show, &server, "settings"))
}
