//! What a channel hears and when: how important a message must be, quiet hours, and the daily summary.

use crate::support;

use app::actions::recovery;
use app::models::{Deployment, DeploymentStatus, Server, Team, TeamRole};
use app::notifications::{
    Channel, ChannelKind, ChannelSecrets, DeliverNotification, Delivery, DeliveryStatus, EventType, Message,
    MinSeverity, Notice, Outage, Severity, notify, observe, release_held, send_digests,
};
use laravel::http::client::{self, HttpFake};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Time;

const HOOK: &str = "https://hooks.slack.com/services/T0/B0/pager";

async fn channel(team: &Team, events: Vec<EventType>) -> laravel::Result<Channel> {
    let secrets = ChannelSecrets::Slack { url: HOOK.into() };
    create!(Channel {
        team_id: team.id,
        kind: ChannelKind::Slack,
        name: "pager",
        target: "hooks.slack.com/…",
        secrets,
        events,
    })
    .await
}

fn clock(time: &str) -> Time {
    time.parse().expect("a time")
}

fn at(moment: &str) -> Timestamp {
    moment.parse().expect("a timestamp")
}

async fn quiet(channel: &mut Channel, from: &str, until: &str, zone: &str) -> laravel::Result<()> {
    update!(channel {
        quiet_from: Some(clock(from)),
        quiet_until: Some(clock(until)),
        time_zone: zone,
    })
    .await?;
    Ok(())
}

fn slack() -> HttpFake {
    client::fake().with(HOOK, "ok").with("*", 500)
}

fn notice(team: &Team, event: EventType, severity: Severity, title: &str) -> Notice {
    Notice {
        team_id: team.id,
        event,
        also: None,
        message: Message {
            title: title.to_owned(),
            text: "Something happened.".to_owned(),
            severity,
            url: None,
            facts: Vec::new(),
            picture: None,
        },
    }
}

async fn all(channel: &Channel) -> laravel::Result<Vec<Delivery>> {
    Delivery::query()
        .filter(Delivery::channel_id.eq(channel.id))
        .order_by(Delivery::id)
        .get()
        .await
}

async fn states(channel: &Channel) -> laravel::Result<Vec<(EventType, DeliveryStatus)>> {
    Ok(all(channel)
        .await?
        .iter()
        .map(|sent| (sent.event.known().unwrap(), sent.status))
        .collect())
}

/// A channel saved before these settings existed: only the old columns, the rest from the migration.
#[laravel::test]
async fn an_old_channel_keeps_hearing_everything_at_once(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let http = slack();
    let mut old = channel(&team, EventType::SUBSCRIBABLE.to_vec()).await?;
    let secrets: String = laravel::db::table("notification_channels")
        .value("secrets")
        .await?
        .unwrap_or_default();
    old.clone().delete().await?;
    let team_id = i64::try_from(team.id)?;
    let events = serde_json::to_value(EventType::SUBSCRIBABLE)?;
    laravel::db::query!(
        "INSERT INTO notification_channels (team_id, kind, name, target, secrets, events, created_at, updated_at)
         VALUES ({team_id}, 'slack', 'old', 'hooks.slack.com/…', {secrets}, {events}, now(), now())"
    )
    .insert()
    .await?;
    old = Channel::first_where(Channel::name.eq("old")).await?.or_abort(404)?;

    assert_eq!(old.min_severity, MinSeverity::All);
    assert!(old.quiet_from.is_none() && old.digest_at.is_none() && old.escalate_after.is_none());
    for hour in 0..24 {
        app.travel_to(at(&format!("2026-12-22T{hour:02}:30:00Z")));
        notify(notice(&team, EventType::DeploySucceeded, Severity::Success, "Deployed")).await?;
        release_held().await?;
        send_digests().await?;
        app::notifications::escalate_outages().await?;
    }
    http.assert_sent_count(24);
    assert!(
        states(&old)
            .await?
            .iter()
            .all(|state| *state == (EventType::DeploySucceeded, DeliveryStatus::Sent))
    );
    Ok(())
}

