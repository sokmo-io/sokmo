//! One message when a server stops answering, whatever runs on it, and one when it is back.

use crate::support;

use app::actions::health;
use app::jobs::CollectServerMetrics;
use app::models::{Server, ServerRole, Team};
use app::notifications::{Channel, ChannelKind, ChannelSecrets, Delivery, EventType, Severity};
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use sokmo_engine::{FakeHealthChecker, FakeResponse};

use EventType::{ServerDown, ServerRecovered, SiteDown, SiteRecovered};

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

async fn sent(channel: &Channel) -> laravel::Result<Vec<Delivery>> {
    Delivery::query()
        .filter(Delivery::channel_id.eq(channel.id))
        .order_by(Delivery::id)
        .get()
        .await
}

async fn events(channel: &Channel) -> laravel::Result<Vec<EventType>> {
    Ok(sent(channel)
        .await?
        .into_iter()
        .map(|delivery| delivery.event)
        .collect())
}

#[derive(Clone, Copy)]
enum Network {
    Up,
    /// The server refuses SSH.
    Refused,
    /// Nothing answers, because the panel is offline.
    PanelOffline,
}

/// Polls the server if a check is due, as the scheduler does each minute.
async fn poll(app: &Application, server: &Server, network: Network) -> laravel::Result<Server> {
    let mut remote = support::FakeRemote::new();
    remote.panel_offline = matches!(network, Network::PanelOffline);
    if !matches!(network, Network::Up) {
        remote = remote.refusing("ssh: connect to host 203.0.113.9 port 22: Connection refused");
    }
    let runner = remote.install(app);
    for key in ["health.disk", "health.memory", "health.reboot"] {
        runner.on_key(key, FakeResponse::exit(1));
    }
    app.job(CollectServerMetrics { server: server.clone() })
        .await
        .assert_succeeded();
    Server::find_or_fail(server.id).await
}

/// One minute of the panel's work: the site checks, then any server check that is due.
async fn minute(app: &Application, servers: &[&Server], network: Network, sites: u16) -> laravel::Result<()> {
    health::check_all(&FakeHealthChecker::always(sites)).await?;
    app.travel(1.minute());
    for server in servers {
        poll(app, server, network).await?;
    }
    Ok(())
}

#[laravel::test]
async fn three_failed_checks_alert_once_and_an_answer_ends_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let pager = channel(&team, vec![ServerDown, ServerRecovered]).await?;
    let (_, other_team) = support::owner().await?;
    let elsewhere = channel(&other_team, vec![ServerDown, ServerRecovered]).await?;
    app.travel_to("2026-12-22T12:00:00Z".parse::<laravel::time::Timestamp>()?);

    // One failure, then an answer: nothing to say.
    poll(&app, &server, Network::Refused).await?;
    app.travel(1.minute());
    poll(&app, &server, Network::Up).await?;
    assert!(sent(&pager).await?.is_empty());

    app.travel(5.minutes());
    for wait in [1, 2, 5, 5] {
        poll(&app, &server, Network::Refused).await?;
        app.travel(wait.minutes());
    }
    let messages = sent(&pager).await?;
    assert_eq!(messages.len(), 1);
    let message = &messages[0].message;
    assert_eq!(messages[0].event, ServerDown);
    assert_eq!(message.severity, Severity::Danger);
    assert_eq!(message.title, format!("{} is unreachable", server.name));
    assert_eq!(
        message.text,
        "Sokmo has had no SSH connection since 22 Dec 2026, 12:06 UTC: the server refused the connection. \
         Check that SSH is running on port 22 and that the firewall allows the panel."
    );

    for _ in 0..4 {
        poll(&app, &server, Network::Up).await?;
        app.travel(1.minute());
    }
    let messages = sent(&pager).await?;
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[1].event, ServerRecovered);
    assert_eq!(
        messages[1].message.text,
        "The SSH connection works again after 13 minutes."
    );
    assert!(sent(&elsewhere).await?.is_empty());

    // The next outage is a new incident.
    app.travel(5.minutes());
    for wait in [1, 2, 5] {
        poll(&app, &server, Network::Refused).await?;
        app.travel(wait.minutes());
    }
    assert_eq!(events(&pager).await?, [ServerDown, ServerRecovered, ServerDown]);
    Ok(())
}

#[laravel::test]
async fn a_server_and_its_sites_going_down_send_one_message(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let mut domains = Vec::new();
    for _ in 0..2 {
        let (mut site, _) = support::site_with_releases(&team, 1).await?;
        update!(site { server_id: server.id }).await?;
        domains.push(site.domain);
    }
    domains.sort();
    let pager = channel(&team, EventType::SUBSCRIBABLE.to_vec()).await?;
    // A channel that only follows sites must still hear that they went down.
    let sites_only = channel(&team, vec![SiteDown, SiteRecovered]).await?;
    app.travel_to("2026-12-22T12:00:00Z".parse::<laravel::time::Timestamp>()?);
    poll(&app, &server, Network::Up).await?;
    app.travel(30.seconds());

    for _ in 0..12 {
        minute(&app, &[&server], Network::Refused, 502).await?;
    }
    for channel in [&pager, &sites_only] {
        let messages = sent(channel).await?;
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].event, ServerDown);
        assert!(
            messages[0]
                .message
                .facts
                .iter()
                .any(|fact| fact.label == "Sites down" && fact.value == domains.join(", "))
        );
    }

    // SSH answers first. The sites are still starting, then answer in time.
    minute(&app, &[&server], Network::Up, 502).await?;
    for _ in 0..7 {
        minute(&app, &[&server], Network::Up, 502).await?;
        if events(&pager).await?.len() == 2 {
            break;
        }
    }
    for _ in 0..4 {
        minute(&app, &[&server], Network::Up, 200).await?;
    }
    for channel in [&pager, &sites_only] {
        assert_eq!(events(channel).await?, [ServerDown, ServerRecovered]);
    }
    Ok(())
}

