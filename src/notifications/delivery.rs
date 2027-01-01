use laravel::config::Section;
use laravel::db::{self, Json};
use laravel::model::{BelongsTo, model, update};
use laravel::prelude::*;
use laravel::queue::{Attempt, Queueable, job};
use laravel::time::{Span, Timestamp};
use serde::{Deserialize, Serialize};

use crate::notifications::{Channel, EventName, Message, NotificationSettings, transport};
use crate::support::writes::once;

/// How many times a delivery is tried before it counts as failed.
pub const MAX_ATTEMPTS: u32 = 5;

/// How many deliveries each channel keeps; older ones are pruned as new ones finish.
const KEPT_PER_CHANNEL: u64 = 100;

/// A message that waits longer than this for its first attempt is queued again.
const UNQUEUED_AFTER_MINUTES: i64 = 10;

/// A message on which nothing happened for so long has lost its job. The last wait for a retry is 30
/// minutes, so only a queue that stood still for weeks could still bring it.
const LOST_AFTER_DAYS: i64 = 30;

/// One message on its way to one channel, with how its latest attempt went.
#[model(table = "notification_deliveries")]
pub struct Delivery {
    pub id: u64,
    pub team_id: u64,
    pub channel_id: u64,
    pub event: EventName,
    pub title: String,
    pub message: Json<Message>,
    #[default]
    pub status: DeliveryStatus,
    #[default]
    pub attempts: i16,
    pub response_code: Option<i32>,
    pub error: Option<String>,
    pub sent_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub channel: BelongsTo<Channel>,
}

