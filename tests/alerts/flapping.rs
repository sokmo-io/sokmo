//! What goes up and down is one outage: one message when it begins, and one when it has stayed well.

use crate::support;

use app::jobs::CollectServerMetrics;
use app::models::{HealthCheck, Server, Site, SiteStatus, Team, User};
use app::notifications::{
    Channel, ChannelKind, ChannelSecrets, Delivery, EventType, Outage, SiteMonitor, escalate_outages, observe,
    send_digests,
};
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Time;
use serde_json::Value;
use sokmo_engine::FakeResponse;

use EventType::{ServerDown, ServerRecovered, SiteDown, SiteRecovered};

fn at(moment: &str) -> Timestamp {
    moment.parse().expect("a timestamp")
}

async fn channel(team: &Team, events: Vec<EventType>) -> laravel::Result<Channel> {
    let secrets = ChannelSecrets::Slack {
        url: "https://hooks.slack.com/services/T0/B0/pager".into(),
    };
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

async fn events(channel: &Channel) -> laravel::Result<Vec<EventType>> {
    Ok(sent(channel).await?.into_iter().map(|sent| sent.event).collect())
}

async fn sent(channel: &Channel) -> laravel::Result<Vec<Delivery>> {
    Delivery::query()
        .filter(Delivery::channel_id.eq(channel.id))
        .order_by(Delivery::id)
        .get()
        .await
}

/// A site that is checked from 12:00 on, and the channel that hears about it.
async fn shop(app: &Application) -> laravel::Result<(User, Site, Channel)> {
    let (user, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site { health_path: "/up" }).await?;
    let pager = channel(&team, vec![SiteDown, SiteRecovered]).await?;
    app.travel_to(at("2026-12-26T12:00:00Z"));
    Ok((user, site, pager))
}

/// One check a minute, with these answers.
async fn answers(app: &Application, site: &Site, answers: &[i32]) -> laravel::Result<()> {
    for answer in answers {
        observe(site, *answer).await;
        app.travel(1.minute());
    }
    Ok(())
}

async fn outage_on_page(app: &Application, user: &User, site: &Site) -> Value {
    let page = app.get(format!("/sites/{}", site.public_id)).acting_as(user).await;
    page.assert_ok();
    json!(page.assert_inertia().page().props)["outage"].clone()
}

#[laravel::test]
async fn a_site_that_comes_and_goes_is_one_outage(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site, pager) = shop(&app).await?;

    // It fails from 12:00 on, and the team hears it at 12:02.
    answers(&app, &site, &[500, 500, 500]).await?;
    assert_eq!(events(&pager).await?, [SiteDown]);
    let outage = outage_on_page(&app, &user, &site).await;
    assert_eq!(outage["answers_since"], Value::Null);
    let id = outage["id"].as_str().unwrap().to_owned();
    app.post(format!("/outages/{id}/reaction"))
        .acting_as(&user)
        .await
        .assert_redirect();

    // Whoever repairs it sees at once that it answers.
    answers(&app, &site, &[200, 200]).await?;
    let outage = outage_on_page(&app, &user, &site).await;
    assert_eq!(outage["answers_since"], "2026-12-26T12:03:00Z");

    // It goes away again, twice. One failed check is enough for that.
    answers(&app, &site, &[500, 200, 0]).await?;
    let outage = outage_on_page(&app, &user, &site).await;
    assert_eq!(outage["id"], id);
    assert_eq!(outage["since"], "2026-12-26T12:00:00Z");
    assert_eq!(outage["answers_since"], Value::Null);
    assert_eq!(outage["times"], 3);
    assert_eq!(outage["reacted_by"], user.name.as_str());
    assert_eq!(events(&pager).await?, [SiteDown]);

    answers(&app, &site, &[200, 200]).await?;
    assert_eq!(events(&pager).await?, [SiteDown]);
    answers(&app, &site, &[200, 200, 200]).await?;
    let messages = sent(&pager).await?;
    assert_eq!(events(&pager).await?, [SiteDown, SiteRecovered]);
    // The first good answer that stayed was at 12:08, and the message went out two minutes later.
    assert_eq!(
        messages[1].message.text,
        "The health check at /up passes again after 8 minutes. It went down 3 times."
    );
    app.assert_database_count("outages", 1).await;
    let ended = Outage::query().first_or_fail().await?.ended_at;
    assert_eq!(ended, Some(at("2026-12-26T12:08:00Z")));
    assert_eq!(outage_on_page(&app, &user, &site).await, Value::Null);

    // The next one is new, and begins with its own first check.
    answers(&app, &site, &[500, 500]).await?;
    assert_eq!(events(&pager).await?.len(), 2);
    answers(&app, &site, &[500]).await?;
    assert_eq!(events(&pager).await?, [SiteDown, SiteRecovered, SiteDown]);
    let outage = outage_on_page(&app, &user, &site).await;
    assert_eq!(outage["since"], "2026-12-26T12:13:00Z");
    assert_eq!(outage["times"], 1);
    Ok(())
}

