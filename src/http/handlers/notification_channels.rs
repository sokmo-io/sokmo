use laravel::config::Section;
use laravel::inertia;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::Sometimes;
use serde_json::json;

use crate::http::handlers::notification_settings;
use crate::models::{AuditLog, User};
use crate::notifications::{
    Channel, ChannelKind, ChannelPolicy, ChannelSecrets, ChannelSettings, EventType, NotificationSettings,
};

#[laravel::input]
#[validate(authorize(ChannelPolicy::create))]
pub struct NewChannel {
    #[serde(rename = "type")]
    pub kind: ChannelKind,
    #[validate(required, max_length(60))]
    pub name: String,
    #[validate(required, distinct, doesnt_contain([EventType::Test]))]
    pub events: Vec<EventType>,
    #[validate(max_length(500))]
    pub url: Option<String>,
    #[validate(max_length(100))]
    pub bot_token: Option<String>,
    #[validate(max_length(64))]
    pub chat_id: Option<String>,
    #[validate(email, max_length(254))]
    pub email: Option<String>,
}

/// A channel's changes: only the fields the request sends. The type can't change; send the
/// destination fields again to point the channel somewhere else.
#[laravel::input]
#[validate(authorize(ChannelPolicy::update, route))]
pub struct ChannelChanges {
    #[validate(required, max_length(60))]
    pub name: Sometimes<String>,
    #[validate(required, distinct, doesnt_contain([EventType::Test]))]
    pub events: Sometimes<Vec<EventType>>,
    #[validate(max_length(500))]
    pub url: Sometimes<Option<String>>,
    #[validate(max_length(100))]
    pub bot_token: Sometimes<Option<String>>,
    #[validate(max_length(64))]
    pub chat_id: Sometimes<Option<String>>,
    #[validate(email, max_length(254))]
    pub email: Sometimes<Option<String>>,
    /// Give a webhook a new signing secret, shown once like the first.
    pub rotate_secret: Option<bool>,
}

/// Adds a channel. A webhook's signing secret is flashed as `flash.secret` for the next page only.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    settings: Section<NotificationSettings>,
    Valid(input): Valid<NewChannel>,
) -> laravel::Result<Redirect> {
    let destination = ChannelSettings {
        url: input.url,
        bot_token: input.bot_token,
        chat_id: input.chat_id,
        email: input.email,
    };
    let (secrets, target) = destination.into_secrets(input.kind, None, settings.allow_private_urls)?;
    let signing_secret = secrets.signing_secret().map(str::to_owned);

    let channel = create!(Channel {
        team_id: user.current_team_id,
        kind: input.kind,
        name: &input.name,
        target,
        secrets,
        events: input.events,
    })
    .await?;

    AuditLog::user(
        &user,
        "notification_channel.create",
        &channel.name,
        "succeeded",
        Some(json!({ "type": channel.kind })),
    )
    .await?;

    if let Some(secret) = signing_secret {
        inertia::flash("secret", secret)?;
        inertia::flash("success", "Copy the signing secret now. Oyen won't show it again.")?;
    } else {
        inertia::flash("success", format!("Oyen will send alerts to {}.", channel.name))?;
    }

    Ok(redirect!(notification_settings::show))
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut channel: Channel,
    settings: Section<NotificationSettings>,
    Valid(input): Valid<ChannelChanges>,
) -> laravel::Result<Redirect> {
    let name = input.name.present().cloned().unwrap_or_else(|| channel.name.clone());
    let events = input
        .events
        .present()
        .cloned()
        .unwrap_or_else(|| channel.events.0.clone());

    let mut destination = channel.secrets.settings();
    let mut changed = false;
    for (field, sent) in [
        (&mut destination.url, &input.url),
        (&mut destination.bot_token, &input.bot_token),
        (&mut destination.chat_id, &input.chat_id),
        (&mut destination.email, &input.email),
    ] {
        if let Sometimes::Present(value) = sent {
            *field = value.clone();
            changed = true;
        }
    }

    let rotate = input.rotate_secret == Some(true) && channel.kind == ChannelKind::Webhook;
    let keep_secret = if rotate {
        None
    } else {
        channel.secrets.signing_secret().map(str::to_owned)
    };
    let (secrets, target): (ChannelSecrets, String) = if changed || rotate {
        destination.into_secrets(channel.kind, keep_secret, settings.allow_private_urls)?
    } else {
        ((*channel.secrets).clone(), channel.target.clone())
    };
    let new_secret = rotate.then(|| secrets.signing_secret().map(str::to_owned)).flatten();

    update!(channel {
        name,
        events,
        secrets,
        target,
    })
    .await?;

    AuditLog::user(
        &user,
        "notification_channel.update",
        &channel.name,
        "succeeded",
        Some(json!({ "destination_changed": changed, "secret_rotated": rotate })),
    )
    .await?;

    if let Some(secret) = new_secret {
        inertia::flash("secret", secret)?;
        inertia::flash(
            "success",
            "Copy the new signing secret now. The old one stops working at once.",
        )?;
    } else {
        inertia::flash("success", format!("Saved {}.", channel.name))?;
    }

    Ok(redirect!(notification_settings::show))
}

pub async fn destroy(Authenticated(user): Authenticated<User>, channel: Channel) -> laravel::Result<Redirect> {
    user.authorize(ChannelPolicy::delete, &channel).await?;

    let name = channel.name.clone();
    channel.delete().await?;

    AuditLog::user(&user, "notification_channel.delete", &name, "succeeded", None).await?;

    inertia::flash(
        "success",
        format!("Removed {name}. Oyen won't send alerts there anymore."),
    )?;

    Ok(redirect!(notification_settings::show))
}
