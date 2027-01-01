//! Sending one delivery: each channel's format, the webhook signature, retries with backoff, and
//! the guard against webhooks into the panel's own network.

use crate::support;

use std::net::IpAddr;

use app::models::OwedNotice;
use app::notifications::{
    AlertEmail, Channel, ChannelKind, ChannelSecrets, DeliverNotification, Delivery, DeliveryStatus, EventType, Fact,
    Message, NO_MAIL_SERVER, Severity, is_public_ip,
};
use laravel::db::Json;
use laravel::http::client;
use laravel::mail;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Time;

const WEBHOOK_URL: &str = "https://203.0.113.50/hooks/sokmo";
const SIGNING_SECRET: &str = "whsec_test_signing_secret";
const DISCORD_URL: &str = "https://discord.com/api/webhooks/123/discord-token-abc";
const TELEGRAM_TOKEN: &str = "123456789:AAH-telegram_token_with_enough_chars_00";

async fn channel(kind: ChannelKind, secrets: ChannelSecrets) -> laravel::Result<Channel> {
    let (_, team) = support::owner().await?;

    create!(Channel {
        team_id: team.id,
        kind,
        name: "Alerts",
        target: "",
        secrets,
        events: vec![EventType::SiteDown],
    })
    .await
}

async fn webhook_channel(url: &str) -> laravel::Result<Channel> {
    let secrets = ChannelSecrets::Webhook {
        url: url.to_owned(),
        signing_secret: SIGNING_SECRET.to_owned(),
    };
    channel(ChannelKind::Webhook, secrets).await
}

fn message() -> Message {
    Message {
        title: "shop.example.com is down".to_owned(),
        text: "GET /up failed 3 checks in a row <script> & @everyone".to_owned(),
        severity: Severity::Danger,
        url: Some("http://localhost/sites/7".to_owned()),
        facts: vec![Fact::new("Site", "shop.example.com"), Fact::data("Check", "/up")],
        picture: None,
    }
}

/// A delivery waiting for its job, which the test runs itself.
async fn pending(channel: &Channel) -> laravel::Result<Delivery> {
    create!(Delivery {
        team_id: channel.team_id,
        channel,
        event: EventType::SiteDown,
        title: "shop.example.com is down",
        message: message(),
    })
    .await
}

#[test]
fn delivery_event_names_survive_a_rollback() {
    fn read<T: serde::de::DeserializeOwned>(_: laravel::model::Column<Delivery, T>, name: &str) -> T {
        serde_json::from_value(json!(name)).unwrap()
    }

    for name in ["site_down", "Redis.Nearly_FULL-v2", "  大きい  "] {
        let event = read(Delivery::event, name);
        assert_eq!(json!(event), name);
        let stored: laravel::db::Value = event.into();
        assert_eq!(stored, laravel::db::Value::Text(Some(name.into())));
    }
}