/// The panel was stopped. Nobody knows how the site was, so the good checks before it say nothing.
#[laravel::test]
async fn a_pause_of_the_panel_is_no_good_check(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, site, pager) = shop(&app).await?;
    answers(&app, &site, &[500, 500, 500, 200, 200]).await?;
    app.travel(6.hours());
    answers(&app, &site, &[200, 200]).await?;
    assert_eq!(events(&pager).await?, [SiteDown]);
    answers(&app, &site, &[200]).await?;
    assert_eq!(
        sent(&pager).await?[1].message.text,
        "The health check at /up failed until 12:02 UTC and has passed since 18:05 UTC. Sokmo did not check all the time in between."
    );
    Ok(())
}

/// It answered before the pause and fails after it: still the same outage.
#[laravel::test]
async fn a_site_that_fails_after_a_pause_is_still_in_its_outage(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, site, pager) = shop(&app).await?;
    answers(&app, &site, &[500, 500, 500, 200]).await?;
    app.travel(6.hours());
    answers(&app, &site, &[500, 500, 200, 200, 200]).await?;
    assert_eq!(events(&pager).await?, [SiteDown, SiteRecovered]);
    assert_eq!(
        sent(&pager).await?[1].message.text,
        "The health check at /up passes again after 2 minutes. The site was also down earlier, before a period without checks. \
         It went down 2 times."
    );
    Ok(())
}

/// The worker died after the failed check was stored, before the outage heard of it.
#[laravel::test]
async fn a_failed_check_that_was_cut_off_ends_the_good_ones(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, site, pager) = shop(&app).await?;
    answers(&app, &site, &[500, 500, 500, 200, 200]).await?;
    let sql = async |sql: &'static str| laravel::db::default_connection()?.query(sql).statement().await;
    sql("ALTER TABLE outages ADD CONSTRAINT cut_off CHECK (good_checks = 2)").await?;
    create!(HealthCheck {
        site_id: site.id,
        status_code: 500,
        checked_at: laravel::now(),
    })
    .await?;
    answers(&app, &site, &[500]).await?;
    sql("ALTER TABLE outages DROP CONSTRAINT cut_off").await?;
    // Both are saved, or none of them.
    assert_eq!(SiteMonitor::query().first_or_fail().await?.consecutive_failures, 0);

    answers(&app, &site, &[200, 200]).await?;
    assert_eq!(events(&pager).await?, [SiteDown]);
    answers(&app, &site, &[200]).await?;
    assert_eq!(
        sent(&pager).await?[1].message.text,
        "The health check at /up passes again after 6 minutes. It went down 2 times."
    );
    Ok(())
}

/// The first check after the pause is a good one. The hours without checks are no part of the outage all the same.
#[laravel::test]
async fn a_pause_that_ends_with_a_good_check_is_not_forgotten(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, site, pager) = shop(&app).await?;
    answers(&app, &site, &[500, 500, 500]).await?;
    app.travel(6.hours());
    answers(&app, &site, &[200, 500, 500, 200, 200, 200]).await?;
    assert_eq!(
        sent(&pager).await?[1].message.text,
        "The health check at /up passes again after 2 minutes. The site was also down earlier, before a period without checks. \
         It went down 2 times."
    );
    Ok(())
}

/// The checks stopped while Sokmo made sure that it stays.
#[laravel::test]
async fn a_page_says_answers_again_only_while_somebody_checks(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site, _) = shop(&app).await?;
    answers(&app, &site, &[500, 500, 500, 200]).await?;
    assert_eq!(outage_on_page(&app, &user, &site).await["unchecked"], false);
    app.travel(1.hour());
    let outage = outage_on_page(&app, &user, &site).await;
    assert_eq!(outage["answers_since"], "2026-12-26T12:03:00Z");
    assert_eq!(outage["unchecked"], true);
    Ok(())
}

