use laravel::config::Section;
use laravel::db;
use laravel::inertia;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Time;
use laravel::validation::Sometimes;
use serde_json::json;

use crate::http::handlers::notification_settings;
use crate::models::{AuditLog, User};
use crate::notifications::{
    Channel, ChannelKind, ChannelPolicy, ChannelRules, ChannelSecrets, ChannelSettings, EventType, MinSeverity,
    NotificationSettings,
};
use crate::support::mail::mail_is_set_up;

#[laravel::input]
#[validate(authorize(ChannelPolicy::create))]
pub struct NewChannel {
    #[serde(rename = "type")]
    pub kind: ChannelKind,
    #[validate(required, max_length(60))]
    pub name: String,
    /// May be empty for a channel that only gets the daily summary or steps in when nobody reacts.
    #[serde(default)]
    #[validate(distinct, doesnt_contain([EventType::Test, EventType::StillDown, EventType::DailyDigest, EventType::QuietHours]))]
    pub events: Vec<EventType>,
    #[validate(max_length(500))]
    pub url: Option<String>,
    #[validate(max_length(100))]
    pub bot_token: Option<String>,
    #[validate(max_length(64))]
    pub chat_id: Option<String>,
    #[validate(email, max_length(254))]
    pub email: Option<String>,
    pub min_severity: Option<MinSeverity>,
    #[validate(timezone, max_length(64))]
    pub time_zone: Option<String>,
    #[validate(date_format("%H:%M"))]
    pub quiet_from: Option<String>,
    #[validate(date_format("%H:%M"))]
    pub quiet_until: Option<String>,
    pub quiet_holds_down: Option<bool>,
    #[validate(date_format("%H:%M"))]
    pub digest_at: Option<String>,
    #[validate(min_value(5), max_value(1440))]
    pub escalate_after: Option<i16>,
}

/// A channel's changes: only the fields the request sends. The type can't change; send the
/// destination fields again to point the channel somewhere else.
#[laravel::input]
#[validate(authorize(ChannelPolicy::update, route))]
pub struct ChannelChanges {
    #[validate(required, max_length(60))]
    pub name: Sometimes<String>,
    #[validate(distinct, doesnt_contain([EventType::Test, EventType::StillDown, EventType::DailyDigest, EventType::QuietHours]))]
    pub events: Sometimes<Vec<EventType>>,
    #[validate(max_length(500))]
    pub url: Sometimes<Option<String>>,
    #[validate(max_length(100))]
    pub bot_token: Sometimes<Option<String>>,
    #[validate(max_length(64))]
    pub chat_id: Sometimes<Option<String>>,
    #[validate(email, max_length(254))]
    pub email: Sometimes<Option<String>>,
    pub min_severity: Sometimes<MinSeverity>,
    #[validate(required, timezone, max_length(64))]
    pub time_zone: Sometimes<String>,
    #[validate(date_format("%H:%M"))]
    pub quiet_from: Sometimes<Option<String>>,
    #[validate(date_format("%H:%M"))]
    pub quiet_until: Sometimes<Option<String>>,
    pub quiet_holds_down: Sometimes<bool>,
    #[validate(date_format("%H:%M"))]
    pub digest_at: Sometimes<Option<String>>,
    #[validate(min_value(5), max_value(1440))]
    pub escalate_after: Sometimes<Option<i16>>,
    /// Give a webhook a new signing secret, shown once like the first.
    pub rotate_secret: Option<bool>,
}

/// A time the rules already accepted.
fn time(value: Option<&String>) -> laravel::Result<Option<Time>> {
    Ok(value.map(|value| Time::strptime("%H:%M", value)).transpose()?)
}