#[laravel::test]
async fn a_newer_event_shows_its_title_and_retries_on_its_saved_channel(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    app.travel_to("2026-12-22T23:00:00Z".parse::<Timestamp>()?);
    let secrets = ChannelSecrets::Webhook {
        url: WEBHOOK_URL.to_owned(),
        signing_secret: SIGNING_SECRET.to_owned(),
    };
    let channel = create!(Channel {
        team_id: team.id,
        kind: ChannelKind::Webhook,
        name: "On call",
        target: "example.com",
        secrets,
        events: vec![EventType::SiteDown],
        min_severity: app::notifications::MinSeverity::Danger,
        quiet_from: Some(Time::strptime("%H:%M", "22:00")?),
        quiet_until: Some(Time::strptime("%H:%M", "07:00")?),
        quiet_holds_down: true,
    })
    .await?;
    let message = Message {
        title: "Redis is nearly full".to_owned(),
        text: "Check the memory limit.".to_owned(),
        severity: Severity::Warning,
        facts: Vec::new(),
        url: None,
        picture: None,
    };
    let id = create!(Delivery {
        team_id: team.id,
        channel: &channel,
        event: EventType::SiteDown,
        title: message.title.clone(),
        message: message.clone(),
    })
    .await?
    .id;
    let name = "Redis.Nearly_FULL-v2";
    laravel::db::query!("UPDATE notification_deliveries SET event = {name} WHERE id = {id}")
        .statement()
        .await?;

    app.get("/notifications")
        .acting_as(&user)
        .await
        .assert_inertia()
        .component("Notifications/Index")
        .equals("channels.0.last_delivery.event", name)
        .equals("deliveries.0.event", name)
        .equals("deliveries.0.title", &message.title);

    {
        let http = client::fake().with(WEBHOOK_URL, 503);
        let delivery = Delivery::find_or_fail(id).await?;
        app.job(DeliverNotification { delivery })
            .await
            .assert_released_after(30.seconds());
        http.assert_sent_count(1);
    }
    let http = client::fake().with(WEBHOOK_URL, 204);
    let delivery = Delivery::find_or_fail(id).await?;
    app.job(DeliverNotification { delivery })
        .attempt(2)
        .await
        .assert_succeeded();
    http.assert_sent_count(1);
    let request = &http.sent()[0];
    assert_eq!(request.header("x-sokmo-event"), Some(name));
    let body = request.data();
    assert_eq!(body["event"], name);
    assert_eq!(body["title"], message.title);
    assert_eq!(body["text"], message.text);
    assert_eq!(body["severity"], "warning");
    app.assert_database_has(
        "notification_deliveries",
        json!({"id": id, "event": name, "status": "sent"}),
    )
    .await;
    Ok(())
}

#[laravel::test]
async fn a_webhook_gets_signed_json(app: Application) -> laravel::Result<()> {
    let channel = webhook_channel(WEBHOOK_URL).await?;
    let delivery = pending(&channel).await?;
    let http = client::fake().with(WEBHOOK_URL, 204).with("*", 500);

    app.job(DeliverNotification {
        delivery: delivery.clone(),
    })
    .await
    .assert_succeeded();

    http.assert_sent_count(1);
    let [request] = http.sent().try_into().map_err(|_| laravel::Error::msg("one request"))?;
    assert_eq!(request.method(), "POST");
    assert_eq!(request.url(), WEBHOOK_URL);
    assert_eq!(request.header("content-type"), Some("application/json"));
    assert_eq!(request.header("x-sokmo-event"), Some("site_down"));
    assert_eq!(
        request.header("x-sokmo-delivery"),
        Some(delivery.id.to_string().as_str())
    );
    sokmo_github::webhook::verify_signature(
        SIGNING_SECRET.as_bytes(),
        request.body(),
        request.header("x-sokmo-signature-256"),
    )
    .map_err(|error| laravel::Error::msg(error.to_string()))?;

    let body = request.data();
    assert_eq!(body["id"], delivery.id);
    assert_eq!(body["event"], "site_down");
    assert_eq!(body["team_id"], channel.team_id);
    assert_eq!(body["title"], "shop.example.com is down");
    assert_eq!(body["severity"], "danger");
    assert_eq!(body["url"], "http://localhost/sites/7");
    assert_eq!(
        body["facts"],
        json!([{ "label": "Site", "value": "shop.example.com" }, { "label": "Check", "value": "/up" }])
    );
    let raw = String::from_utf8_lossy(request.body()).into_owned();
    assert!(!raw.contains(SIGNING_SECRET));

    let delivery = Delivery::find_or_fail(delivery.id).await?;
    assert_eq!(delivery.status, DeliveryStatus::Sent);
    assert_eq!(delivery.attempts, 1);
    assert_eq!(delivery.response_code, Some(204));
    assert_eq!(delivery.error, None);
    assert!(delivery.sent_at.is_some());

    Ok(())
}