/// A round can be late, and a deploy or a person can check the site beside it.
#[laravel::test]
async fn a_late_check_counts_and_two_at_once_are_one(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, site, pager) = shop(&app).await?;
    answers(&app, &site, &[500, 500, 500]).await?;

    for _ in 0..5 {
        observe(&site, 200).await;
        app.travel(2.seconds());
    }
    tokio::join!(observe(&site, 200), observe(&site, 200), observe(&site, 200));
    assert_eq!(events(&pager).await?, [SiteDown]);

    app.travel(4.minutes());
    tokio::join!(observe(&site, 200), observe(&site, 200), observe(&site, 200));
    assert_eq!(events(&pager).await?, [SiteDown]);
    app.travel(1.minute());
    // All of them see the third good check, and one of them ends the outage.
    tokio::join!(observe(&site, 200), observe(&site, 200), observe(&site, 200));
    assert_eq!(events(&pager).await?, [SiteDown, SiteRecovered]);

    // A failure that comes together with the end opens nothing that nobody closes.
    app.travel(1.minute());
    answers(&app, &site, &[500, 500, 500, 200, 200]).await?;
    tokio::join!(observe(&site, 200), observe(&site, 500), observe(&site, 200));
    answers(&app, &site, &[200, 200, 200, 200]).await?;
    assert_eq!(events(&pager).await?.len(), 4);
    app.assert_database_missing("outages", json!({ "ended_at": null }))
        .await;
    assert_eq!(SiteMonitor::query().first_or_fail().await?.down_since, None);
    Ok(())
}

/// The panel was updated while a site was down.
#[laravel::test]
async fn an_outage_from_before_the_update_ends_the_same_way(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, site, pager) = shop(&app).await?;
    let id = i64::try_from(site.id)?;
    let team_id = i64::try_from(site.team_id)?;
    let (since, told, last) = (
        at("2026-12-26T11:50:00Z"),
        at("2026-12-26T11:52:00Z"),
        at("2026-12-26T11:59:00Z"),
    );
    laravel::db::query!(
        "INSERT INTO site_monitors (site_id, consecutive_failures, failing_since, down_since, created_at, updated_at)
         VALUES ({id}, 10, {since}, {told}, {since}, {last})"
    )
    .insert()
    .await?;
    laravel::db::query!(
        "INSERT INTO outages (team_id, public_id, site_id, started_at, last_failed_at, created_at, updated_at)
         VALUES ({team_id}, gen_random_uuid(), {id}, {since}, {last}, {told}, {last})"
    )
    .insert()
    .await?;
    answers(&app, &site, &[200, 200]).await?;
    assert!(sent(&pager).await?.is_empty());
    answers(&app, &site, &[200]).await?;
    assert_eq!(
        sent(&pager).await?[0].message.text,
        "The health check at /up passes again after 10 minutes."
    );

    // One without its row in the table of outages has nothing to count with, so it ends at once.
    laravel::db::query!(
        "UPDATE site_monitors SET consecutive_failures = 3, failing_since = {since}, down_since = {told}"
    )
    .statement()
    .await?;
    answers(&app, &site, &[200]).await?;
    assert_eq!(events(&pager).await?, [SiteRecovered, SiteRecovered]);
    Ok(())
}

#[laravel::test]
async fn nobody_is_called_for_a_site_that_answers_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let mut second = channel(&team, vec![]).await?;
    update!(second {
        escalate_after: Some(5)
    })
    .await?;
    app.travel_to(at("2026-12-26T12:00:00Z"));
    answers(&app, &site, &[500, 500, 500, 500, 500, 500, 500]).await?;
    // The time is over, and the site answers for the first time.
    observe(&site, 200).await;
    escalate_outages().await?;
    assert!(sent(&second).await?.is_empty());

    app.travel(1.minute());
    observe(&site, 500).await;
    escalate_outages().await?;
    assert_eq!(events(&second).await?, [EventType::StillDown]);
    // Who heard that nobody is on it also hears the end.
    app.travel(1.minute());
    answers(&app, &site, &[200, 200, 200]).await?;
    assert_eq!(events(&second).await?, [EventType::StillDown, SiteRecovered]);
    Ok(())
}

