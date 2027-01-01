//! Settings → Notifications: the page, and adding, changing, removing and testing channels.

use crate::support;

use app::notifications::{
    AlertEmail, Channel, ChannelKind, ChannelSecrets, Delivery, DeliveryStatus, EventType, NO_MAIL_SERVER,
};
use laravel::http::client;
use laravel::mail;
use laravel::model::create;
use laravel::testing::prelude::*;

const SLACK_URL: &str = "https://hooks.slack.com/services/T000/B000/slack-token-xyz";
const WEBHOOK_URL: &str = "https://203.0.113.50/hooks/sokmo";

async fn slack_channel(team_id: u64, events: Vec<EventType>) -> laravel::Result<Channel> {
    let secrets = ChannelSecrets::Slack {
        url: SLACK_URL.to_owned(),
    };
    create!(Channel {
        team_id,
        kind: ChannelKind::Slack,
        name: "Ops room",
        target: "hooks.slack.com/…",
        secrets,
        events,
    })
    .await
}

fn stored_secrets(channel_id: u64) -> impl Future<Output = laravel::Result<Option<String>>> {
    laravel::db::table("notification_channels")
        .filter(laravel::db::col("id").eq(channel_id))
        .value("secrets")
}

#[laravel::test]
async fn the_page_lists_channels_event_types_and_recent_deliveries(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let channel = slack_channel(team.id, vec![EventType::SiteDown, EventType::DeployFailed]).await?;
    let delivery = create!(Delivery {
        team_id: team.id,
        channel: &channel,
        event: EventType::SiteDown,
        title: "shop.example.com is down",
        message: app::notifications::test_message("Ops room"),
        status: DeliveryStatus::Failed,
        attempts: 5i16,
        response_code: Some(500),
        error: Some("The channel answered 500."),
    })
    .await?;
    let (_, other_team) = support::owner().await?;
    slack_channel(other_team.id, vec![EventType::SiteDown]).await?;

    let response = support::assert_page_hides(&app, &user, "/notifications", &[SLACK_URL, "slack-token-xyz"]).await;
    let page = response.assert_inertia();
    page.component("Notifications/Index")
        .equals("can_manage", true)
        .has_count("channels", 1)
        .first("channels", |row| {
            row.equals("id", channel.id)
                .equals("type", "slack")
                .equals("name", "Ops room")
                .equals("target", "hooks.slack.com/…")
                .equals("events", json!(["site_down", "deploy_failed"]))
                .equals("min_severity", "all")
                .equals("time_zone", "UTC")
                .equals("quiet_from", ())
                .equals("quiet_until", ())
                .equals("quiet_holds_down", false)
                .equals("digest_at", ())
                .equals("escalate_after", ())
                .missing("secrets")
                .missing("url")
                .has("created_at")
                .scope("last_delivery", |last| {
                    last.equals("id", delivery.id)
                        .equals("event", "site_down")
                        .equals("status", "failed")
                        .equals("attempts", 5)
                        .equals("response_code", 500)
                        .equals("error", "The channel answered 500.")
                        .has("created_at")
                })
        })
        .has_count("event_types", 29)
        .equals("event_types.28.value", "certificate_ends_soon")
        .equals("event_types.28.label", "Certificate ends soon")
        .equals("event_types.28.level", "warning")
        .equals("event_types.28.default", true)
        .equals("event_types.10.value", "server_down")
        .equals("event_types.10.default", true)
        .equals("event_types.11.value", "server_recovered")
        .equals("event_types.12.value", "service_stopped")
        .equals("event_types.13.value", "database_down")
        .equals("event_types.13.default", true)
        .equals("event_types.14.value", "database_recovered")
        .equals("event_types.15.value", "cpu_high")
        .equals("event_types.15.default", true)
        .equals("event_types.16.value", "cpu_recovered")
        .equals("event_types.17.value", "memory_high")
        .equals("event_types.18.value", "memory_recovered")
        .equals("event_types.19.value", "disk_low")
        .equals("event_types.20.value", "disk_recovered")
        .equals("event_types.26.value", "redis_full")
        .equals("event_types.26.default", true)
        .equals("event_types.26.level", "warning")
        .equals("event_types.2.value", "scheduler_stopped")
        .equals("event_types.2.label", "Scheduler stopped")
        .equals("event_types.2.default", true)
        .first("event_types", |event| {
            event
                .equals("value", "site_down")
                .equals("label", "Site down")
                .has("description")
                .equals("default", true)
                .equals("level", "danger")
        })
        .has_count("channel_types", 5)
        .has_count("deliveries", 1)
        .first("deliveries", |row| {
            row.equals("id", delivery.id)
                .equals("channel_id", channel.id)
                .equals("channel_name", "Ops room")
                .equals("channel_type", "slack")
                .equals("event", "site_down")
                .equals("title", "shop.example.com is down")
                .equals("status", "failed")
                .equals("attempts", 5)
                .equals("response_code", 500)
                .has("error")
                .missing("sent_at")
                .has("created_at")
        });

    Ok(())
}