#[laravel::test]
async fn a_channel_hears_only_what_is_important_enough(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let _http = slack();
    let mut everything = channel(&team, EventType::SUBSCRIBABLE.to_vec()).await?;
    let mut warnings = channel(&team, EventType::SUBSCRIBABLE.to_vec()).await?;
    let mut problems = channel(&team, EventType::SUBSCRIBABLE.to_vec()).await?;
    update!(everything {
        min_severity: MinSeverity::All
    })
    .await?;
    update!(warnings {
        min_severity: MinSeverity::Warning
    })
    .await?;
    update!(problems {
        min_severity: MinSeverity::Danger
    })
    .await?;

    for (event, severity) in [
        (EventType::DeploySucceeded, Severity::Success),
        (EventType::DiskLow, Severity::Warning),
        // Good news follows the alert it ends.
        (EventType::DiskRecovered, Severity::Success),
        (EventType::SiteDown, Severity::Danger),
        (EventType::SiteRecovered, Severity::Success),
    ] {
        notify(notice(&team, event, severity, "Message")).await?;
    }

    let heard = async |channel: &Channel| -> laravel::Result<Vec<EventType>> {
        Ok(states(channel).await?.into_iter().map(|(event, _)| event).collect())
    };
    use EventType::*;
    assert_eq!(
        heard(&everything).await?,
        [DeploySucceeded, DiskLow, DiskRecovered, SiteDown, SiteRecovered]
    );
    assert_eq!(
        heard(&warnings).await?,
        [DiskLow, DiskRecovered, SiteDown, SiteRecovered]
    );
    assert_eq!(heard(&problems).await?, [SiteDown, SiteRecovered]);
    Ok(())
}

#[laravel::test]
async fn quiet_hours_hold_messages_back_and_send_them_together(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let http = slack();
    let mut pager = channel(&team, EventType::SUBSCRIBABLE.to_vec()).await?;
    quiet(&mut pager, "22:00", "07:00", "Asia/Kuala_Lumpur").await?;

    // 23:15 and 01:40 in Kuala Lumpur.
    app.travel_to(at("2026-12-22T15:15:00Z"));
    notify(notice(
        &team,
        EventType::DeployFailed,
        Severity::Danger,
        "Deploy failed",
    ))
    .await?;
    app.travel_to(at("2026-12-22T17:40:00Z"));
    notify(notice(
        &team,
        EventType::DiskLow,
        Severity::Warning,
        "Disk low on web-1",
    ))
    .await?;
    // Down and back up never wait.
    notify(notice(&team, EventType::SiteDown, Severity::Danger, "shop is down")).await?;
    notify(notice(
        &team,
        EventType::ServerRecovered,
        Severity::Success,
        "web-1 is back",
    ))
    .await?;
    release_held().await?;
    assert_eq!(
        states(&pager).await?,
        [
            (EventType::DeployFailed, DeliveryStatus::Held),
            (EventType::DiskLow, DeliveryStatus::Held),
            (EventType::SiteDown, DeliveryStatus::Sent),
            (EventType::ServerRecovered, DeliveryStatus::Sent),
        ]
    );
    http.assert_sent_count(2);

    // One minute before 07:00 nothing moves, at 07:00 one message says it all.
    app.travel_to(at("2026-12-22T22:59:00Z"));
    release_held().await?;
    http.assert_sent_count(2);
    app.travel_to(at("2026-12-22T23:00:00Z"));
    let (first, second) = tokio::join!(release_held(), release_held());
    first?;
    second?;
    release_held().await?;
    http.assert_sent_count(3);
    let sent = all(&pager).await?;
    assert_eq!(sent.len(), 5);
    assert_eq!(sent[0].status, DeliveryStatus::Grouped);
    assert_eq!(sent[1].status, DeliveryStatus::Grouped);
    assert_eq!(
        (sent[4].event.known().unwrap(), sent[4].status),
        (EventType::QuietHours, DeliveryStatus::Sent)
    );
    assert_eq!(sent[4].title, "2 messages from your quiet hours");
    assert_eq!(sent[4].message.text, "23:15 Deploy failed\n01:40 Disk low on web-1");
    assert_eq!(sent[4].message.severity, Severity::Danger);
    Ok(())
}