/// The summary comes between the first good answer and the message.
#[laravel::test]
async fn the_daily_summary_names_it_once(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site { name: "shop" }).await?;
    let mut daily = channel(&team, vec![]).await?;
    update!(daily {
        digest_at: Some("08:00".parse::<Time>().unwrap()),
        next_digest_at: Some(at("2026-12-26T08:00:00Z")),
        last_digest_at: Some(at("2026-12-25T08:00:00Z")),
    })
    .await?;
    app.travel_to(at("2026-12-26T07:50:30Z"));
    answers(&app, &site, &[500, 500, 500, 500, 500, 500, 500, 500, 500, 200]).await?;
    send_digests().await?;
    let first = &sent(&daily).await?[0];
    assert_eq!(first.title, "Daily summary: 1 outage");
    assert!(
        first
            .message
            .facts
            .iter()
            .any(|fact| fact.label == "Was down" && fact.value == "shop (9 minutes)"),
        "{:?}",
        first.message.facts
    );

    answers(&app, &site, &[200, 200, 200]).await?;
    app.travel_to(at("2026-12-27T08:00:10Z"));
    send_digests().await?;
    assert_eq!(sent(&daily).await?[1].title, "Daily summary: no problems");
    Ok(())
}

/// The checks stopped after the first good answer. The summary of the day before has told it.
#[laravel::test]
async fn an_outage_without_its_last_checks_is_in_one_summary(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let mut daily = channel(&team, vec![]).await?;
    update!(daily {
        digest_at: Some("08:00".parse::<Time>().unwrap()),
        next_digest_at: Some(at("2026-12-26T08:00:00Z")),
        last_digest_at: Some(at("2026-12-25T08:00:00Z")),
    })
    .await?;
    app.travel_to(at("2026-12-26T07:50:30Z"));
    answers(&app, &site, &[500, 500, 500, 500, 500, 500, 500, 500, 500, 200]).await?;
    send_digests().await?;
    app.travel_to(at("2026-12-27T08:00:10Z"));
    send_digests().await?;
    let titles: Vec<String> = sent(&daily).await?.into_iter().map(|sent| sent.title).collect();
    assert_eq!(titles, ["Daily summary: 1 outage", "Daily summary: no problems"]);
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum Ssh {
    Up,
    Refused,
    PanelOffline,
}

/// One minute of the panel's work: the check of the site, then the server when it is due.
async fn minute(app: &Application, server: &Server, site: &Site, ssh: Ssh, answer: i32) -> laravel::Result<()> {
    let status = if answer == 200 {
        SiteStatus::Up
    } else {
        SiteStatus::Down
    };
    update!(Site::query().filter(Site::id.eq(site.id)) { status }).await?;
    observe(site, answer).await;
    app.travel(1.minute());
    let server = Server::find_or_fail(server.id).await?;
    if server
        .next_metrics_at
        .is_some_and(|due| due > laravel::now().timestamp())
    {
        return Ok(());
    }
    let mut remote = support::FakeRemote::new();
    remote.panel_offline = ssh == Ssh::PanelOffline;
    if ssh != Ssh::Up {
        remote = remote.refusing("ssh: connect to host 203.0.113.9 port 22: Connection refused");
    }
    let runner = remote.install(app);
    for key in ["health.disk", "health.memory", "health.reboot"] {
        runner.on_key(key, FakeResponse::exit(1));
    }
    app.job(CollectServerMetrics { server }).await.assert_succeeded();
    Ok(())
}

/// A site on a server that both work, from 12:00:30 on.
async fn hosted(app: &Application) -> laravel::Result<(Team, Server, Site, Channel)> {
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let pager = channel(&team, EventType::SUBSCRIBABLE.to_vec()).await?;
    app.travel_to(at("2026-12-26T12:00:30Z"));
    minute(app, &server, &site, Ssh::Up, 200).await?;
    Ok((team, server, site, pager))
}

#[laravel::test]
async fn a_server_that_comes_and_goes_is_one_outage_with_its_sites(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, server, site, pager) = hosted(&app).await?;
    for _ in 0..12 {
        minute(&app, &server, &site, Ssh::Refused, 0).await?;
    }
    assert_eq!(events(&pager).await?, [ServerDown]);
    let server_now = async || Server::find_or_fail(server.id).await;
    let began = server_now().await?.metrics_failed_at;

    // Back for two minutes, and away again with its site, three times.
    for _ in 0..3 {
        while server_now().await?.metrics_failures > 0 {
            minute(&app, &server, &site, Ssh::Up, 200).await?;
        }
        minute(&app, &server, &site, Ssh::Up, 200).await?;
        for _ in 0..12 {
            minute(&app, &server, &site, Ssh::Refused, 0).await?;
        }
        assert_eq!(events(&pager).await?, [ServerDown]);
        // Its page does not say that it was away all the time.
        let since = server_now().await?.unreachable_since();
        assert!(since > began, "{since:?}");
    }

    // From the first good answer on it is asked every minute, and the third ends it.
    while server_now().await?.metrics_failures > 0 {
        minute(&app, &server, &site, Ssh::Up, 200).await?;
    }
    minute(&app, &server, &site, Ssh::Up, 200).await?;
    assert_eq!(events(&pager).await?, [ServerDown]);
    minute(&app, &server, &site, Ssh::Up, 200).await?;
    assert_eq!(events(&pager).await?, [ServerDown, ServerRecovered]);
    let text = &sent(&pager).await?[1].message.text;
    assert!(text.contains("It went down 4 times."), "{text}");
    assert_eq!(server_now().await?.metrics_failed_at, None);
    app.assert_database_missing("outages", json!({ "ended_at": null }))
        .await;
    Ok(())
}