/// Adds a channel. A webhook's signing secret is flashed as `flash.secret` for the next page only.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    settings: Section<NotificationSettings>,
    Valid(input): Valid<NewChannel>,
) -> laravel::Result<Redirect> {
    let rules = ChannelRules {
        min_severity: input.min_severity.unwrap_or_default(),
        time_zone: input.time_zone.unwrap_or_else(|| "UTC".to_owned()),
        quiet_from: time(input.quiet_from.as_ref())?,
        quiet_until: time(input.quiet_until.as_ref())?,
        quiet_holds_down: input.quiet_holds_down.unwrap_or(false),
        digest_at: time(input.digest_at.as_ref())?,
        escalate_after: input.escalate_after,
    };
    rules.check(&input.events)?;
    let destination = ChannelSettings {
        url: input.url,
        bot_token: input.bot_token,
        chat_id: input.chat_id,
        email: input.email,
    };
    let (secrets, target) = destination.into_secrets(input.kind, None, settings.allow_private_urls)?;
    let signing_secret = secrets.signing_secret().map(str::to_owned);

    let channel = db::transaction(async |_| {
        let channel = create!(Channel {
            team_id: user.current_team_id,
            kind: input.kind,
            name: &input.name,
            target,
            secrets,
            events: input.events,
            next_digest_at: rules.next_digest(&laravel::now())?,
            min_severity: rules.min_severity,
            time_zone: rules.time_zone,
            quiet_from: rules.quiet_from,
            quiet_until: rules.quiet_until,
            quiet_holds_down: rules.quiet_holds_down,
            digest_at: rules.digest_at,
            escalate_after: rules.escalate_after,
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
        Ok(channel)
    })
    .await?;

    if let Some(secret) = signing_secret {
        inertia::flash("secret", secret)?;
        inertia::flash("success", "Copy the signing secret now. It won't be shown again.")?;
    } else if channel.kind == ChannelKind::Email && !mail_is_set_up() {
        inertia::flash(
            "success",
            format!(
                "Saved {}. It gets nothing until this panel has a mail server.",
                channel.name
            ),
        )?;
    } else {
        inertia::flash("success", format!("Alerts will go to {}.", channel.name))?;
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
        .unwrap_or_else(|| channel.events.to_vec());

    let before = ChannelRules::of(&channel);
    let mut rules = before.clone();
    if let Sometimes::Present(value) = input.min_severity {
        rules.min_severity = value;
    }
    if let Sometimes::Present(value) = &input.time_zone {
        rules.time_zone.clone_from(value);
    }
    if let Sometimes::Present(value) = &input.quiet_from {
        rules.quiet_from = time(value.as_ref())?;
    }
    if let Sometimes::Present(value) = &input.quiet_until {
        rules.quiet_until = time(value.as_ref())?;
    }
    if let Sometimes::Present(value) = input.quiet_holds_down {
        rules.quiet_holds_down = value;
    }
    if let Sometimes::Present(value) = &input.digest_at {
        rules.digest_at = time(value.as_ref())?;
    }
    if let Sometimes::Present(value) = input.escalate_after {
        rules.escalate_after = value;
    }
    rules.check(&events)?;
    // A summary that is due stays due when something else about the channel changes.
    let same_digest = rules.digest_at == before.digest_at && rules.time_zone == before.time_zone;
    let next_digest_at = if same_digest {
        channel.next_digest_at
    } else {
        rules.next_digest(&laravel::now())?
    };
    // Switched on again, it looks back one day, not to the last summary of long ago.
    let last_digest_at: Option<Timestamp> = channel.last_digest_at.filter(|_| before.digest_at.is_some());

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
        events: channel.events.with(events),
        secrets,
        target,
        next_digest_at,
        last_digest_at,
        min_severity: rules.min_severity,
        time_zone: rules.time_zone,
        quiet_from: rules.quiet_from,
        quiet_until: rules.quiet_until,
        quiet_holds_down: rules.quiet_holds_down,
        digest_at: rules.digest_at,
        escalate_after: rules.escalate_after,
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

    inertia::flash("success", format!("Removed {name}. Alerts won't go there anymore."))?;

    Ok(redirect!(notification_settings::show))
}