#[laravel::test]
async fn slack_discord_and_telegram_get_their_own_formats(app: Application) -> laravel::Result<()> {
    let slack_url = "https://hooks.slack.com/services/T0/B0/slack-token";
    let telegram_url = format!("https://api.telegram.org/bot{TELEGRAM_TOKEN}/sendMessage");
    let http = client::fake()
        .with(slack_url, "ok")
        .with(DISCORD_URL, 204)
        .with(telegram_url.as_str(), json!({ "ok": true }))
        .with("*", 500);

    let slack = channel(
        ChannelKind::Slack,
        ChannelSecrets::Slack {
            url: slack_url.to_owned(),
        },
    )
    .await?;
    let discord = channel(
        ChannelKind::Discord,
        ChannelSecrets::Discord {
            url: DISCORD_URL.to_owned(),
        },
    )
    .await?;
    let telegram_secrets = ChannelSecrets::Telegram {
        bot_token: TELEGRAM_TOKEN.to_owned(),
        chat_id: "-100123".to_owned(),
    };
    let telegram = channel(ChannelKind::Telegram, telegram_secrets).await?;
    for channel in [&slack, &discord, &telegram] {
        let delivery = pending(channel).await?;
        app.job(DeliverNotification { delivery }).await.assert_succeeded();
    }

    http.assert_sent_count(3);
    http.assert_sent(|request| {
        request.url() == slack_url
            && request.data()["text"]
                == "*shop.example.com is down*\nGET /up failed 3 checks in a row &lt;script&gt; &amp; @everyone\n• Site: shop.example.com\n<http://localhost/sites/7|Open in Sokmo>"
    });
    http.assert_sent(|request| {
        let body = request.data();
        request.url() == DISCORD_URL
            && body["username"] == "Sokmo"
            && body["allowed_mentions"] == json!({ "parse": [] })
            && body["embeds"][0]["title"] == "shop.example.com is down"
            && body["embeds"][0]["color"] == 0xda3633
            && body["embeds"][0]["fields"][0]["name"] == "Site"
    });
    http.assert_sent(|request| {
        let body = request.data();
        request.url() == telegram_url
            && body["chat_id"] == "-100123"
            && body["parse_mode"] == "HTML"
            && body["text"]
                == "<b>shop.example.com is down</b>\n\nGET <code>/up</code> failed 3 checks in a row &lt;script&gt; &amp; @everyone\n\nSite: shop.example.com\n\nOpen in Sokmo: http://localhost/sites/7"
    });
    let statuses = Delivery::query().order_by(Delivery::id).pluck(Delivery::status).await?;
    assert_eq!(statuses, [DeliveryStatus::Sent; 3]);

    Ok(())
}

#[laravel::test]
async fn a_long_message_for_telegram_is_cut_between_its_tags(app: Application) -> laravel::Result<()> {
    let url = format!("https://api.telegram.org/bot{TELEGRAM_TOKEN}/sendMessage");
    let http = client::fake().with(url.as_str(), json!({ "ok": true }));
    let telegram = channel(
        ChannelKind::Telegram,
        ChannelSecrets::Telegram {
            bot_token: TELEGRAM_TOKEN.to_owned(),
            chat_id: "-100123".to_owned(),
        },
    )
    .await?;
    let mut delivery = pending(&telegram).await?;
    let mut message = (*delivery.message).clone();
    message.url = Some("https://panel.example.com/sites/7".to_owned());
    message.title = "<".repeat(5_000);
    message.text = "/a&b ".repeat(5_000);
    message.facts = vec![Fact::new(&"L".repeat(500), format!("first {}", "/up,".repeat(500))); 40];
    update!(delivery { message }).await?;
    app.job(DeliverNotification { delivery }).await.assert_succeeded();

    http.assert_sent(|request| {
        let body = request.data();
        let text = body["text"].as_str().unwrap_or_default();
        // What Telegram counts: the text without its tags, and each escaped character as one.
        let mut seen = text.replace("&lt;", "<").replace("&amp;", "&");
        for tag in ["<b>", "</b>", "<code>", "</code>", "</a>"] {
            seen = seen.replace(tag, "");
        }
        text.matches("<code>").count() == text.matches("</code>").count()
            && text.ends_with("Open in Sokmo</a>")
            && text.contains(": first ")
            && text.contains(" more: Open Sokmo")
            && seen.chars().count() < 4_096
    });
    Ok(())
}