/// The site fails while its server answers again, so the server is not the reason.
#[laravel::test]
async fn a_site_that_fails_on_a_server_that_answers_again_has_its_own_alert(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, server, site, pager) = hosted(&app).await?;
    // Only SSH is blocked.
    for _ in 0..12 {
        minute(&app, &server, &site, Ssh::Refused, 200).await?;
    }
    while Server::find_or_fail(server.id).await?.metrics_failures > 0 {
        minute(&app, &server, &site, Ssh::Up, 200).await?;
    }
    for _ in 0..5 {
        minute(&app, &server, &site, Ssh::Up, 500).await?;
    }
    let mut heard = events(&pager).await?;
    heard.sort_by_key(|event| format!("{event:?}"));
    assert_eq!(heard, [ServerDown, ServerRecovered, SiteDown]);
    Ok(())
}

/// First only SSH fails, and then the sites go with it. Who follows only sites did not hear the first alert.
#[laravel::test]
async fn who_follows_only_sites_hears_when_they_go_down_with_the_server(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (team, server, site, all) = hosted(&app).await?;
    let sites = channel(&team, vec![SiteDown, SiteRecovered]).await?;
    let servers = channel(&team, vec![ServerDown, ServerRecovered]).await?;
    for _ in 0..12 {
        minute(&app, &server, &site, Ssh::Refused, 200).await?;
    }
    assert!(events(&sites).await?.is_empty());
    let answers_again = async || -> laravel::Result<()> {
        while Server::find_or_fail(server.id).await?.metrics_failures > 0 {
            minute(&app, &server, &site, Ssh::Up, 200).await?;
        }
        Ok(())
    };
    answers_again().await?;
    // One failed check of each is not enough for a message, as at the first time.
    minute(&app, &server, &site, Ssh::Refused, 0).await?;
    assert!(events(&sites).await?.is_empty());
    for _ in 0..12 {
        minute(&app, &server, &site, Ssh::Refused, 0).await?;
    }
    assert_eq!(events(&sites).await?, [SiteDown]);
    let message = &sent(&sites).await?[0].message;
    assert!(message.title.ends_with(" is unreachable"), "{}", message.title);
    assert!(
        message
            .facts
            .iter()
            .any(|fact| fact.label == "Sites down" && fact.value == site.domain),
        "{}",
        message.text
    );
    // It answered until then.
    let began = Server::find_or_fail(server.id).await?.unreachable_since().unwrap();
    let since = format!("since {}:", began.strftime("%-d %b %Y, %H:%M UTC"));
    assert!(message.text.contains(&since), "{}", message.text);

    // The next time is still the same outage.
    answers_again().await?;
    for _ in 0..12 {
        minute(&app, &server, &site, Ssh::Refused, 0).await?;
    }
    answers_again().await?;
    for _ in 0..2 {
        minute(&app, &server, &site, Ssh::Up, 200).await?;
    }
    assert_eq!(events(&sites).await?, [SiteDown, ServerRecovered]);
    assert_eq!(events(&servers).await?, [ServerDown, ServerRecovered]);
    assert_eq!(events(&all).await?, [ServerDown, ServerRecovered]);
    Ok(())
}