#[laravel::test]
async fn one_held_message_arrives_as_itself_even_after_the_panel_was_off(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let http = slack();
    let mut pager = channel(&team, EventType::SUBSCRIBABLE.to_vec()).await?;
    quiet(&mut pager, "22:00", "07:00", "UTC").await?;
    app.travel_to(at("2026-12-22T23:00:00Z"));
    notify(notice(
        &team,
        EventType::DeployFailed,
        Severity::Danger,
        "Deploy failed",
    ))
    .await?;
    http.assert_sent_count(0);

    // Back only the next afternoon.
    app.travel_to(at("2026-12-23T15:00:00Z"));
    release_held().await?;
    http.assert_sent_count(1);
    assert_eq!(states(&pager).await?, [(EventType::DeployFailed, DeliveryStatus::Sent)]);

    // Turning quiet hours off frees what waits at once.
    app.travel_to(at("2026-12-23T23:00:00Z"));
    notify(notice(
        &team,
        EventType::DeployFailed,
        Severity::Danger,
        "Deploy failed",
    ))
    .await?;
    http.assert_sent_count(1);
    update!(pager {
        quiet_from: None::<Time>,
        quiet_until: None::<Time>,
    })
    .await?;
    release_held().await?;
    http.assert_sent_count(2);
    Ok(())
}

#[laravel::test]
async fn a_down_site_waits_only_when_the_owner_chose_it(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let http = slack();
    let mut pager = channel(&team, vec![EventType::SiteDown]).await?;
    quiet(&mut pager, "22:00", "07:00", "UTC").await?;
    update!(pager { quiet_holds_down: true }).await?;
    app.travel_to(at("2026-12-22T23:00:00Z"));
    notify(notice(&team, EventType::SiteDown, Severity::Danger, "shop is down")).await?;
    http.assert_sent_count(0);

    // Changing one's mind in the night sends it within a minute.
    update!(pager {
        quiet_holds_down: false
    })
    .await?;
    release_held().await?;
    http.assert_sent_count(1);
    Ok(())
}

#[laravel::test]
async fn pruning_keeps_messages_that_wait(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let _http = slack();
    let mut pager = channel(&team, EventType::SUBSCRIBABLE.to_vec()).await?;
    quiet(&mut pager, "22:00", "07:00", "UTC").await?;
    app.travel_to(at("2026-12-22T23:00:00Z"));
    notify(notice(
        &team,
        EventType::DeployFailed,
        Severity::Danger,
        "Deploy failed",
    ))
    .await?;
    for _ in 0..101 {
        notify(notice(&team, EventType::SiteDown, Severity::Danger, "shop is down")).await?;
    }
    let sent = all(&pager).await?;
    assert_eq!(sent[0].status, DeliveryStatus::Held);
    assert!(sent.len() <= 102);
    Ok(())
}

#[laravel::test]
async fn a_held_event_from_a_newer_panel_is_released_and_pruned(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let http = slack();
    let pager = channel(&team, vec![EventType::SiteDown]).await?;
    let id = create!(Delivery {
        team_id: team.id,
        channel: &pager,
        event: EventType::SiteDown,
        title: "Redis is nearly full",
        message: notice(&team, EventType::SiteDown, Severity::Warning, "Redis is nearly full").message,
        status: DeliveryStatus::Held,
    })
    .await?
    .id;
    laravel::db::query!("UPDATE notification_deliveries SET event = 'from_a_newer_panel' WHERE id = {id}")
        .statement()
        .await?;
    let other = channel(&team, vec![EventType::DeployFailed]).await?;
    let neighbour = create!(Delivery {
        team_id: team.id,
        channel: &other,
        event: EventType::DeployFailed,
        title: "Deploy failed",
        message: notice(&team, EventType::DeployFailed, Severity::Danger, "Deploy failed").message,
        status: DeliveryStatus::Held,
    })
    .await?;

    release_held().await?;
    http.assert_sent_count(2);
    assert_eq!(Delivery::find_or_fail(id).await?.status, DeliveryStatus::Sent);
    assert_eq!(Delivery::find_or_fail(neighbour.id).await?.status, DeliveryStatus::Sent);
    app.assert_database_has("notification_deliveries", json!({"id":id,"event":"from_a_newer_panel"}))
        .await;
    for _ in 0..100 {
        notify(notice(&team, EventType::SiteDown, Severity::Danger, "shop is down")).await?;
    }
    assert!(Delivery::find(id).await?.is_none());
    Ok(())
}

