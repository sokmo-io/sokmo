//! One message when a server stops answering, whatever runs on it, and one when it is back.

use crate::support;

use app::actions::{agent_updates::keep_current, health};
use app::jobs::CollectServerMetrics;
use app::models::{Server, ServerRole, Team};
use app::notifications::{Channel, ChannelKind, ChannelSecrets, Delivery, EventType, Severity};
use app::services::remote::Remote;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, civil::Time};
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
        .map(|delivery| delivery.event.known().unwrap())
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

/// What an error means is decided once, so the alert and the page of the server never differ.
#[laravel::test]
async fn the_alert_and_the_page_mean_the_same(app: Application) -> laravel::Result<()> {
    const CHANGED: &str = "the server's SSH host key is not the one Sokmo trusts. Check whether the server was \
                           rebuilt, then compare the fingerprint on its page.";
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let pager = channel(&team, vec![ServerDown]).await?;
    for (error, problem, words) in [
        (
            "SECURITY: the SSH host key of 203.0.113.9 does not match the key Sokmo trusted for it",
            "host_key",
            CHANGED,
        ),
        (
            "sokmo@203.0.113.9: Permission denied (publickey).",
            "key_refused",
            "the server refused Sokmo's key. Check that Sokmo's key and user still exist on the server.",
        ),
        (
            "ssh: connect to host 203.0.113.9 port 22: Connection refused",
            "refused",
            "the server refused the connection. Check that SSH is running on port 22 and that the firewall allows the \
             panel.",
        ),
        (
            "SSH connection timed out after 3 seconds",
            "silent",
            "the server did not answer. Check with your provider that the server is running, then check that its \
             firewall allows the panel on port 22.",
        ),
        (
            "kex_exchange_identification: read: Connection reset by peer",
            "unknown",
            "the connection failed. Check with your provider that the server is running. The server's page shows the \
             error.",
        ),
        // No common way to speak, so ssh never saw whether the key is another one.
        (
            "Unable to negotiate with 203.0.113.9 port 22: no matching host key type found. Their offer: ssh-rsa",
            "unknown",
            "the connection failed. Check with your provider that the server is running. The server's page shows the \
             error.",
        ),
        // The network said it, before any key was shown.
        (
            "ssh: connect to host 203.0.113.9 port 22: Permission denied",
            "unknown",
            "the connection failed. Check with your provider that the server is running. The server's page shows the \
             error.",
        ),
        // What the panel itself says, and ssh when it knows no key.
        (
            "No SSH host key pinned. An owner must verify the fingerprint on the server page before Sokmo can connect.",
            "host_key",
            CHANGED,
        ),
        (
            "No ED25519 host key is known for 203.0.113.9 and you have requested strict checking.",
            "host_key",
            CHANGED,
        ),
    ] {
        let server = Server::factory().recycle(&team).create().await?;
        support::FakeRemote::new().refusing(error).install(&app);
        for wait in [1, 2, 5] {
            app.job(CollectServerMetrics { server: server.clone() })
                .await
                .assert_succeeded();
            app.travel(wait.minutes());
        }
        let messages = sent(&pager).await?;
        let text = &messages.last().or_abort(404)?.message.text;
        assert!(text.ends_with(words), "{text}");
        app.get(format!("/servers/{}", server.public_id))
            .acting_as(&owner)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("server.metrics_error", error)
            .equals("server.connection_problem", problem);
    }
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

async fn enrolled(team: &Team) -> laravel::Result<Server> {
    let mut server = Server::factory().recycle(team).create().name("web").await?;
    update!(server {
        ssh_user: "sokmo",
        host_key: "ssh-ed25519 AAAAexample",
        ssh_public_key: None::<String>,
        ssh_private_key: None::<String>,
        agent_private_key: "fake key",
        agent_version: "0.22.0",
    })
    .await?;
    Ok(server)
}

#[laravel::test]
async fn a_refused_key_leads_to_the_repair_on_the_access_tab(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let pager = channel(&team, vec![ServerDown]).await?;
    let server = enrolled(&team).await?;
    for (error, step, page) in [
        (
            "sokmo@203.0.113.9: Permission denied (publickey).",
            "Its Access tab shows an owner or admin the command that puts the key back.",
            "/access",
        ),
        (
            "ssh: connect to host 203.0.113.9 port 22: Connection timed out",
            "check that its firewall allows the panel on port 22.",
            "",
        ),
    ] {
        let mut server = Server::find_or_fail(server.id).await?;
        update!(server {
            metrics_failures: 0,
            down_alerted_at: None::<Timestamp>,
            next_metrics_at: None::<Timestamp>
        })
        .await?;
        for wait in [1, 2, 5] {
            support::FakeRemote::new().refusing(error).install(&app);
            app.job(CollectServerMetrics { server: server.clone() })
                .await
                .assert_succeeded();
            app.travel(wait.minutes());
        }
        let sent = sent(&pager).await?;
        let message = &sent.last().unwrap().message;
        assert!(message.text.contains(step), "{}", message.text);
        let url = message.url.as_deref().unwrap();
        assert!(url.ends_with(&format!("/servers/{}{page}", server.public_id)), "{url}");
    }
    Ok(())
}

async fn upkeep(app: &Application, server: &Server, answer: FakeResponse) {
    support::FakeRemote::new().install(app).on_key("agent.version", answer);
    app.job(app::jobs::ServerUpkeep { server_id: server.id })
        .await
        .assert_succeeded();
}

async fn missed_agent(app: &Application, server: &Server, checks: usize) -> laravel::Result<()> {
    for _ in 0..checks {
        let runner = support::FakeRemote::new().install(app);
        let reboot = "schema=1\nreboot_required=0\nreboot_required_packages=\nkernel_running=6.8.0\n\
                      updates_pending=0\nsecurity_updates_pending=0\nservices_need_restart=0\nuptime_seconds=7200";
        runner.on_key(
            "health.reboot_required",
            reboot.lines().fold(FakeResponse::ok(), FakeResponse::stdout),
        );
        app.job(CollectServerMetrics { server: server.clone() })
            .await
            .assert_succeeded();
        upkeep(app, server, FakeResponse::exit(1)).await;
        app.travel(5.minutes());
    }
    Ok(())
}

#[laravel::test]
async fn agent_silence_warns_once_after_an_hour_and_once_on_return(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let server = enrolled(&team).await?;
    let pager = channel(&team, vec![ServerDown, ServerRecovered]).await?;
    app.freeze_second();
    missed_agent(&app, &server, 12).await?;
    assert!(sent(&pager).await?.is_empty());
    missed_agent(&app, &server, 3).await?;
    let messages = sent(&pager).await?;
    assert_eq!(messages.len(), 1);
    let warning = &messages[0].message;
    assert_eq!(warning.severity, Severity::Warning);
    assert_eq!(warning.title, "Sokmo's agent on web has not answered for over an hour");
    let command = "cd \"$(mktemp -d)\" && apt-get update && apt-get download sokmo-agent && dpkg -i sokmo-agent_*.deb";
    for fact in [
        "Sokmo cannot deploy or change anything on this server.",
        "This does not stop your sites.",
        "as root",
        "Sokmo keeps checking and tells you when it answers.",
    ] {
        assert!(warning.text.contains(fact), "{}", warning.text);
    }
    assert!(warning.facts.iter().any(|fact| fact.value == command));
    let path = format!("/servers/{}/access", server.public_id);
    app.get(&path)
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("server.agent_repair.title", &warning.title)
        .equals("server.agent_repair.command", command)
        .equals("server.agent_repair.reason", &warning.text);
    for _ in 0..2 {
        upkeep(
            &app,
            &server,
            FakeResponse::ok().stdout("sokmo-agent 0.22.0 protocol 1 configured"),
        )
        .await;
    }
    let messages = sent(&pager).await?;
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[1].message.title, "Sokmo's agent on web answers again");
    app.get(&path)
        .acting_as(&owner)
        .await
        .assert_inertia()
        .missing("server.agent_repair");
    Ok(())
}