/// A server that is away is asked every five minutes. The site goes down and comes back between two of them.
#[laravel::test]
async fn who_follows_only_sites_hears_it_without_waiting_for_the_server(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (team, server, site, all) = hosted(&app).await?;
    let sites = channel(&team, vec![SiteDown, SiteRecovered]).await?;
    let failures = async || -> laravel::Result<i32> { Ok(Server::find_or_fail(server.id).await?.metrics_failures) };
    for _ in 0..12 {
        minute(&app, &server, &site, Ssh::Refused, 200).await?;
    }
    while failures().await? > 0 {
        minute(&app, &server, &site, Ssh::Up, 200).await?;
    }
    // The site fails for the first time just before the third poll.
    while failures().await? < 2 {
        minute(&app, &server, &site, Ssh::Refused, 200).await?;
    }
    minute(&app, &server, &site, Ssh::Refused, 200).await?;
    minute(&app, &server, &site, Ssh::Refused, 0).await?;
    assert_eq!(failures().await?, 3);
    minute(&app, &server, &site, Ssh::Refused, 0).await?;
    assert!(events(&sites).await?.is_empty());
    minute(&app, &server, &site, Ssh::Refused, 0).await?;
    assert_eq!(failures().await?, 3);
    assert_eq!(events(&sites).await?, [SiteDown]);
    let facts = &sent(&sites).await?[0].message.facts;
    assert!(
        facts
            .iter()
            .any(|fact| fact.label == "Sites down" && fact.value == site.domain)
    );

    // Once, also when several checks come at the same time.
    tokio::join!(observe(&site, 0), observe(&site, 0), observe(&site, 0));
    while failures().await? > 0 {
        minute(&app, &server, &site, Ssh::Up, 200).await?;
    }
    for _ in 0..2 {
        minute(&app, &server, &site, Ssh::Up, 200).await?;
    }
    assert_eq!(events(&sites).await?, [SiteDown, ServerRecovered]);
    assert_eq!(events(&all).await?, [ServerDown, ServerRecovered]);
    Ok(())
}

/// Three failed checks are enough for an alert, also when the server is sure to be back in between.
#[laravel::test]
async fn the_end_of_an_outage_of_the_server_keeps_failures_that_began_after_it(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, server, site, pager) = hosted(&app).await?;
    for _ in 0..12 {
        minute(&app, &server, &site, Ssh::Refused, 200).await?;
    }
    while Server::find_or_fail(server.id).await?.metrics_failures > 0 {
        minute(&app, &server, &site, Ssh::Up, 200).await?;
    }
    for answer in [500, 500, 500, 200, 200] {
        minute(&app, &server, &site, Ssh::Up, answer).await?;
    }
    assert_eq!(events(&pager).await?, [ServerDown, ServerRecovered, SiteDown]);
    Ok(())
}

/// The panel lost its own network for some minutes. The server did not go away.
#[laravel::test]
async fn a_panel_without_network_does_not_make_a_server_go_away_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, server, site, pager) = hosted(&app).await?;
    for _ in 0..12 {
        minute(&app, &server, &site, Ssh::Refused, 200).await?;
    }
    while Server::find_or_fail(server.id).await?.metrics_failures > 0 {
        minute(&app, &server, &site, Ssh::Up, 200).await?;
    }
    for _ in 0..3 {
        minute(&app, &server, &site, Ssh::PanelOffline, 200).await?;
    }
    assert_eq!(events(&pager).await?, [ServerDown]);
    for _ in 0..3 {
        minute(&app, &server, &site, Ssh::Up, 200).await?;
    }
    assert_eq!(events(&pager).await?, [ServerDown, ServerRecovered]);
    let text = &sent(&pager).await?[1].message.text;
    assert!(!text.contains("went down"), "{text}");
    Ok(())
}