#[laravel::test]
async fn pruning_keeps_a_message_that_waits_for_its_next_try(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let http = slack();
    let pager = channel(&team, EventType::SUBSCRIBABLE.to_vec()).await?;
    let first = notice(&team, EventType::SiteDown, Severity::Danger, "blog is down").message;
    let waiting = create!(Delivery {
        team_id: team.id,
        channel: &pager,
        event: EventType::SiteDown,
        title: "blog is down",
        message: first,
        status: DeliveryStatus::Retrying,
        attempts: 1,
    })
    .await?;
    for _ in 0..101 {
        notify(notice(&team, EventType::SiteDown, Severity::Danger, "shop is down")).await?;
    }
    http.assert_sent_count(101);
    let waiting = Delivery::find_or_fail(waiting.id).await?;
    app.job(DeliverNotification {
        delivery: waiting.clone(),
    })
    .attempt(2)
    .await
    .assert_succeeded();
    http.assert_sent_count(102);
    // It is finished now, and older than the last 100.
    assert_eq!(all(&pager).await?.len(), 100);
    Ok(())
}

#[laravel::test]
async fn a_message_whose_job_was_lost_ends_after_a_month(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let http = slack();
    let pager = channel(&team, EventType::SUBSCRIBABLE.to_vec()).await?;
    for (status, attempts) in [
        (DeliveryStatus::Pending, 0),
        (DeliveryStatus::Pending, 1),
        (DeliveryStatus::Retrying, 1),
        (DeliveryStatus::Held, 0),
    ] {
        create!(Delivery {
            team_id: team.id,
            channel: &pager,
            event: EventType::SiteDown,
            title: "blog is down",
            message: notice(&team, EventType::SiteDown, Severity::Danger, "blog is down").message,
            status,
            attempts,
        })
        .await?;
    }

    // The queue can stand still for long, and its job sends the message then.
    app.travel(29.days());
    recovery::recover_lost_runs().await?;
    assert!(
        all(&pager)
            .await?
            .iter()
            .all(|sent| sent.status != DeliveryStatus::Failed)
    );

    app.travel(2.days());
    recovery::recover_lost_runs().await?;
    let states: Vec<_> = all(&pager).await?.iter().map(|sent| sent.status).collect();
    assert_eq!(states[..3], [DeliveryStatus::Failed; 3]);
    assert_eq!(states[3], DeliveryStatus::Held);
    assert!(
        all(&pager).await?[0]
            .error
            .as_deref()
            .is_some_and(|error| error.contains("lost"))
    );
    http.assert_sent_count(0);
    Ok(())
}

#[laravel::test]
async fn a_channel_that_always_fails_keeps_a_hundred_messages(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let _http = client::fake().with(HOOK, 404).with("*", 500);
    let pager = channel(&team, EventType::SUBSCRIBABLE.to_vec()).await?;
    for _ in 0..150 {
        notify(notice(&team, EventType::SiteDown, Severity::Danger, "shop is down")).await?;
    }
    let kept = all(&pager).await?;
    assert_eq!(kept.len(), 100);
    assert!(kept.iter().all(|sent| sent.status == DeliveryStatus::Failed));
    Ok(())
}

