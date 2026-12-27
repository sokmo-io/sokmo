use laravel::inertia;
use laravel::prelude::*;

use crate::http::handlers::notification_settings;
use crate::models::{AuditLog, User};
use crate::notifications::{self, Channel, ChannelKind, ChannelPolicy, EventType};
use crate::support::mail::mail_is_set_up;

/// Queues a test message to the channel. How it went shows in the page's deliveries.
pub async fn store(Authenticated(user): Authenticated<User>, channel: Channel) -> laravel::Result<Redirect> {
    user.authorize(ChannelPolicy::update, &channel).await?;

    let message = notifications::test_message(&channel.name);
    let delivery = notifications::deliver(&channel, EventType::Test, &message).await?;

    AuditLog::user(&user, "notification_channel.test", &channel.name, "succeeded", None).await?;

    // The page follows this one, whatever else goes out meanwhile.
    inertia::flash("test_delivery", delivery.id)?;
    if channel.kind == ChannelKind::Email && !mail_is_set_up() {
        inertia::flash(
            "error",
            format!("Nothing was sent to {}. This panel has no mail server.", channel.name),
        )?;
    } else {
        inertia::flash("success", format!("A test message to {} is on its way.", channel.name))?;
    }

    Ok(redirect!(notification_settings::show))
}
