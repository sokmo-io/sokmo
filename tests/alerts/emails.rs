//! What the emails look like: the frame, the picture of an outage and the daily summary.

use crate::support;

use app::actions::incidents;
use app::actions::team_invitations::InvitationEmail;
use app::models::{AuditLog, DeploymentStatus, HealthCheck, Server, Site, SiteIncident, Team, TeamRole};
use app::notifications::{
    AlertEmail, Channel, ChannelKind, ChannelSecrets, Check, DayPicture, DeliverNotification, Delivery, EventType,
    Fact, Message, Notice, Outage, OutagePicture, Picture, Severity, Step, notify, observe, send_digests,
};
use laravel::http::client;
use laravel::mail;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::civil::Time;
use laravel::time::{Dates, Timestamp, ToSpan};

fn with_mailer() -> Application {
    app::testing::configure()
        .with_envs([("MAIL_MAILER", "resend"), ("RESEND_API_KEY", "re_test")])
        .create()
}

fn at(time: &str) -> Timestamp {
    time.parse().unwrap()
}

async fn channel(team: &Team, events: Vec<EventType>) -> laravel::Result<Channel> {
    let secrets = ChannelSecrets::Email {
        address: "ops@example.com".to_owned(),
    };
    create!(Channel {
        team_id: team.id,
        kind: ChannelKind::Email,
        name: "Ops email",
        target: "ops@example.com",
        secrets,
        events,
        time_zone: "Asia/Kuala_Lumpur",
    })
    .await
}

/// Sends the one message that waits, and returns the HTML of its email.
async fn html(app: &Application, mail: &mail::MailFake) -> String {
    let [delivery] = Delivery::query().get().await.unwrap().try_into().unwrap();
    let id = delivery.id;
    let done = app.job(DeliverNotification { delivery }).await;
    assert_eq!(Delivery::find_or_fail(id).await.unwrap().error, None);
    done.assert_succeeded();
    mail.assert_sent_times::<AlertEmail>(1);
    let seen = std::cell::RefCell::new(String::new());
    mail.assert_sent_where::<AlertEmail>(|sent| {
        *seen.borrow_mut() = sent.html().unwrap_or_default().to_owned();
        sent.text().is_some_and(|text| !text.is_empty())
    });
    seen.into_inner()
}

fn has(html: &str, parts: &[&str]) {
    for part in parts {
        assert!(html.contains(part), "{part} is missing in {html}");
    }
}

async fn site(team: &Team, name: &str) -> laravel::Result<Site> {
    let (mut site, _) = support::site_with_releases(team, 1).await?;
    update!(site { name }).await?;
    Ok(site)
}

#[laravel::test(app = with_mailer)]
async fn an_alert_shows_its_words_and_never_runs_them(app: Application) -> laravel::Result<()> {
    let (mail, _queue) = (mail::fake(), queue::fake());
    let (_, mut team) = support::owner().await?;
    update!(team {
        name: "Acme <b>Studio</b>"
    })
    .await?;
    channel(&team, vec![EventType::DeployFailed]).await?;
    app.travel_to(at("2026-12-25T06:32:00Z"));
    notify(Notice {
        team_id: team.id,
        event: EventType::DeployFailed,
        also: None,
        message: Message {
            title: "shop: the deploy failed".to_owned(),
            text: "The new release did not answer.\n<script>alert(1)</script>".to_owned(),
            severity: Severity::Danger,
            url: Some("http://localhost/deployments/7?a=1&b=2".to_owned()),
            facts: vec![Fact::new("Release", "4f2c9ab <img src=x>")],
            picture: None,
        },
    })
    .await?;

    let html = html(&app, &mail).await;
    has(
        &html,
        &[
            "Problem, 14:32",
            "shop: the deploy failed",
            "The new release did not answer.",
            "&lt;script&gt;",
            "4f2c9ab &lt;img",
            "Acme &lt;b&gt;Studio",
            "Open the deploy",
            "“Ops email” sends the alerts",
            "cid:mark",
        ],
    );
    // Nothing runs, and opening it asks no server for anything.
    for part in ["<script", "<b>", "src=x>", "src=\"http", "@import", "url("] {
        assert!(!html.contains(part), "{part}");
    }
    Ok(())
}