#[laravel::test]
async fn viewers_see_the_page_but_cannot_change_channels(app: Application) -> laravel::Result<()> {
    let (viewer, team) = support::member(app::models::TeamRole::Viewer).await?;
    let channel = slack_channel(team.id, vec![EventType::SiteDown]).await?;

    app.get("/notifications")
        .acting_as(&viewer)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("can_manage", false)
        .has_count("channels", 1);

    app.post("/notifications/channels")
        .acting_as(&viewer)
        .form([
            ("type", "email"),
            ("name", "Me"),
            ("events[]", "site_down"),
            ("email", "me@example.com"),
        ])
        .await
        .assert_forbidden();
    app.patch(format!("/notifications/channels/{}", channel.id))
        .acting_as(&viewer)
        .form([("name", "Renamed")])
        .await
        .assert_forbidden();
    app.delete(format!("/notifications/channels/{}", channel.id))
        .acting_as(&viewer)
        .await
        .assert_forbidden();
    app.post(format!("/notifications/channels/{}/test", channel.id))
        .acting_as(&viewer)
        .await
        .assert_forbidden();

    app.assert_database_count("notification_channels", 1).await;
    app.assert_database_empty("notification_deliveries").await;
    assert_eq!(Channel::find_or_fail(channel.id).await?.name, "Ops room");

    Ok(())
}

#[laravel::test]
async fn another_teams_channel_is_not_found(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    let http = client::fake().with(SLACK_URL, "ok").with("*", 500);
    let (manager, other_team) = support::owner().await?;
    let theirs = slack_channel(other_team.id, vec![EventType::SiteDown]).await?;

    app.patch(format!("/notifications/channels/{}", theirs.id))
        .acting_as(&owner)
        .form([("name", "Mine now")])
        .await
        .assert_not_found();
    app.delete(format!("/notifications/channels/{}", theirs.id))
        .acting_as(&owner)
        .await
        .assert_not_found();
    app.post(format!("/notifications/channels/{}/test", theirs.id))
        .acting_as(&owner)
        .await
        .assert_not_found();

    let saved = Channel::find_or_fail(theirs.id).await?;
    assert_eq!(saved.name, theirs.name);
    assert_eq!(saved.updated_at, theirs.updated_at);
    app.assert_database_empty("notification_deliveries").await;
    http.assert_sent_count(0);
    let path = format!("/notifications/channels/{}", theirs.id);
    app.patch(&path)
        .acting_as(&manager)
        .form([("name", "Mine now")])
        .await
        .assert_redirect_to("/notifications");
    assert_eq!(Channel::find_or_fail(theirs.id).await?.name, "Mine now");
    app.post(format!("{path}/test"))
        .acting_as(&manager)
        .await
        .assert_redirect_to("/notifications");
    http.assert_sent_count(1);
    app.delete(&path)
        .acting_as(&manager)
        .await
        .assert_redirect_to("/notifications");
    app.assert_model_missing(&theirs).await;

    Ok(())
}