#[laravel::test]
async fn the_daily_summary_comes_once_at_the_chosen_time(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let http = slack();
    app.travel_to(at("2026-12-22T10:00:00Z"));
    app.post("/notifications/channels")
        .acting_as(&user)
        .json(json!({
            "type": "slack", "name": "pager", "events": [], "url": HOOK,
            "time_zone": "Europe/Berlin", "digest_at": "08:00",
            // The summary comes when the owner asked for it, also in quiet hours.
            "quiet_from": "22:00", "quiet_until": "09:00",
        }))
        .await
        .assert_redirect_to("/notifications");
    let pager = Channel::first_where(Channel::team_id.eq(team.id))
        .await?
        .or_abort(404)?;
    assert_eq!(pager.next_digest_at, Some(at("2026-12-23T07:00:00Z")));

    app.travel_to(at("2026-12-23T06:59:00Z"));
    send_digests().await?;
    http.assert_sent_count(0);
    app.travel_to(at("2026-12-23T07:00:00Z"));
    let (first, second) = tokio::join!(send_digests(), send_digests());
    first?;
    second?;
    send_digests().await?;
    http.assert_sent_count(1);
    let sent = all(&pager).await?;
    assert_eq!(sent[0].event, EventType::DailyDigest);
    assert_eq!(sent[0].title, "Daily summary: no problems");
    assert_eq!(sent[0].message.text, "No problems since 08:00 on 22 December.");

    // Off for three days and a half: one summary that covers them all, then the normal time again.
    app.travel_to(at("2026-12-26T20:00:00Z"));
    send_digests().await?;
    send_digests().await?;
    let sent = all(&pager).await?;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].message.text, "No problems since 08:00 on 23 December.");
    let pager = Channel::find_or_fail(pager.id).await?;
    assert_eq!(pager.next_digest_at, Some(at("2026-12-27T07:00:00Z")));
    Ok(())
}

fn facts(sent: &Delivery) -> Vec<String> {
    let facts = sent.message.facts.iter();
    facts.map(|fact| format!("{}: {}", fact.label, fact.value)).collect()
}

/// Three sites fail for four minutes, and then nobody checks for six hours.
#[laravel::test]
async fn the_summary_counts_no_hours_without_checks(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let _http = slack();
    app.travel_to(at("2026-12-22T01:00:00Z"));
    let mut pager = channel(&team, vec![]).await?;
    update!(pager {
        digest_at: Some(clock("08:00")),
        next_digest_at: Some(at("2026-12-22T07:20:00Z")),
    })
    .await?;
    let mut sites = Vec::new();
    for name in ["blog", "news", "shop"] {
        let (mut site, _) = support::site_with_releases(&team, 1).await?;
        update!(site { name }).await?;
        sites.push(site);
    }
    for minute in 0..5 {
        app.travel_to(at("2026-12-22T01:00:00Z").plus(minute.minutes()));
        for site in &sites {
            observe(site, 500).await;
        }
    }
    // One is back by then, one comes back later, and one is still down.
    app.travel_to(at("2026-12-22T07:00:00Z"));
    observe(&sites[0], 200).await;
    for minute in 0..=20 {
        app.travel_to(at("2026-12-22T07:00:00Z").plus(minute.minutes()));
        observe(&sites[1], if minute < 10 { 500 } else { 200 }).await;
        observe(&sites[2], 500).await;
    }
    send_digests().await?;
    assert_eq!(
        facts(&all(&pager).await?[0]),
        [
            "Down now: shop (20 minutes or more, with a period without checks)",
            "Was down: blog (4 minutes or more, with a period without checks), \
             news (10 minutes or more, with a period without checks)",
        ]
    );
    Ok(())
}

/// Sites are checked every minute and servers every five, so eight minutes are a hole only for a site.
#[laravel::test]
async fn eight_minutes_without_checks_do_not_count_for_a_site(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let _http = slack();
    app.travel_to(at("2026-12-22T01:00:00Z"));
    let mut pager = channel(&team, vec![]).await?;
    update!(pager {
        digest_at: Some(clock("08:00")),
        next_digest_at: Some(at("2026-12-22T01:14:00Z")),
    })
    .await?;
    let (mut blog, _) = support::site_with_releases(&team, 1).await?;
    update!(blog { name: "blog" }).await?;
    let (mut shop, _) = support::site_with_releases(&team, 1).await?;
    update!(shop { name: "shop" }).await?;
    let mut server = Server::find_or_fail(shop.server_id).await?;
    update!(server { name: "web-1" }).await?;
    for minute in 0..5 {
        app.travel_to(at("2026-12-22T01:00:00Z").plus(minute.minutes()));
        observe(&blog, 500).await;
        observe(&shop, 500).await;
    }
    app.travel_to(at("2026-12-22T01:04:30Z"));
    create!(Outage {
        team_id: team.id,
        server_id: Some(server.id),
        started_at: at("2026-12-22T01:00:30Z"),
        last_failed_at: laravel::now(),
    })
    .await?;
    app.travel_to(at("2026-12-22T01:12:00Z"));
    observe(&blog, 200).await;
    app.travel_to(at("2026-12-22T01:14:00Z"));
    send_digests().await?;
    assert_eq!(
        facts(&all(&pager).await?[0]),
        [
            "Down now: shop (4 minutes or more, with a period without checks), web-1 (13 minutes)",
            "Was down: blog (4 minutes or more, with a period without checks)",
        ]
    );
    Ok(())
}

