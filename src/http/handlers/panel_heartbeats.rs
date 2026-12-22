//! Where the panel sends its sign of life. Only the panel's owner decides that.

use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::actions::panel_updates;
use crate::http::handlers::notification_settings;
use crate::models::{AuditLog, User};
use crate::notifications::{NotificationSettings, PanelHeartbeat, heartbeat_url, send_heartbeat};

#[laravel::input]
#[validate(authenticated)]
pub struct HeartbeatTarget {
    #[validate(required, max_length(500))]
    url: String,
}

/// Saves the address and calls it once, so the owner sees at once whether it works.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    settings: Section<NotificationSettings>,
    Valid(input): Valid<HeartbeatTarget>,
) -> laravel::Result<Redirect> {
    panel_updates::authorize(&user).await?;
    let url = heartbeat_url(&input.url, &settings)?;
    let host = url.host_str().unwrap_or_default().to_owned();
    PanelHeartbeat::point_at(Some(url)).await?;
    AuditLog::user(&user, "panel.heartbeat.set", &host, "succeeded", None).await?;

    send_heartbeat().await?;
    match PanelHeartbeat::current().await?.last_error {
        None => inertia::flash(
            "success",
            format!("{host} answered. Sokmo calls it every minute from now on."),
        )?,
        Some(reason) => inertia::flash("error", format!("Saved, but the first call failed: {reason}"))?,
    }
    Ok(redirect!(notification_settings::show))
}

pub async fn destroy(Authenticated(user): Authenticated<User>) -> laravel::Result<Redirect> {
    panel_updates::authorize(&user).await?;
    let host = PanelHeartbeat::current().await?.host;
    PanelHeartbeat::point_at(None).await?;
    if let Some(host) = host {
        AuditLog::user(&user, "panel.heartbeat.remove", &host, "succeeded", None).await?;
    }
    inertia::flash("success", "Sokmo sends no sign of life anymore.")?;
    Ok(redirect!(notification_settings::show))
}
