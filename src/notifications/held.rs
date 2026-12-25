//! Letting go of the messages that waited for the end of a channel's quiet hours.

use laravel::db;
use laravel::model::update;
use laravel::time::Timestamp;

use crate::notifications::{
    Channel, DeliverNotification, Delivery, DeliveryStatus, EventType, Message, Severity, deliver, panel_url, truncate,
};

/// How many titles one message lists. The page shows them all.
const LISTED: usize = 20;

/// Runs every minute. A message leaves when the channel's settings of this moment no longer hold it,
/// so turning quiet hours off frees it at once.
pub async fn release_held() -> laravel::Result<()> {
    let channels = db::query!("SELECT DISTINCT channel_id FROM notification_deliveries WHERE status = 'held'")
        .select_as::<i64>()
        .await?;
    for id in channels.into_iter().filter_map(|id| u64::try_from(id).ok()) {
        if let Err(error) = Box::pin(release(id)).await {
            tracing::error!(%error, channel.id = id, "could not release held notifications");
        }
    }
    Ok(())
}

async fn release(channel_id: u64) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    db::transaction(async |_| {
        // Whoever holds the channel's row sends; a second worker finds nothing left.
        let Some(channel) = Channel::query()
            .filter(Channel::id.eq(channel_id))
            .lock_for_update()
            .skip_locked()
            .first()
            .await?
        else {
            return Ok(());
        };
        let mut free = Delivery::query()
            .filter(Delivery::channel_id.eq(channel_id) & Delivery::status.eq(DeliveryStatus::Held))
            .order_by(Delivery::id)
            .get()
            .await?;
        free.retain(|delivery| !channel.holds(delivery.event, now));

        if free.len() > 1 {
            let ids: Vec<u64> = free.iter().map(|delivery| delivery.id).collect();
            update!(Delivery::query().filter(Delivery::id.is_in(ids)) {
                status: DeliveryStatus::Grouped,
            })
            .await?;
            deliver(&channel, EventType::QuietHours, &together(&channel, &free)).await?;
        } else if let Some(mut delivery) = free.pop() {
            update!(delivery {
                status: DeliveryStatus::Pending,
            })
            .await?;
            let job = DeliverNotification { delivery };
            db::after_commit(async move || job.enqueue().await).await?;
        }
        Ok(())
    })
    .await
}

/// One message for all that waited, oldest first, with the channel's local times.
fn together(channel: &Channel, held: &[Delivery]) -> Message {
    let zone = channel.zone();
    let at = |time: Timestamp| time.to_zoned_datetime(zone.clone()).strftime("%H:%M").to_string();
    let mut lines: Vec<String> = held
        .iter()
        .take(LISTED)
        .map(|delivery| format!("{} {}", at(delivery.created_at), truncate(&delivery.title, 120)))
        .collect();
    if held.len() > LISTED {
        lines.push(format!("and {} more", held.len() - LISTED));
    }
    let severity = held
        .iter()
        .map(|delivery| delivery.message.severity)
        .max_by_key(|severity| match severity {
            Severity::Info => 0,
            Severity::Success => 1,
            Severity::Warning => 2,
            Severity::Danger => 3,
        })
        .unwrap_or(Severity::Info);

    Message {
        title: format!("{} messages from your quiet hours", held.len()),
        text: lines.join("\n"),
        severity,
        url: Some(panel_url("/notifications")),
        facts: Vec::new(),
        picture: None,
    }
}