#[laravel::test]
async fn an_alert_about_many_outages_names_all_or_counts_the_others(app: Application) -> laravel::Result<()> {
    let slack_url = "https://hooks.slack.com/services/T0/B0/slack-token";
    let telegram_url = format!("https://api.telegram.org/bot{TELEGRAM_TOKEN}/sendMessage");
    let http = client::fake()
        .with(slack_url, "ok")
        .with(DISCORD_URL, 204)
        .with(telegram_url.as_str(), json!({ "ok": true }));
    let slack = ChannelSecrets::Slack {
        url: slack_url.to_owned(),
    };
    let discord = ChannelSecrets::Discord {
        url: DISCORD_URL.to_owned(),
    };
    let telegram = ChannelSecrets::Telegram {
        bot_token: TELEGRAM_TOKEN.to_owned(),
        chat_id: "-100123".to_owned(),
    };
    let channels = [
        channel(ChannelKind::Slack, slack).await?,
        channel(ChannelKind::Discord, discord).await?,
        channel(ChannelKind::Telegram, telegram).await?,
    ];
    // Names that differ only at their end.
    let name = |number: usize| format!("{}-{number:03}", "s".repeat(60));
    for outages in [12, 200] {
        for channel in &channels {
            let mut delivery = pending(channel).await?;
            let mut message = (*delivery.message).clone();
            message.url = Some("https://panel.example.com/notifications".to_owned());
            message.facts = (1..=outages)
                .map(|number| Fact::new(&name(number), "Down for 5 minutes (/up)"))
                .collect();
            update!(delivery { message }).await?;
            app.job(DeliverNotification { delivery }).await.assert_succeeded();
        }
    }

    let sent: Vec<String> = http
        .recorded()
        .iter()
        .map(|(request, _)| request.data().to_string())
        .collect();
    assert_eq!(sent.len(), 6);
    for text in &sent[..3] {
        assert!((1..=12).all(|number| text.contains(&name(number))), "{text}");
        assert!(!text.contains(" more"), "{text}");
    }
    assert!(sent[2].contains("(<code>/up</code>)"), "{}", sent[2]);
    for text in &sent[3..] {
        let named = (1..=200).filter(|number| text.contains(&name(*number))).count();
        assert!(named > 10, "{named}");
        assert!(text.contains(&format!("And {} more", 200 - named)), "{text}");
        assert!(text.contains("https://panel.example.com/notifications"), "{text}");
    }
    let discord: serde_json::Value = serde_json::from_str(&sent[4])?;
    assert_eq!(discord["embeds"][0]["fields"].as_array().map(Vec::len), Some(25));
    Ok(())
}

/// One fact can name many sites, and after quiet hours the text is a list of everything that waited.
#[laravel::test]
async fn a_long_list_in_one_part_of_an_alert_reaches_its_end(app: Application) -> laravel::Result<()> {
    let slack_url = "https://hooks.slack.com/services/T0/B0/slack-token";
    let http = client::fake().with(slack_url, "ok").with(DISCORD_URL, 204);
    let slack = ChannelSecrets::Slack {
        url: slack_url.to_owned(),
    };
    let discord = ChannelSecrets::Discord {
        url: DISCORD_URL.to_owned(),
    };
    let long = |line: &str, count: usize| format!("{}THE END", line.repeat(count));
    for channel in [
        channel(ChannelKind::Slack, slack).await?,
        channel(ChannelKind::Discord, discord).await?,
    ] {
        for (text, facts) in [
            (
                "A server is down.".to_owned(),
                vec![Fact::new("Sites down", long("shop.example.com, ", 50)); 4],
            ),
            (long("22:14 shop.example.com is down\n", 85), Vec::new()),
        ] {
            let mut delivery = pending(&channel).await?;
            let mut message = (*delivery.message).clone();
            (message.text, message.facts) = (text, facts);
            update!(delivery { message }).await?;
            app.job(DeliverNotification { delivery }).await.assert_succeeded();
        }
    }
    http.assert_sent_count(4);
    for (request, _) in http.recorded() {
        let sent = request.data().to_string();
        // Four lists, as in a daily summary, or one long text.
        let lists = if sent.contains("Sites down") { 4 } else { 1 };
        assert_eq!(sent.matches("THE END").count(), lists, "{sent}");
    }
    Ok(())
}

fn with_mailer() -> Application {
    app::testing::configure()
        .with_envs([("MAIL_MAILER", "resend"), ("RESEND_API_KEY", "re_test")])
        .create()
}

async fn email_channel() -> laravel::Result<Channel> {
    let address = "ops@example.com".to_owned();
    channel(ChannelKind::Email, ChannelSecrets::Email { address }).await
}