#[laravel::test(app = with_mailer)]
async fn a_site_that_is_down_is_drawn_with_its_last_checks(app: Application) -> laravel::Result<()> {
    let (mail, _queue) = (mail::fake(), queue::fake());
    let (_, team) = support::owner().await?;
    channel(&team, vec![EventType::SiteDown]).await?;
    let site = site(&team, "shop-api").await?;
    for minute in 0..40 {
        app.travel_to(at("2026-12-25T06:00:00Z").plus(minute.minutes()));
        let status = if minute < 30 { 200 } else { 502 };
        create!(HealthCheck {
            site_id: site.id,
            status_code: status,
            response_ms: Some(40),
            checked_at: laravel::now(),
        })
        .await?;
        observe(&site, status).await;
        if minute == 32 {
            break;
        }
    }

    let html = html(&app, &mail).await;
    has(
        &html,
        &[
            "Down since 14:30",
            "shop-api is down",
            &format!("{} answers 502 Bad Gateway.", site.domain),
            "What happened",
            "First failed check",
            ">502 Bad Gateway<",
            "3 checks failed in a row",
            ">14:03<",
            ">14:32<",
            "Open shop-api",
        ],
    );
    assert_eq!(html.matches("height:34px;line-height").count(), 30);
    assert_eq!(html.matches("border-radius:2px;background:#e5484d").count(), 3);
    assert!(!html.contains("releases to go back to"));
    Ok(())
}

#[laravel::test(app = with_mailer)]
async fn the_daily_summary_draws_what_was_down(app: Application) -> laravel::Result<()> {
    let (mail, _queue) = (mail::fake(), queue::fake());
    let (_, team) = support::owner().await?;
    app.travel_to(at("2026-12-24T00:00:00Z"));
    let mut ops = channel(&team, vec![]).await?;
    update!(ops {
        digest_at: Some("08:00".parse::<Time>().unwrap()),
        next_digest_at: Some(at("2026-12-25T00:00:00Z")),
        last_digest_at: Some(at("2026-12-24T00:00:00Z")),
    })
    .await?;
    let (shop, blog) = (site(&team, "shop-api").await?, site(&team, "blog").await?);
    site(&team, "docs").await?;
    // The blog is down from 12:00 to 12:10 UTC, half way through the day.
    for minute in 0..=10 {
        app.travel_to(at("2026-12-24T12:00:00Z").plus(minute.minutes()));
        observe(&blog, if minute < 10 { 500 } else { 200 }).await;
    }
    for minute in 0..=12 {
        app.travel_to(at("2026-12-24T23:48:00Z").plus(minute.minutes()));
        observe(&shop, 500).await;
    }
    send_digests().await?;

    let html = html(&app, &mail).await;
    has(
        &html,
        &[
            "Friday, 25 December",
            "1 site needs a look",
            "2 of 3 sites had an outage.",
            "08:00 on 24 December",
            "Needs a look",
            "Down for 12 minutes",
            "Open the overview",
            "sends this every day at 08:00",
        ],
    );
    assert_eq!(parts(&html, "#e5484d"), [vec![23], vec![12]], "docs had no outage");
    Ok(())
}

#[laravel::test(app = with_mailer)]
async fn a_quiet_day_says_so_in_one_line(app: Application) -> laravel::Result<()> {
    let (mail, _queue) = (mail::fake(), queue::fake());
    let (_, team) = support::owner().await?;
    app.travel_to(at("2026-12-25T00:00:00Z"));
    let mut ops = channel(&team, vec![]).await?;
    update!(ops {
        digest_at: Some("08:00".parse::<Time>().unwrap()),
        next_digest_at: Some(at("2026-12-25T00:00:00Z")),
    })
    .await?;
    site(&team, "shop").await?;
    site(&team, "blog").await?;
    send_digests().await?;

    let html = html(&app, &mail).await;
    has(&html, &["No problems", "None of your 2 sites had an outage."]);
    assert!(!html.contains("Needs a look") && !html.contains("table-layout:fixed\"><tr><td style"));
    Ok(())
}