/// After an update went back, the panel can find the name of an event that only the newer one knows.
#[laravel::test]
async fn an_event_of_a_newer_version_is_left_out_and_kept(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let channel = slack_channel(team.id, vec![EventType::SiteDown]).await?;
    let stored = || {
        laravel::db::table("notification_channels")
            .filter(laravel::db::col("id").eq(channel.id))
            .value::<laravel::db::Json<serde_json::Value>>("events")
    };
    laravel::db::query!(r#"UPDATE notification_channels SET events = '["from_a_newer_version", "site_down"]'"#)
        .statement()
        .await?;

    app.get("/notifications")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("channels.0.events", json!(["site_down"]));
    app.patch(format!("/notifications/channels/{}", channel.id))
        .acting_as(&user)
        .json(json!({ "name": "Night shift" }))
        .await
        .assert_redirect();
    assert_eq!(stored().await?.unwrap().0, json!(["from_a_newer_version", "site_down"]));
    app.patch(format!("/notifications/channels/{}", channel.id))
        .acting_as(&user)
        .json(json!({ "events": ["deploy_failed"] }))
        .await
        .assert_redirect();
    assert_eq!(
        stored().await?.unwrap().0,
        json!(["deploy_failed", "from_a_newer_version"])
    );
    Ok(())
}

#[laravel::test]
async fn a_slack_channel_is_stored_encrypted(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;

    app.post("/notifications/channels")
        .acting_as(&user)
        .form([
            ("type", "slack"),
            ("name", "Ops room"),
            ("events[]", "site_down"),
            ("events[]", "deploy_rolled_back"),
            ("url", SLACK_URL),
        ])
        .await
        .assert_redirect_to("/notifications");

    let channel = Channel::first_where(Channel::team_id.eq(team.id))
        .await?
        .or_abort(404)?;
    assert_eq!(channel.kind, ChannelKind::Slack);
    assert_eq!(channel.name, "Ops room");
    assert_eq!(channel.target, "hooks.slack.com/…");
    assert_eq!(*channel.events, [EventType::SiteDown, EventType::DeployRolledBack]);
    assert!(
        *channel.secrets
            == ChannelSecrets::Slack {
                url: SLACK_URL.to_owned()
            }
    );
    let stored = stored_secrets(channel.id).await?.unwrap_or_default();
    assert!(!stored.is_empty() && !stored.contains("slack-token-xyz") && !stored.contains("hooks.slack.com"));
    app.assert_database_has(
        "audit_logs",
        json!({ "action": "notification_channel.create", "target": "Ops room", "actor_name": user.name }),
    )
    .await;

    Ok(())
}

#[laravel::test]
async fn a_webhook_gets_a_signing_secret_shown_once(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;

    let created = app
        .post("/notifications/channels")
        .acting_as(&user)
        .form([
            ("type", "webhook"),
            ("name", "Pager"),
            ("events[]", "site_down"),
            ("url", WEBHOOK_URL),
        ])
        .await;
    created.assert_redirect_to("/notifications");

    let channel = Channel::first_where(Channel::team_id.eq(team.id))
        .await?
        .or_abort(404)?;
    let signing_secret = channel.secrets.signing_secret().unwrap_or_default().to_owned();
    assert!(signing_secret.starts_with("whsec_") && signing_secret.len() > 40);
    assert_eq!(channel.target, "https://203.0.113.50/…");

    let shown = app
        .get("/notifications")
        .acting_as(&user)
        .with_cookies_from(&created)
        .await;
    let page = shown.assert_ok().assert_inertia();
    let flashed = page
        .page()
        .flash
        .get("secret")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_owned();
    assert_eq!(flashed, signing_secret);
    page.has_flash("success");

    app.get("/notifications")
        .acting_as(&user)
        .with_cookies_from(&shown)
        .await
        .assert_ok()
        .assert_dont_see(&signing_secret)
        .assert_inertia()
        .missing_flash("secret");

    Ok(())
}

#[laravel::test]
async fn webhooks_to_private_and_local_addresses_are_refused(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;

    for url in [
        "http://127.0.0.1:8080/hook",
        "http://10.0.0.5/hook",
        "http://169.254.169.254/latest/meta-data",
        "http://[::1]/hook",
        "http://[::ffff:192.168.1.1]/hook",
        "http://localhost/hook",
        "http://metadata.google.internal/hook",
        "http://redis:6379/",
        "ftp://example.com/hook",
        "https://user:pass@example.com/hook",
    ] {
        app.post("/notifications/channels")
            .acting_as(&user)
            .from("/notifications")
            .form([
                ("type", "webhook"),
                ("name", "Sneaky"),
                ("events[]", "site_down"),
                ("url", url),
            ])
            .await
            .assert_redirect_back_with_errors(&["url"]);
    }

    app.assert_database_empty("notification_channels").await;

    Ok(())
}

fn private_urls_allowed() -> Application {
    app::testing::configure()
        .with_env("SOKMO_NOTIFY_ALLOW_PRIVATE_URLS", "true")
        .create()
}

#[laravel::test(app = private_urls_allowed)]
async fn the_config_flag_allows_private_webhooks(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;

    app.post("/notifications/channels")
        .acting_as(&user)
        .form([
            ("type", "webhook"),
            ("name", "LAN"),
            ("events[]", "site_down"),
            ("url", "http://10.0.0.5/hook"),
        ])
        .await
        .assert_redirect_to("/notifications");

    let channel = Channel::first_where(Channel::team_id.eq(team.id))
        .await?
        .or_abort(404)?;
    assert_eq!(channel.target, "http://10.0.0.5/…");

    Ok(())
}

#[laravel::test]
async fn each_type_checks_its_own_fields(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let post = |fields: Vec<(&'static str, &'static str)>| {
        let mut form = vec![("name", "Alerts"), ("events[]", "site_down")];
        form.extend(fields);
        app.post("/notifications/channels")
            .acting_as(&user)
            .from("/notifications")
            .form(form)
    };

    post(vec![
        ("type", "slack"),
        ("url", "https://hooks.slack.com.evil.example/services/x"),
    ])
    .await
    .assert_redirect_back_with_errors(&["url"]);
    post(vec![
        ("type", "slack"),
        ("url", "http://hooks.slack.com/services/T0/B0/x"),
    ])
    .await
    .assert_redirect_back_with_errors(&["url"]);
    post(vec![("type", "discord"), ("url", "https://discord.com/channels/1/2")])
        .await
        .assert_redirect_back_with_errors(&["url"]);
    post(vec![("type", "telegram")])
        .await
        .assert_redirect_back_with_errors(&["bot_token", "chat_id"]);
    post(vec![
        ("type", "telegram"),
        ("bot_token", "not-a-token"),
        ("chat_id", "../../etc"),
    ])
    .await
    .assert_redirect_back_with_errors(&["bot_token", "chat_id"]);
    post(vec![("type", "email"), ("email", "not-an-address")])
        .await
        .assert_redirect_back_with_errors(&["email"]);
    post(vec![("type", "pigeon"), ("url", SLACK_URL)])
        .await
        .assert_redirect_back_with_errors(&["type"]);

    app.post("/notifications/channels")
        .acting_as(&user)
        .from("/notifications")
        .form([
            ("type", "email"),
            ("name", "Me"),
            ("events[]", "test"),
            ("email", "me@example.com"),
        ])
        .await
        .assert_redirect_back_with_errors(&["events"]);
    app.post("/notifications/channels")
        .acting_as(&user)
        .from("/notifications")
        .form([("type", "email"), ("name", "Me"), ("email", "me@example.com")])
        .await
        .assert_redirect_back_with_errors(&["events"]);

    app.assert_database_empty("notification_channels").await;

    Ok(())
}

#[laravel::test]
async fn telegram_and_email_channels_are_saved(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let token = "123456789:AAH-telegram_token_with_enough_chars_00";

    app.post("/notifications/channels")
        .acting_as(&user)
        .form([
            ("type", "telegram"),
            ("name", "Phone"),
            ("events[]", "site_down"),
            ("bot_token", token),
            ("chat_id", "-1001234567890"),
        ])
        .await
        .assert_redirect_to("/notifications");
    app.post("/notifications/channels")
        .acting_as(&user)
        .form([
            ("type", "email"),
            ("name", "Inbox"),
            ("events[]", "deploy_failed"),
            ("email", "ops@example.com"),
        ])
        .await
        .assert_redirect_to("/notifications");

    let channels = Channel::query()
        .filter(Channel::team_id.eq(team.id))
        .order_by(Channel::id)
        .get()
        .await?;
    assert_eq!(channels.len(), 2);
    assert_eq!(channels[0].target, "Telegram chat -1001234567890");
    assert!(
        *channels[0].secrets
            == ChannelSecrets::Telegram {
                bot_token: token.to_owned(),
                chat_id: "-1001234567890".to_owned()
            }
    );
    assert_eq!(channels[1].target, "ops@example.com");
    assert!(
        !stored_secrets(channels[0].id)
            .await?
            .unwrap_or_default()
            .contains("AAH-telegram")
    );

    Ok(())
}

#[laravel::test]
async fn renaming_and_resubscribing_keeps_the_destination(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let channel = slack_channel(team.id, vec![EventType::SiteDown]).await?;

    app.patch(format!("/notifications/channels/{}", channel.id))
        .acting_as(&user)
        .form([
            ("name", "Night shift"),
            ("events[]", "deploy_failed"),
            ("events[]", "agent_deploy"),
        ])
        .await
        .assert_redirect_to("/notifications");

    let channel = Channel::find_or_fail(channel.id).await?;
    assert_eq!(channel.name, "Night shift");
    assert_eq!(*channel.events, [EventType::DeployFailed, EventType::AgentDeploy]);
    assert!(
        *channel.secrets
            == ChannelSecrets::Slack {
                url: SLACK_URL.to_owned()
            }
    );

    app.patch(format!("/notifications/channels/{}", channel.id))
        .acting_as(&user)
        .form([("url", "https://hooks.slack.com/services/T111/B222/new-token")])
        .await
        .assert_redirect_to("/notifications");

    let channel = Channel::find_or_fail(channel.id).await?;
    assert_eq!(channel.name, "Night shift");
    assert!(
        *channel.secrets
            == ChannelSecrets::Slack {
                url: "https://hooks.slack.com/services/T111/B222/new-token".to_owned()
            }
    );

    app.patch(format!("/notifications/channels/{}", channel.id))
        .acting_as(&user)
        .from("/notifications")
        .form([("url", "https://evil.example/services/x")])
        .await
        .assert_redirect_back_with_errors(&["url"]);

    Ok(())
}

#[laravel::test]
async fn rotating_a_webhook_secret_replaces_it(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let secrets = ChannelSecrets::Webhook {
        url: WEBHOOK_URL.to_owned(),
        signing_secret: "whsec_old".to_owned(),
    };
    let channel = create!(Channel {
        team_id: team.id,
        kind: ChannelKind::Webhook,
        name: "Pager",
        target: "https://203.0.113.50/…",
        secrets,
        events: vec![EventType::SiteDown],
    })
    .await?;

    app.patch(format!("/notifications/channels/{}", channel.id))
        .acting_as(&user)
        .form([("name", "Pager 2")])
        .await
        .assert_redirect_to("/notifications");
    let kept = Channel::find_or_fail(channel.id).await?;
    assert_eq!(kept.secrets.signing_secret(), Some("whsec_old"));

    let rotated = app
        .patch(format!("/notifications/channels/{}", channel.id))
        .acting_as(&user)
        .form([("rotate_secret", "1")])
        .await;
    rotated.assert_redirect_to("/notifications");

    let channel = Channel::find_or_fail(channel.id).await?;
    let secret = channel.secrets.signing_secret().unwrap_or_default().to_owned();
    assert!(secret.starts_with("whsec_") && secret != "whsec_old");
    let page = app
        .get("/notifications")
        .acting_as(&user)
        .with_cookies_from(&rotated)
        .await;
    let flashed = page
        .assert_inertia()
        .page()
        .flash
        .get("secret")
        .and_then(|value| value.as_str())
        .map(str::to_owned);
    assert_eq!(flashed.as_deref(), Some(secret.as_str()));

    Ok(())
}

#[laravel::test]
async fn removing_a_channel_removes_its_deliveries(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let channel = slack_channel(team.id, vec![EventType::SiteDown]).await?;
    let _http = client::fake().with(SLACK_URL, "ok").with("*", 500);
    app::notifications::deliver(&channel, EventType::Test, &app::notifications::test_message("Ops room")).await?;
    app.assert_database_count("notification_deliveries", 1).await;

    app.delete(format!("/notifications/channels/{}", channel.id))
        .acting_as(&user)
        .await
        .assert_redirect_to("/notifications");

    app.assert_model_missing(&channel).await;
    app.assert_database_empty("notification_deliveries").await;
    app.assert_database_has(
        "audit_logs",
        json!({ "action": "notification_channel.delete", "target": "Ops room" }),
    )
    .await;

    Ok(())
}

#[laravel::test]
async fn the_test_button_sends_a_test_message(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let channel = slack_channel(team.id, vec![EventType::SiteDown]).await?;
    let http = client::fake().with(SLACK_URL, "ok").with("*", 500);

    let sent = app
        .post(format!("/notifications/channels/{}/test", channel.id))
        .acting_as(&user)
        .await;
    sent.assert_redirect_to("/notifications");

    http.assert_sent_count(1);
    http.assert_sent(|request| {
        request.method() == "POST"
            && request.url() == SLACK_URL
            && request.data()["text"]
                .as_str()
                .is_some_and(|text| text.contains("Test message from Sokmo"))
    });
    let delivery = Delivery::first_where(Delivery::channel_id.eq(channel.id))
        .await?
        .or_abort(404)?;
    assert_eq!(delivery.event, EventType::Test);
    assert_eq!(delivery.status, DeliveryStatus::Sent);
    assert_eq!(delivery.attempts, 1);
    assert_eq!(delivery.response_code, Some(200));
    let page = app
        .get("/notifications")
        .acting_as(&user)
        .with_cookies_from(&sent)
        .await;
    // The page follows this one.
    assert_eq!(page.assert_inertia().page().flash["test_delivery"], json!(delivery.id));

    Ok(())
}

async fn email_channel(team_id: u64) -> laravel::Result<Channel> {
    let address = "ops@example.com";
    create!(Channel {
        team_id,
        kind: ChannelKind::Email,
        name: "Inbox",
        target: address,
        secrets: (ChannelSecrets::Email {
            address: address.to_owned()
        }),
        events: vec![EventType::SiteDown],
    })
    .await
}

#[laravel::test]
async fn without_a_mail_server_nothing_claims_that_an_email_was_sent(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let (user, team) = support::owner().await?;
    let saved = app
        .post("/notifications/channels")
        .acting_as(&user)
        .form([
            ("type", "email"),
            ("name", "Inbox"),
            ("events[]", "site_down"),
            ("email", "ops@example.com"),
        ])
        .await;
    app.get("/notifications")
        .acting_as(&user)
        .with_cookies_from(&saved)
        .await
        .assert_inertia()
        .equals("mail_ready", false)
        .flash(
            "success",
            "Saved Inbox. It gets nothing until this panel has a mail server.",
        );

    let channel = Channel::first_where(Channel::team_id.eq(team.id))
        .await?
        .or_abort(404)?;
    let tested = app
        .post(format!("/notifications/channels/{}/test", channel.id))
        .acting_as(&user)
        .await;
    app.get("/notifications")
        .acting_as(&user)
        .with_cookies_from(&tested)
        .await
        .assert_inertia()
        .flash("error", "Nothing was sent to Inbox. This panel has no mail server.")
        .missing_flash("success")
        .first("deliveries", |row| {
            row.equals("status", "failed")
                .equals("error", NO_MAIL_SERVER)
                .missing("sent_at")
                .etc()
        });
    mail.assert_nothing_sent();
    Ok(())
}

fn with_mailer() -> Application {
    app::testing::configure()
        .with_envs([("MAIL_MAILER", "resend"), ("RESEND_API_KEY", "re_test")])
        .create()
}

#[laravel::test(app = with_mailer)]
async fn with_a_mail_server_a_test_email_is_sent(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let (user, team) = support::owner().await?;
    let channel = email_channel(team.id).await?;
    app.post(format!("/notifications/channels/{}/test", channel.id))
        .acting_as(&user)
        .await
        .assert_redirect_to("/notifications");
    app.get("/notifications")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("mail_ready", true)
        .first("deliveries", |row| row.equals("status", "sent").etc());
    mail.assert_sent_times::<AlertEmail>(1);
    Ok(())
}

fn without_debug() -> Application {
    app::testing::configure().with_env("APP_DEBUG", "false").create()
}

#[laravel::test(app = without_debug)]
async fn unreadable_channel_secrets_give_a_generic_server_error(app: Application) -> laravel::Result<()> {
    use laravel::db::{self, col, values};
    let (owner, team) = support::owner().await?;
    let channel = slack_channel(team.id, vec![EventType::SiteDown]).await?;
    let path = "/notifications";
    let initial = app.get(path).acting_as(&owner).await;
    let valid = initial.assert_ok().assert_inertia();
    valid.component("Notifications/Index");
    // Simulate damage to the encrypted column on an otherwise readable channel.
    let damaged = format!("API_KEY={}\nDATABASE_URL={}", support::SECRET, support::DATABASE_URL);
    db::table("notification_channels")
        .filter(col("id").eq(channel.id))
        .update(values! { secrets: damaged })
        .await?;
    let response = app
        .get(path)
        .acting_as(&owner)
        .header("accept", "application/json")
        .await;
    response
        .assert_status(500)
        .assert_exact_json(json!({"message":"Server Error"}));
    let page = app
        .get(path)
        .acting_as(&owner)
        .header("X-Inertia", "true")
        .header("X-Inertia-Version", &valid.page().version)
        .await;
    page.assert_status(500)
        .assert_inertia()
        .component("Error")
        .equals("error.status", 500)
        .equals("error.message", "Server Error");
    let body = page.json();
    support::assert_no_secrets(&body);
    for fragment in [
        "postgres://",
        "postgresql://",
        "APP_KEY",
        "DATABASE_URL",
        "stack trace",
        "backtrace",
        ".rs:",
        "\"trace\"",
    ] {
        assert!(!body.to_string().contains(fragment));
    }
    Ok(())
}