#[laravel::test]
async fn email_without_a_mail_server_fails_at_once_and_is_never_held_or_sent(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let mut channel = email_channel().await?;
    app.travel_to("2026-12-22T23:00:00Z".parse::<Timestamp>()?);
    update!(channel {
        quiet_from: Some(Time::strptime("%H:%M", "22:00")?),
        quiet_until: Some(Time::strptime("%H:%M", "07:00")?),
        quiet_holds_down: true,
    })
    .await?;
    let delivery = pending(&channel).await?;

    app.job(DeliverNotification {
        delivery: delivery.clone(),
    })
    .await
    .assert_succeeded();

    mail.assert_nothing_sent();
    let delivery = Delivery::find_or_fail(delivery.id).await?;
    assert_eq!(delivery.status, DeliveryStatus::Failed);
    assert_eq!(delivery.error.as_deref(), Some(NO_MAIL_SERVER));
    assert_eq!(delivery.sent_at, None);
    Ok(())
}

#[laravel::test(app = with_mailer)]
async fn a_newer_event_that_missed_the_queue_uses_its_own_severity_in_email(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let channel = email_channel().await?;
    let delivery = pending(&channel).await?;
    let id = delivery.id;
    laravel::db::query!("UPDATE notification_deliveries SET event = 'from_a_newer_panel' WHERE id = {id}")
        .statement()
        .await?;
    let mut other = message();
    other.title = "blog.example.com is down".to_owned();
    let neighbour = create!(Delivery {
        team_id: channel.team_id,
        channel: &channel,
        event: EventType::SiteDown,
        title: &other.title,
        message: other.clone(),
    })
    .await?;
    app.travel(11.minutes());
    app::actions::recovery::recover_lost_runs().await?;

    mail.assert_sent_where::<AlertEmail>(|sent| {
        sent.subject() == delivery.title && sent.html().is_some_and(|html| html.contains("Problem,"))
    });
    assert_eq!(Delivery::find_or_fail(id).await?.status, DeliveryStatus::Sent);
    app.assert_database_has("notification_deliveries", json!({"id":id,"event":"from_a_newer_panel"}))
        .await;
    assert_eq!(Delivery::find_or_fail(neighbour.id).await?.status, DeliveryStatus::Sent);
    mail.assert_sent_times::<AlertEmail>(2);
    Ok(())
}