#[laravel::test]
async fn a_site_that_stays_down_after_its_server_returns_gets_its_own_alert(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let pager = channel(&team, EventType::SUBSCRIBABLE.to_vec()).await?;
    poll(&app, &server, Network::Up).await?;
    app.travel(30.seconds());

    for _ in 0..6 {
        minute(&app, &[&server], Network::Refused, 502).await?;
    }
    for _ in 0..14 {
        minute(&app, &[&server], Network::Up, 502).await?;
    }
    assert_eq!(events(&pager).await?, [ServerDown, ServerRecovered, SiteDown]);
    Ok(())
}

#[laravel::test]
async fn a_failing_site_on_a_working_server_alerts_on_time(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let pager = channel(&team, EventType::SUBSCRIBABLE.to_vec()).await?;
    poll(&app, &server, Network::Up).await?;
    app.travel(30.seconds());

    for _ in 0..2 {
        minute(&app, &[&server], Network::Up, 500).await?;
    }
    assert!(sent(&pager).await?.is_empty());
    health::check_all(&FakeHealthChecker::always(500)).await?;
    assert_eq!(events(&pager).await?, [SiteDown]);
    Ok(())
}

#[laravel::test]
async fn a_site_that_fails_later_than_its_server_is_reported(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let pager = channel(&team, EventType::SUBSCRIBABLE.to_vec()).await?;
    poll(&app, &server, Network::Up).await?;

    // Only SSH is blocked: the site answers, and the message does not call it down.
    for _ in 0..12 {
        minute(&app, &[&server], Network::Refused, 200).await?;
    }
    let messages = sent(&pager).await?;
    assert_eq!(messages.len(), 1);
    assert!(!messages[0].message.facts.iter().any(|fact| fact.label == "Sites down"));

    for _ in 0..4 {
        minute(&app, &[&server], Network::Refused, 500).await?;
    }
    assert_eq!(events(&pager).await?, [ServerDown, SiteDown]);
    Ok(())
}

#[laravel::test]
async fn a_dead_database_server_covers_the_sites_that_use_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    let app_server = Server::find_or_fail(site.server_id).await?;
    let database = Server::factory()
        .recycle(&team)
        .state(|server, _| server.role(ServerRole::Database))
        .create()
        .await?;
    update!(site {
        database: "server",
        database_server_id: Some(database.id),
        database_network: Some("public"),
    })
    .await?;
    let pager = channel(&team, EventType::SUBSCRIBABLE.to_vec()).await?;
    for server in [&app_server, &database] {
        poll(&app, server, Network::Up).await?;
    }
    app.travel(30.seconds());

    for _ in 0..8 {
        health::check_all(&FakeHealthChecker::always(500)).await?;
        app.travel(1.minute());
        poll(&app, &app_server, Network::Up).await?;
        poll(&app, &database, Network::Refused).await?;
    }
    let messages = sent(&pager).await?;
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].message.title, format!("{} is unreachable", database.name));
    assert!(messages[0].message.facts.iter().any(|fact| fact.value == site.domain));
    Ok(())
}

#[laravel::test]
async fn a_panel_without_network_blames_nobody(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let pager = channel(&team, EventType::SUBSCRIBABLE.to_vec()).await?;
    poll(&app, &server, Network::Up).await?;
    app.travel(30.seconds());

    for _ in 0..30 {
        minute(&app, &[&server], Network::PanelOffline, 0).await?;
    }
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.unreachable_since(), None);
    assert!(sent(&pager).await?.is_empty());

    for _ in 0..3 {
        minute(&app, &[&server], Network::Up, 200).await?;
    }
    assert!(sent(&pager).await?.is_empty());
    assert_eq!(Server::find_or_fail(server.id).await?.metrics_failures, 0);
    Ok(())
}

#[laravel::test]
async fn site_alerts_do_not_wait_when_nobody_checks_the_server(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let pager = channel(&team, EventType::SUBSCRIBABLE.to_vec()).await?;
    app.travel_to("2026-12-22T12:00:00Z".parse::<laravel::time::Timestamp>()?);
    poll(&app, &server, Network::Up).await?;
    app.travel(30.seconds());

    for minute in 0..8 {
        health::check_all(&FakeHealthChecker::always(502)).await?;
        assert_eq!(sent(&pager).await?.len(), usize::from(minute > 5), "minute {minute}");
        app.travel(1.minute());
    }
    assert_eq!(events(&pager).await?, [SiteDown]);
    Ok(())
}

/// Nobody knows how the server was while the panel was off.
#[laravel::test]
async fn a_server_that_is_back_was_not_down_for_the_hours_without_checks(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let pager = channel(&team, vec![ServerDown, ServerRecovered]).await?;
    for wait in [1, 2, 5] {
        poll(&app, &server, Network::Refused).await?;
        app.travel(wait.minutes());
    }
    app.travel(6.hours());
    for _ in 0..3 {
        poll(&app, &server, Network::Up).await?;
        app.travel(1.minute());
    }
    let messages = sent(&pager).await?;
    assert_eq!(messages[1].event, ServerRecovered);
    assert_eq!(
        messages[1].message.text,
        "The SSH connection works again after 3 minutes or more, with a period without checks."
    );
    Ok(())
}