#[laravel::test]
async fn other_reports_do_not_end_missed_version_checks_or_the_warning(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let server = enrolled(&team).await?;
    let pager = channel(&team, vec![ServerDown, ServerRecovered]).await?;
    app.freeze_second();
    missed_agent(&app, &server, 6).await?;
    upkeep(
        &app,
        &server,
        FakeResponse::ok().stdout("sokmo-agent 0.22.0 protocol 1 configured"),
    )
    .await;
    for check in 1..=4 {
        poll(&app, &server, Network::Up).await?;
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key("agent.version", FakeResponse::ok().stdout("unreadable"));
        runner.on_key(
            "updates.status",
            FakeResponse::ok().stdout(r#"{"now":1,"sources":[],"waiting":[],"old_files":[]}"#),
        );
        app.job(app::jobs::ServerUpkeep { server_id: server.id })
            .await
            .assert_succeeded();
        assert_eq!(sent(&pager).await?.len(), usize::from(check >= 3));
        app.travel(35.minutes());
    }
    assert_eq!(events(&pager).await?, [EventType::AgentSilent]);
    Ok(())
}

#[laravel::test]
async fn the_daily_summary_lists_a_silent_agent_even_without_metric_alerts(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let server = enrolled(&team).await?;
    let mut pager = channel(&team, vec![]).await?;
    app.freeze_second();
    missed_agent(&app, &server, 13).await?;
    update!(pager {
        digest_at: Some("08:00".parse::<Time>()?),
        next_digest_at: Some(laravel::now().timestamp()),
    })
    .await?;
    app::notifications::send_digests().await?;
    let messages = sent(&pager).await?;
    assert_eq!(messages.len(), 1);
    let summary = &messages[0].message;
    assert_eq!(summary.title, "Daily summary: 1 server alert");
    assert_eq!(summary.severity, Severity::Warning);
    assert!(
        summary
            .facts
            .iter()
            .any(|fact| fact.label == "Needs a look" && fact.value == "web (Agent not answering)")
    );
    Ok(())
}

#[laravel::test]
async fn one_failed_ssh_check_does_not_hide_a_silent_agent_from_the_summary(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let server = enrolled(&team).await?;
    let mut pager = channel(&team, vec![]).await?;
    app.freeze_second();
    missed_agent(&app, &server, 13).await?;
    poll(&app, &server, Network::Refused).await?;
    update!(pager {
        digest_at: Some("08:00".parse::<Time>()?),
        next_digest_at: Some(laravel::now().timestamp()),
    })
    .await?;
    app::notifications::send_digests().await?;
    assert_eq!(sent(&pager).await?[0].message.title, "Daily summary: 1 server alert");
    Ok(())
}

/// The switch to the agent is not over yet, and the page of the server already says what to do.
#[laravel::test]
async fn an_unfinished_switch_to_the_agent_gives_no_warning(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let mut server = enrolled(&team).await?;
    let pager = channel(&team, vec![ServerDown, ServerRecovered]).await?;
    app.freeze_second();
    update!(server {
        agent_phase: Some(app::models::AgentPhase::Verified)
    })
    .await?;
    missed_agent(&app, &server, 13).await?;
    assert!(sent(&pager).await?.is_empty());
    update!(server { agent_phase: None }).await?;
    missed_agent(&app, &server, 13).await?;
    assert_eq!(events(&pager).await?, [EventType::AgentSilent]);
    Ok(())
}

/// A channel for warnings and worse hears the warning, so it must hear its end too.
#[laravel::test]
async fn a_channel_for_warnings_hears_that_the_agent_answers_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let server = enrolled(&team).await?;
    let mut pager = channel(&team, vec![ServerDown, ServerRecovered]).await?;
    update!(pager {
        min_severity: app::notifications::MinSeverity::Warning
    })
    .await?;
    app.freeze_second();
    missed_agent(&app, &server, 13).await?;
    let answer = FakeResponse::ok().stdout("sokmo-agent 0.22.0 protocol 1 configured");
    upkeep(&app, &server, answer).await;
    assert_eq!(
        events(&pager).await?,
        [EventType::AgentSilent, EventType::AgentRecovered]
    );
    Ok(())
}