/// The panel went back to the version before, which does not know the event.
#[laravel::test(app = with_mailer)]
async fn an_owed_message_of_a_newer_panel_reaches_the_channels_that_chose_it(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let channel = email_channel().await?;
    let (id, team_id) = (channel.id, channel.team_id);
    let other = create!(Channel {
        team_id,
        name: "Everything else",
        target: "",
        kind: ChannelKind::Email,
        secrets: channel.secrets.clone(),
        events: channel.events.clone(),
    })
    .await?;
    laravel::db::query!(r#"UPDATE notification_channels SET events = '["from_a_newer_panel"]' WHERE id = {id}"#)
        .statement()
        .await?;
    let owe = async || {
        let notice = app::notifications::Notice {
            team_id,
            event: EventType::SiteDown,
            also: None,
            message: message(),
        };
        create!(OwedNotice {
            team_id,
            notice: Json(notice.into())
        })
        .await
    };
    let first = owe().await?.id.cast_signed();
    let names = json!({"event":"from_a_newer_panel", "also":"another_one"}).to_string();
    laravel::db::query!("UPDATE owed_notices SET notice = notice || {names}::jsonb WHERE id = {first}")
        .update()
        .await?;
    owe().await?;

    app::actions::recovery::recover_lost_runs().await?;

    mail.assert_sent_times::<AlertEmail>(2);
    let deliveries = Delivery::query().order_by(Delivery::id).get().await?;
    let [delivery, neighbour] = &deliveries[..] else {
        panic!("two deliveries, got {}", deliveries.len());
    };
    assert_ne!(delivery.channel_id, other.id);
    assert_eq!(delivery.status, DeliveryStatus::Sent);
    assert!(delivery.event.known().is_none());
    assert_eq!(neighbour.channel_id, other.id);
    assert_eq!(neighbour.event, EventType::SiteDown);
    assert_eq!(neighbour.status, DeliveryStatus::Sent);
    app.assert_database_has(
        "notification_deliveries",
        json!({
            "channel_id": id, "event":"from_a_newer_panel", "status":"sent"
        }),
    )
    .await;
    let saved = laravel::db::query!("SELECT events FROM notification_channels WHERE id = {id}")
        .scalar::<Json<serde_json::Value>>()
        .await?
        .unwrap();
    assert_eq!(saved.0, json!(["from_a_newer_panel"]));
    assert_eq!(OwedNotice::query().count().await?, 0);
    Ok(())
}

#[laravel::test(app = with_mailer)]
async fn an_email_channel_sends_mail_with_plain_text_beside_it(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let _http = client::fake().with("*", 500);
    let channel = email_channel().await?;
    let delivery = pending(&channel).await?;

    app.job(DeliverNotification {
        delivery: delivery.clone(),
    })
    .await
    .assert_succeeded();

    mail.assert_sent_times::<AlertEmail>(1);
    mail.assert_sent_where::<AlertEmail>(|sent| {
        sent.has_to("ops@example.com")
            && sent.to().len() == 1
            && sent.subject() == "shop.example.com is down"
            && sent.text().is_some_and(|text| {
                text.contains("Site: shop.example.com") && text.contains("http://localhost/sites/7")
            })
    });
    let delivery = Delivery::find_or_fail(delivery.id).await?;
    assert_eq!(delivery.status, DeliveryStatus::Sent);
    assert_eq!(delivery.response_code, None);

    Ok(())
}

#[laravel::test]
async fn a_server_error_is_retried_with_backoff(app: Application) -> laravel::Result<()> {
    let channel = webhook_channel(WEBHOOK_URL).await?;
    let delivery = pending(&channel).await?;
    let http = client::fake().with(WEBHOOK_URL, 503).with("*", 500);

    app.job(DeliverNotification {
        delivery: delivery.clone(),
    })
    .await
    .assert_released_after(30.seconds());
    let after_first = Delivery::find_or_fail(delivery.id).await?;
    assert_eq!(after_first.status, DeliveryStatus::Retrying);
    assert_eq!(after_first.attempts, 1);
    assert_eq!(after_first.response_code, Some(503));
    assert_eq!(after_first.error.as_deref(), Some("The channel answered 503."));

    app.job(DeliverNotification {
        delivery: delivery.clone(),
    })
    .attempt(3)
    .await
    .assert_released_after(10.minutes());

    app.job(DeliverNotification {
        delivery: delivery.clone(),
    })
    .attempt(5)
    .await
    .assert_succeeded();
    let last = Delivery::find_or_fail(delivery.id).await?;
    assert_eq!(last.status, DeliveryStatus::Failed);
    assert_eq!(last.attempts, 5);
    http.assert_sent_count(3);

    Ok(())
}

#[laravel::test]
async fn a_message_that_is_queued_twice_is_sent_once(app: Application) -> laravel::Result<()> {
    let channel = webhook_channel(WEBHOOK_URL).await?;
    let delivery = pending(&channel).await?;
    let http = client::fake().with(WEBHOOK_URL, 503).with("*", 500);
    let job = || DeliverNotification {
        delivery: delivery.clone(),
    };

    app.job(job()).await.assert_released_after(30.seconds());
    app.job(job()).await.assert_succeeded();
    http.assert_sent_count(1);
    // Its own next attempt still counts.
    app.job(job()).attempt(2).await.assert_released_after(2.minutes());
    http.assert_sent_count(2);
    Ok(())
}

#[laravel::test]
async fn a_refused_request_is_not_retried(app: Application) -> laravel::Result<()> {
    let channel = webhook_channel(WEBHOOK_URL).await?;
    let delivery = pending(&channel).await?;
    let http = client::fake().with(WEBHOOK_URL, 404).with("*", 500);

    app.job(DeliverNotification {
        delivery: delivery.clone(),
    })
    .await
    .assert_succeeded();

    let delivery = Delivery::find_or_fail(delivery.id).await?;
    assert_eq!(delivery.status, DeliveryStatus::Failed);
    assert_eq!(delivery.attempts, 1);
    assert_eq!(delivery.response_code, Some(404));
    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test]
async fn a_connection_failure_is_retried_without_leaking_the_url(app: Application) -> laravel::Result<()> {
    let channel = channel(
        ChannelKind::Discord,
        ChannelSecrets::Discord {
            url: DISCORD_URL.to_owned(),
        },
    )
    .await?;
    let delivery = pending(&channel).await?;
    let _http = client::fake()
        .with(DISCORD_URL, client::failed_connection())
        .with("*", 500);

    app.job(DeliverNotification {
        delivery: delivery.clone(),
    })
    .await
    .assert_released_after(30.seconds());

    let delivery = Delivery::find_or_fail(delivery.id).await?;
    assert_eq!(delivery.status, DeliveryStatus::Retrying);
    assert_eq!(delivery.response_code, None);
    let error = delivery.error.unwrap_or_default();
    assert!(!error.is_empty());
    assert!(!error.contains("discord-token-abc"), "{error}");

    Ok(())
}

#[laravel::test]
async fn a_sent_delivery_is_not_sent_again(app: Application) -> laravel::Result<()> {
    let channel = webhook_channel(WEBHOOK_URL).await?;
    let delivery = pending(&channel).await?;
    let http = client::fake().with(WEBHOOK_URL, 200).with("*", 500);

    app.job(DeliverNotification {
        delivery: delivery.clone(),
    })
    .await
    .assert_succeeded();
    app.job(DeliverNotification { delivery })
        .attempt(2)
        .await
        .assert_succeeded();

    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test]
async fn a_webhook_into_the_panels_network_is_never_sent(app: Application) -> laravel::Result<()> {
    let http = client::fake().with("*", 200);

    for url in [
        "http://127.0.0.1:6379/",
        "http://169.254.169.254/latest/meta-data/",
        "http://[fd00::1]/hook",
        "http://localhost:8000/hook",
    ] {
        let channel = webhook_channel(url).await?;
        let delivery = pending(&channel).await?;

        app.job(DeliverNotification {
            delivery: delivery.clone(),
        })
        .await
        .assert_succeeded();

        let delivery = Delivery::find_or_fail(delivery.id).await?;
        assert_eq!(delivery.status, DeliveryStatus::Failed, "{url}");
        assert_eq!(
            delivery.error.as_deref(),
            Some("Sokmo doesn't send webhooks to private or local addresses.")
        );
    }

    http.assert_nothing_sent();

    Ok(())
}

fn private_urls_allowed() -> Application {
    app::testing::configure()
        .with_env("SOKMO_NOTIFY_ALLOW_PRIVATE_URLS", "true")
        .create()
}

#[laravel::test(app = private_urls_allowed)]
async fn the_config_flag_lets_webhooks_reach_private_addresses(app: Application) -> laravel::Result<()> {
    let url = "http://10.0.0.5:9000/hook";
    let http = client::fake().with(url, 200).with("*", 500);
    let channel = webhook_channel(url).await?;
    let delivery = pending(&channel).await?;

    app.job(DeliverNotification {
        delivery: delivery.clone(),
    })
    .await
    .assert_succeeded();

    http.assert_sent(|request| request.url() == url);
    assert_eq!(Delivery::find_or_fail(delivery.id).await?.status, DeliveryStatus::Sent);

    Ok(())
}

/// Answers with this status and a body that has no end.
fn endless(status: &'static str) -> String {
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/hook", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.read(&mut [0; 4096]);
            let _ = write!(stream, "HTTP/1.1 {status}\r\nconnection: close\r\n\r\n");
            while stream.write_all(b"{\"a\":0}\n").is_ok() {
                std::thread::sleep(std::time::Duration::from_micros(100));
            }
        }
    });
    url
}