impl Delivery {
    pub(super) fn held_by(&self, channel: &Channel, now: Timestamp) -> bool {
        // An older panel cannot tell whether a new alert can safely wait.
        self.event.known().is_some_and(|event| channel.holds(event, now))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryStatus {
    #[default]
    Pending,
    Sent,
    /// The last attempt failed and another one is queued.
    Retrying,
    Failed,
    /// Waits for the end of the channel's quiet hours.
    Held,
    /// Waited, and became one line of a message that lists them all. That message says how it went.
    Grouped,
    #[serde(other)]
    Unknown,
}

/// The wait before attempt `attempt + 1`: 30 seconds, 2 minutes, 10 minutes, then 30 minutes.
pub fn backoff(attempt: u32) -> Span {
    match attempt {
        0 | 1 => 30.seconds(),
        2 => 2.minutes(),
        3 => 10.minutes(),
        _ => 30.minutes(),
    }
}

/// Sends one delivery. A failed attempt that may work later releases the job with [`backoff`]
/// instead of returning an error, so the attempt is logged on the delivery and a sync queue never
/// turns a channel's outage into an error for the code that sent the notice.
#[derive(Queueable)]
pub struct DeliverNotification {
    pub delivery: Delivery,
}

#[job(name = "notifications.deliver", tries = 5, timeout = 1.minutes())]
impl DeliverNotification {
    async fn handle(self, attempt: &Attempt, settings: Section<NotificationSettings>) -> laravel::Result<()> {
        let mut delivery = self.delivery;
        if !matches!(delivery.status, DeliveryStatus::Pending | DeliveryStatus::Retrying) {
            return Ok(());
        }
        // A message to a channel that only a newer panel knows stays as it is.
        let Some(channel) = Channel::known().find(delivery.channel_id).await? else {
            return Ok(());
        };
        let unreachable = transport::unreachable(&channel);
        // Asked here, not when the message is written, so a late job or a retry respects it too.
        if unreachable.is_none() && delivery.held_by(&channel, laravel::now().timestamp()) {
            update!(delivery {
                status: DeliveryStatus::Held,
                attempts: 0,
                response_code: None::<i32>,
                error: None::<String>,
            })
            .await?;
            return Ok(());
        }

        let number = attempt.number();
        let attempts = i16::try_from(number).unwrap_or(i16::MAX);
        // The queue can hold the same message twice. In a transaction, so a lost answer is an error
        // and the next attempt sends it.
        let claimed = once(update!(Delivery::query()
            .filter(Delivery::id.eq(delivery.id) & Delivery::attempts.lt(attempts))
            .filter(Delivery::status.is_in([DeliveryStatus::Pending, DeliveryStatus::Retrying])) {
            attempts,
        }))
        .await?;
        if claimed == 0 {
            return Ok(());
        }

        let outcome = match unreachable {
            Some(failure) => Err(failure),
            None => transport::send(&channel, &delivery, &settings).await,
        };
        match outcome {
            Ok(response_code) => {
                update!(delivery {
                    status: DeliveryStatus::Sent,
                    attempts,
                    response_code: response_code.map(i32::from),
                    error: None::<String>,
                    sent_at: laravel::now(),
                })
                .await?;
                prune(channel.id).await?;
            }
            Err(failure) => {
                let retry = failure.retryable && number < MAX_ATTEMPTS;
                update!(delivery {
                    status: if retry {
                        DeliveryStatus::Retrying
                    } else {
                        DeliveryStatus::Failed
                    },
                    attempts,
                    response_code: failure.status.map(i32::from),
                    error: Some(failure.message),
                })
                .await?;

                if retry {
                    attempt.release(backoff(number));
                } else {
                    tracing::warn!(
                        delivery.id = delivery.id,
                        channel.id = channel.id,
                        "notification delivery failed"
                    );
                    prune(channel.id).await?;
                }
            }
        }

        Ok(())
    }
}

impl DeliverNotification {
    // A failed push after commit cannot roll back the incident. Retry only this delivery.
    pub(super) async fn enqueue(self) -> laravel::Result<()> {
        let id = self.delivery.id;
        if let Err(error) = self.dispatch().await {
            tracing::error!(delivery_id = id, %error, "could not queue notification");
            update!(Delivery::query().filter(Delivery::id.eq(id) & Delivery::status.eq(DeliveryStatus::Pending)) {
                status: DeliveryStatus::Retrying,
            })
            .await?;
        }
        Ok(())
    }
}

/// Queues the messages that never reached the queue: the push failed, or the answer to the commit was
/// lost and with it the push that waits for it. One that is lost for good ends here too.
pub(crate) async fn retry_unqueued() -> laravel::Result<()> {
    // Those to a channel that only a newer panel knows wait for that panel.
    let known = db::exists(Channel::known().filter(Channel::id.eq(Delivery::channel_id)));
    // Failed, so that the page says it and it goes like every finished message.
    update!(Delivery::query()
        .filter(Delivery::status.is_in([DeliveryStatus::Pending, DeliveryStatus::Retrying]))
        .filter(known.clone())
        .filter(Delivery::updated_at.lt(laravel::now().minus(LOST_AFTER_DAYS.days()).timestamp())) {
        status: DeliveryStatus::Failed,
        error: Some("This message was lost on its way, and it is too old to send now."),
    })
    .await?;
    // Once a channel has been tried, the job owns its retries.
    let forgotten = Delivery::status.eq(DeliveryStatus::Pending)
        & Delivery::updated_at.lt(laravel::now().minus(UNQUEUED_AFTER_MINUTES.minutes()).timestamp())
        & Delivery::created_at.gt(laravel::now().minus(1.days()).timestamp());
    let unqueued = Delivery::query()
        .filter(known)
        .filter(Delivery::attempts.eq(0))
        .filter(Delivery::status.eq(DeliveryStatus::Retrying) | forgotten);
    for mut delivery in unqueued.clone().order_by(Delivery::id).limit(100).get().await? {
        if update!(unqueued.clone().filter(Delivery::id.eq(delivery.id)) { status: DeliveryStatus::Pending }).await?
            == 1
        {
            delivery.status = DeliveryStatus::Pending;
            DeliverNotification { delivery }.enqueue().await?;
        }
    }
    Ok(())
}

/// Only finished messages go. One that still waits, for whatever reason, was not heard yet.
async fn prune(channel_id: u64) -> laravel::Result<()> {
    let oldest_kept: Option<u64> = Delivery::query()
        .filter(Delivery::channel_id.eq(channel_id))
        .order_by(Delivery::id.desc())
        .offset(KEPT_PER_CHANNEL - 1)
        .value(Delivery::id)
        .await?;

    if let Some(oldest_kept) = oldest_kept {
        Delivery::query()
            .filter(Delivery::channel_id.eq(channel_id) & Delivery::id.lt(oldest_kept))
            .filter(Delivery::status.is_in([DeliveryStatus::Sent, DeliveryStatus::Failed, DeliveryStatus::Grouped]))
            .delete()
            .await?;
    }

    Ok(())
}
