use laravel::inertia;
use laravel::prelude::*;

use crate::http::handlers::notification_settings;
use crate::models::{AuditLog, User};
use crate::notifications::{self, Channel, ChannelPolicy, EventType};

/// Queues a test message to the channel. How it went shows in the page's deliveries.
pub async fn store(Authenticated(user): Authenticated<User>, channel: Channel) -> laravel::Result<Redirect> {
    user.authorize(ChannelPolicy::update, &channel).await?;

    let message = notifications::test_message(&channel.name);
    notifications::deliver(&channel, EventType::Test, &message).await?;

    AuditLog::user(&user, "notification_channel.test", &channel.name, "succeeded", None).await?;

    inertia::flash("success", format!("Oyen sent a test message to {}.", channel.name))?;

    Ok(redirect!(notification_settings::show))
}
