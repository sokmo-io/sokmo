//! Settings → Notifications: where Sokmo sends alerts, what each channel hears about, and how the
//! latest deliveries went.

use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::models::User;
use crate::notifications::{Channel, ChannelKind, ChannelPolicy, Delivery, DeliveryStatus, EventType};

/// How many recent deliveries the page lists.
const RECENT_DELIVERIES: u64 = 25;

#[derive(Serialize)]
struct ChannelRow {
    id: u64,
    #[serde(rename = "type")]
    kind: ChannelKind,
    name: String,
    /// A hint such as the webhook's host or the email address; never a token or a full URL.
    target: String,
    events: Vec<EventType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_delivery: Option<LastDelivery>,
    created_at: Timestamp,
}

#[derive(Serialize)]
struct LastDelivery {
    id: u64,
    event: EventType,
    status: DeliveryStatus,
    attempts: i16,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    created_at: Timestamp,
}

#[derive(Serialize)]
struct DeliveryRow {
    id: u64,
    channel_id: u64,
    channel_name: String,
    channel_type: ChannelKind,
    event: EventType,
    title: String,
    status: DeliveryStatus,
    attempts: i16,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sent_at: Option<Timestamp>,
    created_at: Timestamp,
}

#[derive(Serialize)]
struct EventTypeOption {
    value: EventType,
    label: &'static str,
    description: &'static str,
    /// Whether a new channel starts subscribed to it.
    default: bool,
}

#[derive(Serialize)]
struct ChannelTypeOption {
    value: ChannelKind,
    label: &'static str,
    /// The form fields a channel of this type needs.
    fields: &'static [&'static str],
}

pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    user.authorize(ChannelPolicy::view_any, ()).await?;
    let team_id = user.current_team_id;

    let channels = Channel::query()
        .filter(Channel::team_id.eq(team_id))
        .with(Channel::latest_delivery)
        .order_by(Channel::id)
        .get()
        .await?;
    let deliveries = Delivery::query()
        .filter(Delivery::team_id.eq(team_id))
        .order_by(Delivery::id.desc())
        .limit(RECENT_DELIVERIES)
        .get()
        .await?;

    let deliveries: Vec<DeliveryRow> = deliveries
        .into_iter()
        .filter_map(|delivery| {
            let channel = channels.iter().find(|channel| channel.id == delivery.channel_id)?;
            Some(DeliveryRow {
                id: delivery.id,
                channel_id: channel.id,
                channel_name: channel.name.clone(),
                channel_type: channel.kind,
                event: delivery.event,
                title: delivery.title,
                status: delivery.status,
                attempts: delivery.attempts,
                response_code: delivery.response_code,
                error: delivery.error,
                sent_at: delivery.sent_at,
                created_at: delivery.created_at,
            })
        })
        .collect();
    let channels: Vec<ChannelRow> = channels
        .into_iter()
        .map(|channel| ChannelRow {
            last_delivery: channel.latest_delivery.as_ref().map(|delivery| LastDelivery {
                id: delivery.id,
                event: delivery.event,
                status: delivery.status,
                attempts: delivery.attempts,
                response_code: delivery.response_code,
                error: delivery.error.clone(),
                created_at: delivery.created_at,
            }),
            id: channel.id,
            kind: channel.kind,
            name: channel.name,
            target: channel.target,
            events: channel.events.0,
            created_at: channel.created_at,
        })
        .collect();
    let event_types: Vec<EventTypeOption> = EventType::SUBSCRIBABLE
        .into_iter()
        .map(|event| EventTypeOption {
            value: event,
            label: event.label(),
            description: event.description(),
            default: event.is_default(),
        })
        .collect();
    let channel_types: Vec<ChannelTypeOption> = ChannelKind::ALL
        .into_iter()
        .map(|kind| ChannelTypeOption {
            value: kind,
            label: kind.label(),
            fields: kind.fields(),
        })
        .collect();
    let can_manage = user.can(ChannelPolicy::create, ()).await?;

    head::merge(Head::new().title("Notifications"));

    Ok(inertia::render(
        "Settings/Notifications",
        props! { channels, event_types, channel_types, deliveries, can_manage },
    ))
}