#[laravel::test(app = private_urls_allowed)]
async fn a_long_answer_is_not_read_to_its_end(app: Application) -> laravel::Result<()> {
    for (status, ends) in [
        ("200 OK", DeliveryStatus::Sent),
        ("404 Not Found", DeliveryStatus::Failed),
    ] {
        let channel = webhook_channel(&endless(status)).await?;
        let delivery = pending(&channel).await?;
        let began = std::time::Instant::now();
        app.job(DeliverNotification {
            delivery: delivery.clone(),
        })
        .await
        .assert_succeeded();
        // It does not wait for the timeout of ten seconds.
        assert!(began.elapsed().as_secs() < 5, "{status}");
        let delivery = Delivery::find_or_fail(delivery.id).await?;
        assert_eq!(delivery.status, ends);
        assert_eq!(delivery.response_code, status[..3].parse().ok());
    }
    Ok(())
}

#[test]
fn only_public_addresses_count_as_public() {
    let public = ["203.0.113.50", "8.8.8.8", "2606:4700:4700::1111"];
    let private = [
        "127.0.0.1",
        "10.1.2.3",
        "172.16.0.1",
        "192.168.0.1",
        "169.254.169.254",
        "100.64.0.1",
        "0.0.0.0",
        "255.255.255.255",
        "224.0.0.1",
        "::1",
        "::",
        "fd12:3456::1",
        "fe80::1",
        "::ffff:127.0.0.1",
        "64:ff9b::a00:1",
        "2002:c0a8:0101::1",
    ];

    for ip in public {
        assert!(
            is_public_ip(ip.parse::<IpAddr>().unwrap_or(IpAddr::from([0, 0, 0, 0]))),
            "{ip}"
        );
    }
    for ip in private {
        assert!(
            !is_public_ip(ip.parse::<IpAddr>().unwrap_or(IpAddr::from([8, 8, 8, 8]))),
            "{ip}"
        );
    }
}