#[laravel::test]
async fn the_summary_says_what_happened_to_this_team(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let _http = slack();
    app.travel_to(at("2026-12-22T01:00:00Z"));
    let mut pager = channel(&team, vec![]).await?;
    update!(pager {
        digest_at: Some(clock("08:00")),
        next_digest_at: Some(at("2026-12-22T08:00:00Z")),
    })
    .await?;
    let (mut down, _) = support::site_with_releases(&team, 1).await?;
    let (mut back, releases) = support::site_with_releases(&team, 1).await?;
    update!(down { name: "shop" }).await?;
    update!(back { name: "blog" }).await?;
    let (_, other_team) = support::owner().await?;
    let (elsewhere, _) = support::site_with_releases(&other_team, 1).await?;
    for _ in 0..3 {
        for site in [&down, &back, &elsewhere] {
            observe(site, 500).await;
        }
        app.travel(1.minute());
    }
    for _ in 0..9 {
        observe(&down, 500).await;
        observe(&back, 500).await;
        app.travel(3.minutes());
    }
    observe(&back, 200).await;
    Deployment::factory()
        .recycle(&team)
        .recycle(&back)
        .recycle(&releases[0])
        .create()
        .status(DeploymentStatus::Failed)
        .finished_at(laravel::now().timestamp())
        .await?;

    while laravel::now().timestamp() < at("2026-12-22T08:00:00Z") {
        observe(&down, 500).await;
        app.travel(3.minutes());
    }
    send_digests().await?;
    let sent = all(&pager).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].title, "Daily summary: 1 down now, 1 outage, 1 failed deploy");
    assert_eq!(
        facts(&sent[0]),
        [
            "Down now: shop (7 hours)",
            "Was down: blog (30 minutes)",
            "Deploys: 0 done, 1 failed or rolled back",
        ]
    );
    assert_eq!(sent[0].message.severity, Severity::Danger);
    Ok(())
}

#[laravel::test]
async fn the_form_checks_the_new_settings(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let base = json!({ "type": "slack", "name": "pager", "events": ["site_down"], "url": HOOK });
    for (changes, field) in [
        (json!({ "quiet_from": "22:00" }), "quiet_until"),
        (json!({ "quiet_until": "07:00" }), "quiet_from"),
        (json!({ "quiet_from": "22:00", "quiet_until": "22:00" }), "quiet_until"),
        (json!({ "quiet_from": "25:00", "quiet_until": "07:00" }), "quiet_from"),
        (json!({ "digest_at": "8 o'clock" }), "digest_at"),
        (json!({ "time_zone": "Mars/Olympus" }), "time_zone"),
        (json!({ "escalate_after": 1 }), "escalate_after"),
        (json!({ "escalate_after": 1441 }), "escalate_after"),
        (json!({ "min_severity": "loud" }), "min_severity"),
        (json!({ "events": [] }), "events"),
        (json!({ "events": ["still_down"] }), "events"),
        (json!({ "events": ["daily_digest"] }), "events"),
        (json!({ "events": ["quiet_hours"] }), "events"),
    ] {
        let mut body = base.clone();
        for (key, value) in changes.as_object().into_iter().flatten() {
            body[key] = value.clone();
        }
        app.post("/notifications/channels")
            .acting_as(&user)
            .json(body)
            .await
            .assert_invalid(&[field]);
    }
    app.assert_database_empty("notification_channels").await;

    let mut pager = channel(&team, vec![EventType::SiteDown]).await?;
    let path = format!("/notifications/channels/{}", pager.id);
    app.patch(&path)
        .acting_as(&user)
        .json(json!({ "events": [] }))
        .await
        .assert_invalid(&["events"]);
    app.patch(&path)
        .acting_as(&user)
        .json(json!({
            "min_severity": "danger", "time_zone": "Asia/Kuala_Lumpur", "quiet_from": "22:00",
            "quiet_until": "07:30", "quiet_holds_down": true, "digest_at": "08:15", "escalate_after": 30,
            "events": [],
        }))
        .await
        .assert_redirect_to("/notifications");

    app.get("/notifications")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .first("channels", |row| {
            row.equals("min_severity", "danger")
                .equals("time_zone", "Asia/Kuala_Lumpur")
                .equals("quiet_from", "22:00")
                .equals("quiet_until", "07:30")
                .equals("quiet_holds_down", true)
                .equals("digest_at", "08:15")
                .equals("escalate_after", 30)
                .etc()
        })
        .equals("event_types.5.value", "deploy_succeeded")
        .equals("event_types.5.level", "all")
        .equals("event_types.15.level", "warning");

    // A new name changes nothing else, and the summary keeps its time.
    pager = Channel::find_or_fail(pager.id).await?;
    app.patch(&path)
        .acting_as(&user)
        .json(json!({ "name": "Night shift" }))
        .await
        .assert_redirect_to("/notifications");
    let renamed = Channel::find_or_fail(pager.id).await?;
    assert_eq!(renamed.next_digest_at, pager.next_digest_at);
    assert_eq!(renamed.quiet_until, pager.quiet_until);
    assert_eq!(renamed.escalate_after, Some(30));
    Ok(())
}

