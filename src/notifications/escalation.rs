//! Telling a second channel when something stays down and nobody said "I am on it".

use laravel::db;
use laravel::model::{create, model};
use laravel::time::{Dates, Timestamp, ToSpan};

use crate::models::Site;
use crate::notifications::outages::{Outage, quiet_since};
use crate::notifications::{Channel, EventType, Fact, Message, Severity, deliver, events, panel_url};

/// That an outage was passed on to a channel. The unique pair is the claim to send, so a channel
/// hears about an outage once, however many workers run.
#[model(table = "outage_escalations")]
pub struct OutageEscalation {
    pub id: u64,
    pub outage_id: u64,
    pub channel_id: u64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Runs every minute.
pub async fn escalate_outages() -> laravel::Result<()> {
    let channels = Channel::known()
        .filter(Channel::escalate_after.is_not_null())
        .order_by(Channel::id)
        .get()
        .await?;
    for channel in &channels {
        if let Err(error) = Box::pin(escalate_to(channel)).await {
            tracing::error!(%error, channel.id = channel.id, "could not pass on an outage");
        }
    }
    Ok(())
}

async fn escalate_to(channel: &Channel) -> laravel::Result<()> {
    let Some(after) = channel.escalate_after else {
        return Ok(());
    };
    let now = laravel::now();
    let told_before = now.clone().minus(i64::from(after).minutes());
    let fresh = |of_site| quiet_since(now.timestamp(), of_site);

    db::transaction(async |_| {
        let told = OutageEscalation::query()
            .filter(OutageEscalation::channel_id.eq(channel.id))
            .select_column(OutageEscalation::outage_id);
        // The lock makes a click on "I am on it" and this message come one after the other.
        let due = Outage::open_for_team(channel.team_id)
            .filter(Outage::site_id.is_null() | Outage::site_id.is_in(Site::work_ids()))
            .filter(Outage::reacted_at.is_null() & Outage::answers_since.is_null())
            .filter(Outage::created_at.le(&told_before) & Outage::last_failed_at.ge(fresh(false)))
            .filter(Outage::site_id.is_null() | Outage::last_failed_at.ge(fresh(true)))
            .filter(Outage::id.is_not_in(told))
            .order_by(Outage::started_at)
            .lock_for_update()
            .skip_locked()
            .get()
            .await?;
        let mut claimed = Vec::new();
        for mut outage in due {
            if claim(&outage, channel).await? {
                outage.load((Outage::site, Outage::server)).await?;
                claimed.push(outage);
            }
        }
        if !claimed.is_empty() {
            deliver(channel, EventType::StillDown, &still_down(&claimed)).await?;
        }
        Ok(())
    })
    .await
}

async fn claim(outage: &Outage, channel: &Channel) -> laravel::Result<bool> {
    let row = OutageEscalation::query()
        .filter(OutageEscalation::outage_id.eq(outage.id) & OutageEscalation::channel_id.eq(channel.id));
    if row.exists().await? {
        return Ok(false);
    }
    create!(OutageEscalation {
        outage_id: outage.id,
        channel_id: channel.id,
    })
    .await?;
    Ok(true)
}

fn still_down(outages: &[Outage]) -> Message {
    let now = laravel::now().timestamp();
    let down_for = |outage: &Outage| match outage.lasted(now) {
        (lasted, true) => format!("Down for {}", events::minutes(lasted)),
        (lasted, false) => format!(
            "Down for {}. It was also down earlier, before a period without checks.",
            events::minutes(lasted)
        ),
    };
    let (title, url) = match outages {
        [outage] => (
            format!("{} is still down and nobody has reacted", outage.name()),
            outage.path(),
        ),
        _ => (
            format!("{} outages are still open and nobody has reacted", outages.len()),
            "/notifications".to_owned(),
        ),
    };
    Message {
        title,
        text: "Press \"I am on it\" in Sokmo to let your team know that you are looking into it. Sokmo tells you when it is back."
            .to_owned(),
        severity: Severity::Danger,
        url: Some(panel_url(&url)),
        facts: outages
            .iter()
            .map(|outage| Fact::new(&outage.name(), down_for(outage)))
            .collect(),
        picture: None,
    }
}
