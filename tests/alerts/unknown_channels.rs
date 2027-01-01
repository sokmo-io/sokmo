//! A channel of a kind that only a newer panel knows, after an update went back.

use crate::support;

use app::models::Team;
use app::notifications::{
    Channel, ChannelKind, ChannelSecrets, DeliverNotification, Delivery, DeliveryStatus, EventType, Message, Notice,
    Severity, escalate_outages, notify, observe, release_held, send_digests,
};
use laravel::db;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

const HOOK: &str = "https://hooks.slack.com/services/T0/B0/pager";

pub(super) async fn channel(team: &Team, name: &str) -> laravel::Result<Channel> {
    let secrets = ChannelSecrets::Slack { url: HOOK.into() };
    create!(Channel {
        team_id: team.id,
        kind: ChannelKind::Slack,
        name,
        target: "hooks.slack.com/…",
        secrets,
        events: vec![EventType::SiteDown],
    })
    .await
}

/// The channel as a newer panel saved it, and what is in its row.
async fn unknown(channel: &Channel) -> laravel::Result<String> {
    let id = i64::try_from(channel.id)?;
    let secrets = laravel::crypt::encrypt_string(r#"{"kind":"new_kind","room":"ops"}"#)?;
    db::query!("UPDATE notification_channels SET kind = 'new_kind', secrets = {secrets} WHERE id = {id}")
        .update()
        .await?;
    saved(channel).await
}

async fn saved(channel: &Channel) -> laravel::Result<String> {
    let id = i64::try_from(channel.id)?;
    let row = db::query!("SELECT to_jsonb(c)::text FROM notification_channels c WHERE id = {id}");
    Ok(row.scalar::<String>().await?.unwrap())
}

fn message() -> Message {
    Message {
        title: "shop.example.com is down".to_owned(),
        text: "It does not answer.".to_owned(),
        severity: Severity::Danger,
        url: None,
        facts: Vec::new(),
        picture: None,
    }
}

pub(super) async fn waiting(channel: &Channel, status: DeliveryStatus) -> laravel::Result<Delivery> {
    create!(Delivery {
        team_id: channel.team_id,
        channel,
        event: EventType::SiteDown,
        title: "shop.example.com is down",
        message: message(),
        status,
    })
    .await
}

async fn heard(channel: &Channel) -> laravel::Result<Vec<String>> {
    let sent = Delivery::query().filter(Delivery::channel_id.eq(channel.id));
    sent.order_by(Delivery::id).pluck(Delivery::title).await
}

#[laravel::test]
async fn the_other_channels_get_the_message(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with(HOOK, "ok").with("*", 500);
    let (_, team) = support::owner().await?;
    let odd = channel(&team, "odd").await?;
    let good = channel(&team, "good").await?;
    let before = unknown(&odd).await?;
    let notice = Notice {
        team_id: team.id,
        event: EventType::SiteDown,
        also: None,
        message: message(),
    };
    assert_eq!(notify(notice).await?, 1);
    assert_eq!(heard(&good).await?.len(), 1);
    assert_eq!(heard(&odd).await?.len(), 0);
    assert_eq!(saved(&odd).await?, before);
    app.assert_database_count("notification_deliveries", 1).await;
    Ok(())
}

#[laravel::test]
async fn the_checks_of_each_minute_go_on_with_the_others(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with(HOOK, "ok").with("*", 500);
    app.travel_to("2026-12-22T12:00:00Z".parse::<Timestamp>()?);
    let (_, team) = support::owner().await?;
    let mut odd = channel(&team, "odd").await?;
    let mut good = channel(&team, "good").await?;
    let now = laravel::now().timestamp();
    for channel in [&mut odd, &mut good] {
        update!(channel {
            events: Vec::<EventType>::new(),
            escalate_after: Some(5_i16),
            digest_at: Some("12:00".parse::<laravel::time::civil::Time>()?),
            next_digest_at: Some(now),
        })
        .await?;
    }
    let held = waiting(&odd, DeliveryStatus::Held).await?;
    let free = waiting(&good, DeliveryStatus::Held).await?;
    let before = unknown(&odd).await?;

    send_digests().await?;
    release_held().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    for _ in 0..12 {
        observe(&site, 500).await;
        escalate_outages().await?;
        app.travel(1.minute());
    }
    assert_eq!(heard(&good).await?.len(), 3);
    assert_eq!(Delivery::find_or_fail(free.id).await?.status, DeliveryStatus::Sent);
    assert_eq!(heard(&odd).await?.len(), 1);
    assert_eq!(Delivery::find_or_fail(held.id).await?.status, DeliveryStatus::Held);
    assert_eq!(saved(&odd).await?, before);
    Ok(())
}

#[laravel::test]
async fn a_message_on_its_way_stays_for_the_newer_panel(app: Application) -> laravel::Result<()> {
    let http = client::fake().with("*", "ok");
    let (_, team) = support::owner().await?;
    let odd = channel(&team, "odd").await?;
    let delivery = waiting(&odd, DeliveryStatus::Pending).await?;
    unknown(&odd).await?;
    let id = delivery.id;
    app.job(DeliverNotification { delivery }).await.assert_succeeded();
    http.assert_sent_count(0);
    app.assert_database_has(
        "notification_deliveries",
        json!({"id": id, "status": "pending", "attempts": 0, "error": null}),
    )
    .await;
    Ok(())
}

#[laravel::test]
async fn the_page_shows_it_and_nobody_changes_it(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let odd = channel(&team, "odd").await?;
    channel(&team, "good").await?;
    let before = unknown(&odd).await?;
    app.get("/notifications")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("channels.0.type", "unknown")
        .equals("channels.1.type", "slack")
        .has_count("channel_types", 5);
    let path = format!("/notifications/channels/{}", odd.id);
    for body in [json!({"name": "Another"}), json!({"url": HOOK})] {
        app.patch(&path).acting_as(&owner).json(body).await.assert_forbidden();
    }
    let test = app.post(format!("{path}/test")).acting_as(&owner);
    test.json(json!({})).await.assert_forbidden();
    assert_eq!(saved(&odd).await?, before);
    let (stranger, _) = support::owner().await?;
    let change = app.patch(&path).acting_as(&stranger);
    change.json(json!({"name": "Mine"})).await.assert_not_found();
    for kind in ["unknown", "new_kind"] {
        let add = app.post("/notifications/channels").acting_as(&owner);
        let new = json!({"type": kind, "name": "x", "events": ["site_down"], "url": HOOK});
        add.json(new).await.assert_invalid(&["type"]);
    }
    app.delete(&path)
        .acting_as(&owner)
        .json(json!({}))
        .await
        .assert_redirect();
    app.assert_database_count("notification_channels", 1).await;
    Ok(())
}

/// Those that the newer panel left behind fill no batch, and they are not lost either.
#[laravel::test]
async fn lost_messages_to_it_hold_up_no_others(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with(HOOK, "ok").with("*", 500);
    let (_, team) = support::owner().await?;
    let odd = channel(&team, "odd").await?;
    let good = channel(&team, "good").await?;
    for _ in 0..100 {
        waiting(&odd, DeliveryStatus::Pending).await?;
    }
    let real = waiting(&good, DeliveryStatus::Pending).await?;
    unknown(&odd).await?;
    app.travel(11.minutes());
    app::actions::recovery::recover_lost_runs().await?;
    assert_eq!(Delivery::find_or_fail(real.id).await?.status, DeliveryStatus::Sent);

    app.travel(31.days());
    app::actions::recovery::recover_lost_runs().await?;
    let pending =
        Delivery::query().filter(Delivery::channel_id.eq(odd.id) & Delivery::status.eq(DeliveryStatus::Pending));
    assert_eq!(pending.count().await?, 100);
    Ok(())
}