#[laravel::test(app = with_mailer)]
async fn a_day_without_a_check_is_not_a_quiet_day(app: Application) -> laravel::Result<()> {
    let (mail, _queue) = (mail::fake(), queue::fake());
    let (_, team) = support::owner().await?;
    app.travel_to(at("2026-12-25T00:00:00Z"));
    summaries(&team, "2026-12-24T00:00:00Z", "2026-12-25T00:00:00Z").await?;
    for name in ["shop", "blog"] {
        let id = site(&team, name).await?.id.cast_signed();
        laravel::db::query!("UPDATE sites SET runtime = 'future' WHERE id = {id}")
            .update()
            .await?;
    }
    send_digests().await?;

    let [delivery] = Delivery::query().get().await?.try_into().unwrap();
    assert_eq!(delivery.title, "Daily summary: 2 sites not checked");
    let html = html(&app, &mail).await;
    has(
        &html,
        &[
            "2 sites not checked",
            "2 sites were not checked, because a newer version of Sokmo set them up. Update Sokmo to check them again.",
        ],
    );
    assert!(!html.contains("No problems") && !html.contains("Everything worked"));
    Ok(())
}

#[laravel::test(app = with_mailer)]
async fn an_invitation_says_who_what_and_until_when(_app: Application) -> laravel::Result<()> {
    let email = mail::render(InvitationEmail {
        team: "Acme Studio".to_owned(),
        inviter: "Grace <i>Lee</i>".to_owned(),
        role: TeamRole::Deployer,
        link: "http://localhost/invitation#token".to_owned(),
        email: "ada@example.com".to_owned(),
        until: "09:00 UTC on 1 January".to_owned(),
    })?;
    let html = email.html().unwrap_or_default();
    has(
        html,
        &[
            "Grace &lt;i&gt;Lee",
            "invited you to Acme Studio",
            "As a deployer you can",
            "Deploy and roll back",
            "Accept the invitation",
            "For ada@example.com, until 09:00 UTC on 1 January.",
            "http://localhost/invitation#token",
        ],
    );
    let text = email.text().unwrap_or_default();
    has(
        text,
        &[
            "- Deploy and roll back",
            "ends at 09:00 UTC on 1 January",
            "ada@example.com",
        ],
    );
    assert!(!html.contains("<i>"));
    Ok(())
}

/// The words of an outage stay the same everywhere else.
#[laravel::test(app = with_mailer)]
async fn only_an_email_gets_the_picture(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let secrets = ChannelSecrets::Webhook {
        url: "https://203.0.113.50/hooks".to_owned(),
        signing_secret: "whsec_test".to_owned(),
    };
    create!(Channel {
        team_id: team.id,
        kind: ChannelKind::Webhook,
        name: "Hook",
        target: "",
        secrets,
        events: vec![EventType::SiteDown],
    })
    .await?;
    let site = site(&team, "shop").await?;
    for minute in 0..3 {
        app.travel_to(at("2026-12-25T06:30:00Z").plus(minute.minutes()));
        check(&site, 0).await?;
    }
    let delivery = Delivery::query().first_or_fail().await?;
    let Some(Picture::Outage(outage)) = &delivery.message.picture else {
        panic!("no picture");
    };
    assert_eq!(outage.line, format!("{} does not answer.", site.domain));
    assert_eq!(outage.steps[0].text, Some("No answer".to_owned()));

    let http = client::fake().with("*", 204);
    app.job(DeliverNotification { delivery }).await.assert_succeeded();
    let body = http.sent()[0].data();
    assert_eq!(body["title"], "shop is down");
    assert_eq!(body.get("picture"), None);
    Ok(())
}

/// A deploy shortly before stands first, with the way to the releases.
#[laravel::test(app = with_mailer)]
async fn a_deploy_before_an_outage_stands_in_the_email(app: Application) -> laravel::Result<()> {
    let (mail, _queue) = (mail::fake(), queue::fake());
    let (_, team) = support::owner().await?;
    let channel = channel(&team, vec![EventType::SiteDown]).await?;
    let step = |minute: &str, bad, title: &str, text: &str| Step {
        at: at(&format!("2026-12-25T06:{minute}:00Z")),
        bad,
        title: title.to_owned(),
        text: Some(text.to_owned()),
    };
    let message = Message {
        title: "shop is down".to_owned(),
        text: "GET /up failed 3 checks in a row".to_owned(),
        severity: Severity::Danger,
        url: Some("http://localhost/sites/7".to_owned()),
        facts: vec![],
        picture: Some(Picture::Outage(OutagePicture {
            site: "shop".to_owned(),
            line: "shop.example.com answers 500.".to_owned(),
            since: at("2026-12-25T06:29:00Z"),
            checks: vec![Check {
                at: at("2026-12-25T06:29:00Z"),
                passed: false,
            }],
            steps: vec![
                step("27", false, "4f2c9ab went live", "Ada Wong: Fix checkout totals"),
                step("29", true, "First failed check", "500 from /up"),
            ],
            after_deploy: Some("2 minutes".to_owned()),
        })),
    };
    app.travel_to(at("2026-12-25T06:32:00Z"));
    create!(Delivery {
        team_id: team.id,
        channel: &channel,
        event: EventType::SiteDown,
        title: "shop is down",
        message,
    })
    .await?;
    let html = html(&app, &mail).await;
    has(
        &html,
        &[
            "4f2c9ab went live",
            "Ada Wong: Fix checkout totals",
            "It began 2 minutes after a deploy.",
            "sites/7?tab=deployments",
        ],
    );
    mail.assert_sent_where::<AlertEmail>(|sent| {
        sent.text().is_some_and(|text| {
            text.contains("Releases you can roll back to: http://localhost/sites/7?tab=deployments")
        })
    });
    Ok(())
}