#[laravel::test]
async fn only_owners_and_admins_change_the_settings(app: Application) -> laravel::Result<()> {
    for (role, allowed) in [
        (TeamRole::Owner, true),
        (TeamRole::Admin, true),
        (TeamRole::Deployer, false),
        (TeamRole::Viewer, false),
    ] {
        let (user, team) = support::member(role).await?;
        let pager = channel(&team, vec![EventType::SiteDown]).await?;
        let response = app
            .patch(format!("/notifications/channels/{}", pager.id))
            .acting_as(&user)
            .json(json!({ "min_severity": "danger" }))
            .await;
        if allowed {
            response.assert_redirect_to("/notifications");
        } else {
            response.assert_forbidden();
        }
        let expected = if allowed { MinSeverity::Danger } else { MinSeverity::All };
        assert_eq!(Channel::find_or_fail(pager.id).await?.min_severity, expected);
    }
    Ok(())
}

#[laravel::test]
async fn scheduled_alerts_skip_an_unknown_runtime(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (_, team) = support::owner().await?;
    let start = at("2026-12-22T01:00:00Z");
    app.travel_to(start);
    let mut pager = channel(&team, vec![]).await?;
    update!(pager {
        escalate_after: Some(5),
        digest_at: Some(clock("01:08")),
        next_digest_at: Some(start.plus(8.minutes())),
    })
    .await?;
    let (future, _) = support::site_with_releases(&team, 1).await?;
    let (mut known, _) = support::site_with_releases(&team, 1).await?;
    update!(known {
        server_id: future.server_id
    })
    .await?;
    for minute in 0..=8 {
        app.travel_to(start.plus(minute.minutes()));
        observe(&future, 500).await;
        observe(&known, 500).await;
    }
    let id = future.id.cast_signed();
    laravel::db::query!("UPDATE sites SET runtime = 'future' WHERE id = {id}")
        .update()
        .await?;

    app::notifications::escalate_outages().await?;
    send_digests().await?;
    let sent = all(&pager).await?;
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[0].message.title,
        format!("{} is still down and nobody has reacted", known.name)
    );
    assert_eq!(facts(&sent[1]), [format!("Down now: {} (8 minutes)", known.name)]);
    let left_out =
        "1 site was not checked, because a newer version of Sokmo set it up. Update Sokmo to check it again.";
    assert!(sent[1].message.text.ends_with(left_out), "{}", sent[1].message.text);
    assert_eq!(sent[1].message.title, "Daily summary: 1 down now, 1 site not checked");
    Ok(())
}