#[laravel::test]
async fn one_failed_version_check_is_quiet_but_an_hour_of_failures_warns_once(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    app.freeze_second();
    let mut cut = FakeResponse::ok().stdout("sokmo-agent 0.22.0 protocol 1 configured");
    cut.output[0].cut = true;
    for answer in [
        cut,
        FakeResponse::exit(1).stderr("agent busy"),
        FakeResponse::exit(255),
        FakeResponse::killed(),
        FakeResponse::exit(124),
        FakeResponse::exit(137),
        FakeResponse::exit(126).stderr("Exec format error"),
        FakeResponse::exit(1).stderr("sudo: sokmo-agent: command not found"),
        FakeResponse::exit(101)
            .stderr("sudo: unable to resolve host web")
            .stderr("panicked"),
        FakeResponse::exit(1).stderr("sudo: a password is required"),
        FakeResponse::exit(1).stderr("sudo-rs: Sorry, user sokmo is not allowed to execute this command"),
        FakeResponse::exit(127).stderr("sh: 1: sudo: not found"),
        FakeResponse::exit(1).stderr("Error: Unknown operation"),
    ] {
        let (_, team) = support::owner().await?;
        let server = enrolled(&team).await?;
        let pager = channel(&team, vec![ServerDown, ServerRecovered]).await?;
        for check in 1..=4 {
            poll(&app, &server, Network::Up).await?;
            upkeep(&app, &server, answer.clone()).await;
            assert_eq!(sent(&pager).await?.len(), usize::from(check >= 3), "{answer:?}");
            app.travel(30.minutes());
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_miss_needs_a_new_ssh_poll_no_more_than_ten_minutes_old(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let server = enrolled(&team).await?;
    let pager = channel(&team, vec![ServerDown]).await?;
    app.freeze_second();
    for wait in [55, 5] {
        poll(&app, &server, Network::Up).await?;
        upkeep(&app, &server, FakeResponse::exit(1)).await;
        app.travel(wait.minutes());
    }

    // An hour has passed, but this is still the second poll.
    upkeep(&app, &server, FakeResponse::exit(1)).await;
    assert!(sent(&pager).await?.is_empty());

    poll(&app, &server, Network::Up).await?;
    app.travel(11.minutes());
    upkeep(&app, &server, FakeResponse::exit(1)).await;
    assert!(sent(&pager).await?.is_empty());

    let mut earlier = poll(&app, &server, Network::Up).await?;
    app.travel(5.minutes());
    let mut current = poll(&app, &server, Network::Up).await?;
    let remote = support::FakeRemote::new();
    remote.runner().on_key("agent.version", FakeResponse::exit(1));
    let connection = remote.connect(&earlier).await?;
    keep_current(&connection, &mut earlier).await?;
    assert!(sent(&pager).await?.is_empty());

    let mut before_update = current.clone();
    update!(current {
        agent_update_tried_at: laravel::now().timestamp()
    })
    .await?;
    keep_current(&connection, &mut before_update).await?;
    assert!(sent(&pager).await?.is_empty());

    let lock = laravel::cache::lock(&format!("server:{}:agent-update", server.id), 15.minutes())?;
    assert!(lock.acquire().await?);
    upkeep(&app, &server, FakeResponse::exit(1)).await;
    lock.release().await?;
    assert!(sent(&pager).await?.is_empty());

    app.travel(10.minutes());
    upkeep(&app, &server, FakeResponse::exit(1)).await;
    assert_eq!(events(&pager).await?, [EventType::AgentSilent]);
    Ok(())
}

#[laravel::test]
async fn agent_silence_does_not_duplicate_ssh_alerts_or_count_work_on_the_server(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let mut server = enrolled(&team).await?;
    let pager = channel(&team, vec![ServerDown, ServerRecovered]).await?;
    app.freeze_second();
    update!(server { switching_agent: true }).await?;
    missed_agent(&app, &server, 13).await?;
    update!(server {
        switching_agent: false,
        status: app::models::ServerStatus::Provisioning
    })
    .await?;
    missed_agent(&app, &server, 13).await?;
    update!(server {
        status: app::models::ServerStatus::Ready
    })
    .await?;
    assert!(sent(&pager).await?.is_empty());
    for _ in 0..14 {
        poll(&app, &server, Network::Refused).await?;
        upkeep(&app, &server, FakeResponse::exit(1)).await;
        app.travel(5.minutes());
    }
    assert_eq!(events(&pager).await?, [ServerDown]);
    server.clone().delete().await?;
    upkeep(&app, &server, FakeResponse::exit(1)).await;
    assert_eq!(events(&pager).await?, [ServerDown]);
    Ok(())
}

#[laravel::test]
async fn two_workers_see_one_agent_warning_and_one_recovery(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let server = enrolled(&team).await?;
    let pager = channel(&team, vec![ServerDown, ServerRecovered]).await?;
    app.freeze_second();
    for (answer, messages) in [
        (FakeResponse::exit(1), 0),
        (FakeResponse::exit(1), 0),
        (FakeResponse::exit(1), 1),
        (FakeResponse::ok().stdout("sokmo-agent 0.22.0 protocol 1 configured"), 2),
    ] {
        let mut first = poll(&app, &server, Network::Up).await?;
        let mut second = first.clone();
        let remote = support::FakeRemote::new();
        remote.runner().on_key("agent.version", answer);
        let connection = remote.connect(&server).await?;
        let (a, b) = tokio::join!(
            keep_current(&connection, &mut first),
            keep_current(&connection, &mut second)
        );
        a?;
        b?;
        assert_eq!(sent(&pager).await?.len(), messages);
        app.travel(30.minutes());
    }
    Ok(())
}