/// A check of a site that is stored and told to the monitor, as every minute.
async fn check(site: &Site, status_code: i32) -> laravel::Result<()> {
    create!(HealthCheck {
        site_id: site.id,
        status_code,
        checked_at: laravel::now(),
    })
    .await?;
    observe(site, status_code).await;
    Ok(())
}

async fn outage() -> laravel::Result<OutagePicture> {
    let [delivery] = Delivery::query().get().await?.try_into().unwrap();
    match delivery.message.picture.clone() {
        Some(Picture::Outage(outage)) => Ok(outage),
        other => panic!("{other:?}"),
    }
}

/// The panel stopped after it stored a check and before the monitor heard of it. The path changed too.
#[laravel::test(app = with_mailer)]
async fn an_interruption_does_not_mix_the_answers(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    channel(&team, vec![EventType::SiteDown]).await?;
    let mut shop = site(&team, "shop").await?;
    app.travel_to(at("2026-12-25T10:00:00Z"));
    check(&shop, 500).await?;
    app.travel_to(at("2026-12-25T10:01:00Z"));
    create!(HealthCheck {
        site_id: shop.id,
        status_code: 503,
        checked_at: laravel::now(),
    })
    .await?;
    update!(shop { health_path: "/health" }).await?;
    for minute in 2..4 {
        app.travel_to(at(&format!("2026-12-25T10:0{minute}:00Z")));
        check(&shop, 502).await?;
    }
    let outage = outage().await?;
    let first = outage
        .steps
        .iter()
        .find(|step| step.title == "First failed check")
        .unwrap();
    assert_eq!(first.at, at("2026-12-25T10:00:00Z"));
    assert_eq!(first.text.as_deref(), Some("500 Internal Server Error"));
    Ok(())
}

/// Only the newest checks are kept: no answer is better than that of another check.
#[laravel::test(app = with_mailer)]
async fn a_first_check_that_is_gone_has_no_answer(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    channel(&team, vec![EventType::SiteDown]).await?;
    let shop = site(&team, "shop").await?;
    app.travel_to(at("2026-12-25T10:00:00Z"));
    observe(&shop, 500).await;
    for minute in 1..3 {
        app.travel_to(at(&format!("2026-12-25T10:0{minute}:00Z")));
        check(&shop, 502).await?;
    }
    let outage = outage().await?;
    let first = outage
        .steps
        .iter()
        .find(|step| step.title == "First failed check")
        .unwrap();
    assert_eq!(first.text, None);
    Ok(())
}

/// Sokmo already put the release before it back, so the email does not send anybody to do that.
#[laravel::test(app = with_mailer)]
async fn a_deploy_that_was_undone_is_no_good_news(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    channel(&team, vec![EventType::SiteDown]).await?;
    let (shop, releases) = support::site_with_releases(&team, 1).await?;
    app.travel_to(at("2026-12-25T09:58:00Z"));
    let deployment = support::deployed(&shop, &releases[0], DeploymentStatus::RolledBack).await?;
    AuditLog::for_team(
        &owner,
        team.id,
        "deploy",
        &shop.domain,
        "rolled_back",
        Some(json!({ "deployment_id": deployment.id })),
    )
    .await?;
    for minute in 0..3 {
        app.travel_to(at(&format!("2026-12-25T10:0{minute}:00Z")));
        check(&shop, 502).await?;
    }
    let outage = outage().await?;
    let deploy = &outage.steps[0];
    assert!(deploy.title.ends_with("went live"), "{deploy:?}");
    assert!(deploy.bad);
    assert!(
        deploy
            .text
            .as_deref()
            .unwrap()
            .ends_with("Sokmo put the release before it back.")
    );
    assert_eq!(outage.after_deploy, None);
    Ok(())
}