#[laravel::test(app = with_mailer)]
async fn every_channel_links_to_the_failed_command_after_going_live(_app: Application) -> laravel::Result<()> {
    use app::actions::deploy_news::{Stopped, tell};
    use app::models::{DeploymentStatus, DeploymentStep, StepStatus};

    let (_, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    let slack = "https://hooks.slack.com/services/T0/B0/deploy";
    let telegram = format!("https://api.telegram.org/bot{TELEGRAM_TOKEN}/sendMessage");
    let http = client::fake()
        .with(WEBHOOK_URL, 204)
        .with(slack, "ok")
        .with(DISCORD_URL, 204)
        .with(telegram.as_str(), json!({ "ok": true }))
        .with("*", 500);
    let mail = mail::fake();
    for (kind, secrets) in [
        (ChannelKind::Slack, ChannelSecrets::Slack { url: slack.into() }),
        (
            ChannelKind::Discord,
            ChannelSecrets::Discord {
                url: DISCORD_URL.into(),
            },
        ),
        (
            ChannelKind::Telegram,
            ChannelSecrets::Telegram {
                bot_token: TELEGRAM_TOKEN.into(),
                chat_id: "-100123".into(),
            },
        ),
        (
            ChannelKind::Webhook,
            ChannelSecrets::Webhook {
                url: WEBHOOK_URL.into(),
                signing_secret: SIGNING_SECRET.into(),
            },
        ),
        (
            ChannelKind::Email,
            ChannelSecrets::Email {
                address: "ops@example.com".into(),
            },
        ),
    ] {
        create!(Channel {
            team_id: team.id,
            kind,
            name: format!("{kind:?}"),
            target: "",
            secrets,
            events: vec![EventType::DeploySucceeded],
        })
        .await?;
    }

    for stopped in [Some(Stopped::default()), None] {
        let mut deploy = support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
        update!(deploy {
            finished_at: laravel::now()
        })
        .await?;
        for (position, key, status) in [(1, "download", StepStatus::Ok), (10, "after_live", StepStatus::Failed)] {
            create!(DeploymentStep {
                deployment_id: deploy.id,
                position,
                key,
                label: key,
                command: "",
                status,
            })
            .await?;
        }
        tell(deploy.id, stopped).await?;

        let link = format!("/deployments/{}#step-10", deploy.public_id);
        let warns = |text: &str| text.contains("The command that runs after going live failed") && text.contains(&link);
        for url in [WEBHOOK_URL, slack, DISCORD_URL, telegram.as_str()] {
            http.assert_sent(|request| request.url() == url && warns(&request.data().to_string()));
        }
        mail.assert_sent_where::<AlertEmail>(|sent| sent.text().is_some_and(warns) && sent.html().is_some_and(warns));
    }
    Ok(())
}
