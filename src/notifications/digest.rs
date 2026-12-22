//! One message a day about how things stand, at the time the channel's owner picked.

use laravel::db;
use laravel::model::update;
use laravel::time::{Dates, ToSpan, ZonedDateTime};

use crate::models::Server;
use crate::notifications::outages::Outage;
use crate::notifications::{
    Channel, ChannelRules, EventType, Fact, Message, Severity, deliver, events, panel_url, truncate,
};

/// How far back a summary looks when the last one is longer ago, because the panel was off.
const LONGEST_DAYS: i64 = 7;
/// How many names one line lists.
const LISTED: usize = 8;

/// Runs every minute. After the panel was off for days, a channel gets one summary, not one per day.
pub async fn send_digests() -> laravel::Result<()> {
    let due = Channel::query()
        .filter(Channel::digest_at.is_not_null() & Channel::next_digest_at.le(laravel::now()))
        .order_by(Channel::id)
        .get()
        .await?;
    for channel in &due {
        if let Err(error) = Box::pin(send(channel)).await {
            tracing::error!(%error, channel.id = channel.id, "could not send the daily summary");
        }
    }
    Ok(())
}

async fn send(channel: &Channel) -> laravel::Result<()> {
    let now = laravel::now();
    let next = ChannelRules::of(channel).next_digest(&now)?;
    db::transaction(async |_| {
        // Moving the time on is the claim: a second worker no longer finds this one.
        let claimed = update!(Channel::query()
            .filter(Channel::id.eq(channel.id) & Channel::next_digest_at.eq(channel.next_digest_at)) {
            next_digest_at: next,
            last_digest_at: Some(now.timestamp()),
        })
        .await?;
        if claimed == 1 {
            let message = digest(channel, &now).await?;
            deliver(channel, EventType::DailyDigest, &message).await?;
        }
        Ok(())
    })
    .await
}

#[derive(Default, db::FromRow)]
struct Deploys {
    done: i64,
    failed: i64,
}

async fn digest(channel: &Channel, now: &ZonedDateTime) -> laravel::Result<Message> {
    let oldest = now.minus(LONGEST_DAYS.days()).timestamp();
    let since = channel
        .last_digest_at
        .unwrap_or_else(|| now.minus(1.day()).timestamp())
        .max(oldest);
    let now = now.timestamp();

    let outages = Outage::query()
        .filter(Outage::team_id.eq(channel.team_id))
        .filter(Outage::ended_at.is_null() | Outage::ended_at.gt(since))
        .with((Outage::site, Outage::server))
        .order_by(Outage::started_at)
        .get()
        .await?;
    let (down, over): (Vec<&Outage>, Vec<&Outage>) = outages.iter().partition(|outage| outage.ended_at.is_none());
    let lasted = |outage: &&Outage| {
        let end = outage.ended_at.unwrap_or(now);
        let lasted = events::minutes(end.duration_since(outage.started_at).unsigned_abs());
        format!("{} ({lasted})", outage.name())
    };

    let team_id = i64::try_from(channel.team_id)?;
    let deploys = db::query!(
        "SELECT COUNT(*) FILTER (WHERE status = 'succeeded') AS done,
            COUNT(*) FILTER (WHERE status IN ('failed', 'rolled_back')) AS failed
         FROM deployments WHERE team_id = {team_id} AND finished_at > {since}"
    )
    .select_one_as::<Deploys>()
    .await?
    .unwrap_or_default();

    let alerts: Vec<String> = Server::query()
        .filter(Server::team_id.eq(channel.team_id))
        .order_by(Server::name)
        .get()
        .await?
        .iter()
        .filter(|server| !server.metric_alerts.open().is_empty())
        .map(|server| format!("{} ({})", server.name, server.metric_alerts.open().join(", ")))
        .collect();

    let mut facts = Vec::new();
    let mut parts = Vec::new();
    if !down.is_empty() {
        parts.push(format!("{} down now", down.len()));
        facts.push(Fact::new("Down now", list(down.iter().map(lasted))));
    }
    if !over.is_empty() {
        parts.push(count(over.len(), "outage"));
        facts.push(Fact::new("Was down", list(over.iter().map(lasted))));
    }
    if !alerts.is_empty() {
        parts.push(count(alerts.len(), "server alert"));
        facts.push(Fact::new("Needs a look", list(alerts.into_iter())));
    }
    if deploys.failed > 0 {
        parts.push(count(usize::try_from(deploys.failed)?, "failed deploy"));
    }
    let trouble = !parts.is_empty();
    if deploys.done > 0 || deploys.failed > 0 {
        facts.push(Fact::new(
            "Deploys",
            format!("{} done, {} failed or rolled back", deploys.done, deploys.failed),
        ));
    }

    let since = since
        .to_zoned_datetime(channel.zone())
        .strftime("%H:%M on %-d %B")
        .to_string();
    // A quiet day still gets its line: silence would look the same as a broken channel or panel.
    let (title, text) = if trouble {
        (parts.join(", "), format!("What happened since {since}."))
    } else {
        ("all quiet".to_owned(), format!("Nothing went wrong since {since}."))
    };
    Ok(Message {
        title: truncate(&format!("Daily summary: {title}"), 250),
        text,
        severity: if !down.is_empty() {
            Severity::Danger
        } else if trouble {
            Severity::Warning
        } else {
            Severity::Info
        },
        url: Some(panel_url("/")),
        facts,
    })
}

fn list(names: impl ExactSizeIterator<Item = String>) -> String {
    let more = names.len().saturating_sub(LISTED);
    let shown = names.take(LISTED).collect::<Vec<_>>().join(", ");
    if more == 0 {
        shown
    } else {
        format!("{shown} and {more} more")
    }
}

fn count(number: usize, what: &str) -> String {
    format!("{number} {what}{}", if number == 1 { "" } else { "s" })
}