/// Its checks fail, and the alert still waits for the reason: that is not a quiet day.
#[laravel::test(app = with_mailer)]
async fn a_site_that_fails_before_anybody_was_told_needs_you(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    app.travel_to(at("2026-12-25T00:00:00Z"));
    summaries(&team, "2026-12-24T00:00:00Z", "2026-12-25T00:00:00Z").await?;
    let shop = site(&team, "shop").await?;
    create!(SiteIncident {
        site_id: shop.id,
        automatic: true,
        started_at: at("2026-12-24T23:57:00Z"),
        last_failed_at: Some(at("2026-12-24T23:59:30Z")),
    })
    .await?;
    send_digests().await?;
    let day = day().await?;
    assert_eq!(day.title, "1 site needs a look");
    assert_eq!(day.needs[0].what, "Its health check is failing");
    assert_eq!((day.rows[0].name.as_str(), day.rows[0].down.len()), ("shop", 1));
    let [delivery] = Delivery::query().get().await?.try_into().unwrap();
    assert_eq!(delivery.title, "Daily summary: 1 site failing now");
    Ok(())
}

/// A deploy that ends while the summary is written belongs to the next one.
#[laravel::test(app = with_mailer)]
async fn a_summary_ends_at_its_own_time(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    app.travel_to(at("2026-12-25T00:00:00Z"));
    summaries(&team, "2026-12-24T00:00:00Z", "2026-12-25T00:00:00Z").await?;
    for time in ["2026-12-24T12:00:00Z", "2026-12-25T00:00:01Z"] {
        let (site, releases) = support::site_with_releases(&team, 1).await?;
        let mut deployment = support::deployed(&site, &releases[0], DeploymentStatus::Failed).await?;
        update!(deployment {
            finished_at: Some(at(time))
        })
        .await?;
    }
    send_digests().await?;
    assert_eq!(day().await?.title, "1 site needs a look");
    Ok(())
}

/// The picture is only for emails.
#[laravel::test]
async fn a_summary_for_a_webhook_has_no_picture(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    app.travel_to(at("2026-12-25T00:00:00Z"));
    let mut hook = summaries(&team, "2026-12-24T00:00:00Z", "2026-12-25T00:00:00Z").await?;
    update!(hook {
        kind: ChannelKind::Webhook
    })
    .await?;
    send_digests().await?;
    let [delivery] = Delivery::query().get().await?.try_into().unwrap();
    assert_eq!(delivery.message.picture, None);
    Ok(())
}

async fn summaries(team: &Team, from: &str, until: &str) -> laravel::Result<Channel> {
    let mut ops = channel(team, vec![]).await?;
    update!(ops {
        digest_at: Some("08:00".parse::<Time>().unwrap()),
        next_digest_at: Some(at(until)),
        last_digest_at: Some(at(from)),
    })
    .await?;
    Ok(ops)
}

async fn day() -> laravel::Result<DayPicture> {
    match Delivery::query().first_or_fail().await?.message.picture.clone() {
        Some(Picture::Day(day)) => Ok(day),
        _ => panic!("no summary"),
    }
}

/// Which of the 24 parts of each row have this color.
fn parts(html: &str, color: &str) -> Vec<Vec<usize>> {
    let rows = html.split("table-layout:fixed\"><tr><td style").skip(1);
    rows.map(|row| {
        let row = row.split("</table>").next().unwrap_or_default();
        let parts = row.split("background:").skip(1).enumerate();
        parts
            .filter_map(|(index, part)| part.starts_with(color).then_some(index))
            .collect()
    })
    .collect()
}

/// The check and the monitor each read the clock, and the first answer was another one.
#[laravel::test(app = with_mailer)]
async fn the_first_failed_check_keeps_its_own_answer(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    channel(&team, vec![EventType::SiteDown]).await?;
    let site = site(&team, "shop").await?;
    for (minute, status_code) in [(28, 200), (29, 500), (30, 200), (31, 0), (32, 502), (33, 502)] {
        let checked_at = at(&format!("2026-12-25T06:{minute}:00Z"));
        create!(HealthCheck {
            site_id: site.id,
            status_code,
            checked_at,
        })
        .await?;
        app.travel_to(checked_at.plus(100.milliseconds()));
        observe(&site, status_code).await;
    }
    let delivery = Delivery::query().first_or_fail().await?;
    let Some(Picture::Outage(outage)) = &delivery.message.picture else {
        panic!("no picture");
    };
    assert_eq!(outage.steps[0].text, Some("No answer".to_owned()));
    assert_eq!(outage.line, format!("{} answers 502 Bad Gateway.", site.domain));
    Ok(())
}

/// Its database got the alert, so the site has no outage of its own.
#[laravel::test(app = with_mailer)]
async fn a_site_that_was_down_with_its_database_counts(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    app.travel_to(at("2026-12-25T00:00:00Z"));
    summaries(&team, "2026-12-24T00:00:00Z", "2026-12-25T00:00:00Z").await?;
    let (shop, _) = (site(&team, "shop").await?, site(&team, "blog").await?);
    let mut server = Server::find_or_fail(shop.server_id).await?;
    update!(server { name: "db-1" }).await?;
    create!(Outage {
        team_id: team.id,
        server_id: Some(server.id),
        database_kind: Some("mysql"),
        started_at: at("2026-12-24T12:00:00Z"),
        last_failed_at: at("2026-12-24T12:09:00Z"),
        ended_at: Some(at("2026-12-24T12:10:00Z")),
    })
    .await?;
    create!(SiteIncident {
        site_id: shop.id,
        automatic: true,
        started_at: at("2026-12-24T12:00:00Z"),
        last_failed_at: Some(at("2026-12-24T12:09:00Z")),
        ended_at: Some(at("2026-12-24T12:10:00Z")),
    })
    .await?;
    send_digests().await?;
    let day = day().await?;
    assert_eq!(day.title, "Everything is up again");
    assert_eq!(day.line.as_deref(), Some("1 of 2 sites had an outage."));
    assert_eq!(day.rows.len(), 1);
    assert_eq!(day.rows[0].name, "MySQL on db-1");
    Ok(())
}

/// The panel was off from 01:05 to 07:00: that is not drawn as if the site had worked.
#[laravel::test(app = with_mailer)]
async fn hours_without_checks_are_grey_and_the_failures_before_them_stay(app: Application) -> laravel::Result<()> {
    let (mail, _queue) = (mail::fake(), queue::fake());
    let (_, team) = support::owner().await?;
    app.travel_to(at("2026-12-24T01:00:00Z"));
    summaries(&team, "2026-12-24T00:00:00Z", "2026-12-25T00:00:00Z").await?;
    let shop = site(&team, "shop").await?;
    for (hour, minutes) in [(1, 0..5), (7, 0..10)] {
        for minute in minutes {
            app.travel_to(at(&format!("2026-12-24T0{hour}:0{minute}:00Z")));
            create!(HealthCheck {
                site_id: shop.id,
                status_code: 500,
                checked_at: laravel::now(),
            })
            .await?;
            incidents::observe(shop.id, 500, laravel::now().timestamp()).await;
            observe(&shop, 500).await;
        }
    }
    app.travel_to(at("2026-12-24T07:10:00Z"));
    observe(&shop, 200).await;
    app.travel_to(at("2026-12-25T00:00:00Z"));
    send_digests().await?;
    let html = html(&app, &mail).await;
    assert_eq!(parts(&html, "#e5484d"), [vec![1, 7]]);
    assert_eq!(parts(&html, "#b4bac4"), [vec![2, 3, 4, 5, 6]]);
    has(&html, &["Grey: not known, because some checks did not run."]);
    Ok(())
}

/// A server and a site may have the same name, and each keeps its own line.
#[laravel::test(app = with_mailer)]
async fn a_server_and_a_site_with_one_name_stay_apart(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    app.travel_to(at("2026-12-25T00:00:00Z"));
    summaries(&team, "2026-12-24T00:00:00Z", "2026-12-25T00:00:00Z").await?;
    let shop = site(&team, "shop").await?;
    let mut server = Server::factory().recycle(&team).create().await?;
    update!(server { name: "shop" }).await?;
    let outage = async |site_id: Option<u64>, server_id: Option<u64>, hour: u8| {
        create!(Outage {
            team_id: team.id,
            site_id,
            server_id,
            started_at: at(&format!("2026-12-24T{hour}:15:00Z")),
            last_failed_at: at(&format!("2026-12-24T{hour}:45:00Z")),
            ended_at: Some(at(&format!("2026-12-24T{hour}:46:00Z"))),
        })
        .await
    };
    outage(Some(shop.id), None, 12).await?;
    outage(None, Some(server.id), 15).await?;
    send_digests().await?;
    let day = day().await?;
    let names: Vec<_> = day.rows.iter().map(|row| (row.name.as_str(), row.down.len())).collect();
    assert_eq!(names, [("shop", 1), ("shop (server)", 1)]);
    Ok(())
}

/// The headline counts all, also those that are not listed.
#[laravel::test(app = with_mailer)]
async fn every_site_with_a_failed_deploy_is_counted(app: Application) -> laravel::Result<()> {
    let (mail, _queue) = (mail::fake(), queue::fake());
    let (_, team) = support::owner().await?;
    app.travel_to(at("2026-12-25T00:00:00Z"));
    summaries(&team, "2026-12-24T00:00:00Z", "2026-12-25T00:00:00Z").await?;
    for number in 0..53 {
        let (mut site, releases) = support::site_with_releases(&team, 1).await?;
        update!(site {
            name: format!("site-{number:02}")
        })
        .await?;
        let mut deployment = support::deployed(&site, &releases[0], DeploymentStatus::Failed).await?;
        update!(deployment {
            finished_at: Some(at("2026-12-24T12:00:00Z"))
        })
        .await?;
    }
    // Somebody stopped this one, so nothing needs anybody.
    let (mut quiet, releases) = support::site_with_releases(&team, 1).await?;
    update!(quiet { name: "a-stopped-one" }).await?;
    let mut stopped = support::deployed(&quiet, &releases[0], DeploymentStatus::Failed).await?;
    update!(stopped {
        build_stopped: true,
        finished_at: Some(at("2026-12-24T12:00:00Z"))
    })
    .await?;
    send_digests().await?;
    let html = html(&app, &mail).await;
    assert!(!html.contains("a-stopped-one"));
    has(
        &html,
        &[
            "53 sites need a look",
            "And 47 more.",
            "None of your 54 sites had an outage.",
        ],
    );
    // The text for programs that show no HTML says the same.
    mail.assert_sent_where::<AlertEmail>(|sent| {
        let text = sent.text().unwrap_or_default();
        text.contains("site-00: 1 failed deploy") && text.contains("And 47 more.")
    });
    Ok(())
}

/// Down from 12:45 to 13:00: the hour from 13:00 on was fine.
#[laravel::test(app = with_mailer)]
async fn an_outage_that_ends_with_an_hour_marks_only_that_hour(app: Application) -> laravel::Result<()> {
    let (mail, _queue) = (mail::fake(), queue::fake());
    let (_, team) = support::owner().await?;
    app.travel_to(at("2026-12-25T00:00:00Z"));
    summaries(&team, "2026-12-24T00:00:00Z", "2026-12-25T00:00:00Z").await?;
    let shop = site(&team, "shop").await?;
    create!(Outage {
        team_id: team.id,
        site_id: Some(shop.id),
        started_at: at("2026-12-24T12:45:00Z"),
        last_failed_at: at("2026-12-24T12:59:00Z"),
        ended_at: Some(at("2026-12-24T13:00:00Z")),
    })
    .await?;
    send_digests().await?;
    assert_eq!(parts(&html(&app, &mail).await, "#e5484d"), [vec![12]]);
    Ok(())
}

/// Quiet hours can hold an alert until the next day.
#[laravel::test(app = with_mailer)]
async fn an_alert_that_waited_until_the_next_day_says_the_day(app: Application) -> laravel::Result<()> {
    let (mail, _queue) = (mail::fake(), queue::fake());
    let (_, team) = support::owner().await?;
    channel(&team, vec![EventType::SiteDown]).await?;
    let site = site(&team, "shop").await?;
    for minute in 30..33 {
        app.travel_to(at(&format!("2026-12-24T15:{minute}:00Z")));
        check(&site, 502).await?;
    }
    app.travel_to(at("2026-12-24T23:00:00Z"));
    has(&html(&app, &mail).await, &["Down since 23:30 on 24 December"]);
    mail.assert_sent_where::<AlertEmail>(|sent| {
        let text = sent.text().unwrap_or_default();
        text.contains("23:30 on 24 December First failed check. 502 Bad Gateway")
    });
    Ok(())
}
