//! "I am on it", and the second channel that hears when nobody says so.

use crate::support;

use app::actions::server_alerts;
use app::models::{Server, Site, Team, TeamRole};
use app::notifications::{
    Channel, ChannelKind, ChannelSecrets, Delivery, EventType, Outage, escalate_outages, observe, prune_outages,
};
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

async fn channel(
    team: &Team,
    name: &str,
    events: Vec<EventType>,
    escalate_after: Option<i16>,
) -> laravel::Result<Channel> {
    let secrets = ChannelSecrets::Slack {
        url: "https://hooks.slack.com/services/T0/B0/pager".into(),
    };
    create!(Channel {
        team_id: team.id,
        kind: ChannelKind::Slack,
        name,
        target: "hooks.slack.com/…",
        secrets,
        events,
        escalate_after,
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
        .iter()
        .map(|delivery| delivery.event.known().unwrap())
        .collect())
}

/// Minutes of the panel's work on a site that answers `status`: a check, then the escalation.
async fn minutes(app: &Application, site: &Site, count: usize, status: i32) -> laravel::Result<()> {
    for _ in 0..count {
        observe(site, status).await;
        escalate_outages().await?;
        app.travel(1.minute());
    }
    Ok(())
}

async fn open_outage(site: &Site) -> laravel::Result<Outage> {
    Outage::query()
        .filter(Outage::site_id.eq(site.id) & Outage::ended_at.is_null())
        .first_or_fail()
        .await
}

async fn down_site(app: &Application, team: &Team) -> laravel::Result<Site> {
    app.travel_to("2026-12-22T12:00:00Z".parse::<Timestamp>()?);
    let (site, _) = support::site_with_releases(team, 1).await?;
    Ok(site)
}

#[laravel::test]
async fn the_second_channel_hears_once_when_nobody_reacts(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let first = channel(
        &team,
        "first",
        vec![EventType::SiteDown, EventType::SiteRecovered],
        None,
    )
    .await?;
    // It subscribes to nothing: it only steps in.
    let second = channel(&team, "second", vec![], Some(30)).await?;
    let (_, other_team) = support::owner().await?;
    let elsewhere = channel(&other_team, "elsewhere", vec![], Some(5)).await?;
    let site = down_site(&app, &team).await?;

    // The alert goes out at 12:02, so 12:31 is too early and 12:32 is not.
    minutes(&app, &site, 32, 500).await?;
    assert_eq!(events(&first).await?, [EventType::SiteDown]);
    assert!(sent(&second).await?.is_empty());
    observe(&site, 500).await;
    let (one, two) = tokio::join!(escalate_outages(), escalate_outages());
    one?;
    two?;
    assert_eq!(events(&second).await?, [EventType::StillDown]);
    let message = &sent(&second).await?[0].message;
    assert_eq!(
        message.title,
        format!("{} is still down and nobody has reacted", site.name)
    );
    assert_eq!(message.facts[0].value, "Down for 32 minutes");
    assert!(
        message
            .url
            .as_deref()
            .is_some_and(|url| url.ends_with(&format!("/sites/{}", site.public_id)))
    );

    // Hours later still one message, and then the end.
    app.travel(1.minute());
    minutes(&app, &site, 120, 500).await?;
    assert_eq!(events(&second).await?.len(), 1);
    minutes(&app, &site, 3, 200).await?;
    assert_eq!(events(&second).await?, [EventType::StillDown, EventType::SiteRecovered]);
    assert_eq!(events(&first).await?, [EventType::SiteDown, EventType::SiteRecovered]);
    assert!(sent(&elsewhere).await?.is_empty());

    // The next outage starts from zero.
    minutes(&app, &site, 20, 500).await?;
    assert_eq!(events(&second).await?.len(), 2);
    minutes(&app, &site, 20, 500).await?;
    assert_eq!(events(&second).await?.len(), 3);
    Ok(())
}

#[laravel::test]
async fn a_short_outage_never_reaches_the_second_channel(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let second = channel(&team, "second", vec![], Some(30)).await?;
    let site = down_site(&app, &team).await?;
    minutes(&app, &site, 20, 500).await?;
    minutes(&app, &site, 60, 200).await?;
    assert!(sent(&second).await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn i_am_on_it_stops_the_escalation_until_it_is_taken_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::member(TeamRole::Deployer).await?;
    let second = channel(&team, "second", vec![], Some(30)).await?;
    let site = down_site(&app, &team).await?;
    minutes(&app, &site, 10, 500).await?;
    let outage = open_outage(&site).await?;
    let path = format!("/outages/{}/reaction", outage.public_id);

    app.get("/notifications")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("outages", 1)
        .first("outages", |row| {
            row.equals("id", outage.public_id)
                .equals("kind", "site")
                .equals("name", site.name.as_str())
                .equals("url", format!("/sites/{}", site.public_id))
                .equals("since", "2026-12-22T12:00:00Z")
                .equals("answers_since", ())
                .equals("unchecked", false)
                .equals("times", 1)
                .equals("reacted_at", ())
                .equals("reacted_by", ())
        });
    app.post(&path).acting_as(&user).await.assert_redirect();
    let taken = Outage::find_or_fail(outage.id).await?;
    assert_eq!(taken.reacted_by_id, Some(user.id));
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("outage.reacted_by", user.name.as_str());

    // A second click changes nothing and writes nothing in the Diary.
    app.post(&path).acting_as(&user).await.assert_redirect();
    app.assert_database_count("audit_logs", 1).await;
    app.assert_database_has(
        "audit_logs",
        json!({ "action": "outage.react", "target": site.name, "actor_name": user.name }),
    )
    .await;

    minutes(&app, &site, 120, 500).await?;
    assert!(sent(&second).await?.is_empty());

    app.delete(&path).acting_as(&user).await.assert_redirect();
    minutes(&app, &site, 2, 500).await?;
    assert_eq!(events(&second).await?, [EventType::StillDown]);

    // Over is over.
    minutes(&app, &site, 3, 200).await?;
    app.post(&path).acting_as(&user).await.assert_redirect();
    assert_eq!(Outage::find_or_fail(outage.id).await?.reacted_at, None);
    Ok(())
}

#[laravel::test]
async fn who_may_deploy_may_react_and_other_teams_find_nothing(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for (role, allowed) in [
        (TeamRole::Owner, true),
        (TeamRole::Admin, true),
        (TeamRole::Deployer, true),
        (TeamRole::Viewer, false),
    ] {
        let (user, team) = support::member(role).await?;
        let (stranger, _) = support::owner().await?;
        let site = down_site(&app, &team).await?;
        minutes(&app, &site, 3, 500).await?;
        let outage = open_outage(&site).await?;
        let path = format!("/outages/{}/reaction", outage.public_id);

        app.post(&path).acting_as(&stranger).await.assert_not_found();
        app.delete(&path).acting_as(&stranger).await.assert_not_found();
        let response = app.post(&path).acting_as(&user).await;
        if allowed {
            response.assert_redirect();
        } else {
            response.assert_forbidden();
            app.delete(&path).acting_as(&user).await.assert_forbidden();
        }
        assert_eq!(open_outage(&site).await?.reacted_at.is_some(), allowed, "{role:?}");
    }
    Ok(())
}

#[laravel::test]
async fn after_the_panel_was_off_a_fresh_check_comes_first(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let second = channel(&team, "second", vec![], Some(30)).await?;
    let site = down_site(&app, &team).await?;
    minutes(&app, &site, 5, 500).await?;

    // Six hours without a panel. The site came back meanwhile, so nobody is woken up.
    app.travel(6.hours());
    escalate_outages().await?;
    assert!(sent(&second).await?.is_empty());
    minutes(&app, &site, 3, 200).await?;
    assert!(sent(&second).await?.is_empty());

    // This time it is still down when the panel returns.
    minutes(&app, &site, 5, 500).await?;
    app.travel(6.hours());
    minutes(&app, &site, 1, 500).await?;
    assert_eq!(events(&second).await?, [EventType::StillDown]);
    // Nobody knows how it was in those six hours.
    assert_eq!(
        sent(&second).await?[0].message.facts[0].value,
        "Down for about a minute. It was also down earlier, before a period without checks."
    );
    Ok(())
}

/// Sites are checked every minute, so seven minutes without a check are long.
#[laravel::test]
async fn a_site_escalates_only_with_a_check_of_the_last_minutes(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let second = channel(&team, "second", vec![], Some(5)).await?;
    let site = down_site(&app, &team).await?;
    minutes(&app, &site, 5, 500).await?;
    app.travel(6.minutes());
    escalate_outages().await?;
    assert!(sent(&second).await?.is_empty());

    minutes(&app, &site, 1, 500).await?;
    assert_eq!(
        sent(&second).await?[0].message.facts[0].value,
        "Down for about a minute. It was also down earlier, before a period without checks."
    );
    Ok(())
}

#[laravel::test]
async fn a_server_escalates_too_and_its_sites_do_not_add_messages(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let second = channel(&team, "second", vec![], Some(10)).await?;
    app.travel_to("2026-12-22T12:00:00Z".parse::<Timestamp>()?);
    let mut servers = Vec::new();
    for name in ["web-1", "web-2"] {
        let mut server = Server::factory().recycle(&team).create().await?;
        update!(server {
            name,
            metrics_failures: 3,
            metrics_error: Some("Connection refused"),
        })
        .await?;
        server_alerts::observe(&mut server, laravel::now().timestamp()).await?;
        servers.push(server);
    }
    app.travel(5.minutes());
    for server in &mut servers {
        server_alerts::observe(server, laravel::now().timestamp()).await?;
    }
    app.travel(6.minutes());
    escalate_outages().await?;
    escalate_outages().await?;
    let messages = sent(&second).await?;
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].title, "2 outages are still open and nobody has reacted");
    assert_eq!(messages[0].message.facts.len(), 2);

    app.get(format!("/servers/{}", servers[0].public_id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("outage.kind", "server")
        .equals("outage.name", "web-1");

    let server = &mut servers[0];
    update!(server { metrics_failures: 0 }).await?;
    for _ in 0..3 {
        server_alerts::observe(server, laravel::now().timestamp()).await?;
        app.travel(1.minute());
    }
    assert_eq!(
        events(&second).await?,
        [EventType::StillDown, EventType::ServerRecovered]
    );
    app.assert_database_has("outages", json!({ "server_id": servers[1].id, "ended_at": null }))
        .await;
    Ok(())
}

#[laravel::test]
async fn old_outages_are_deleted_and_open_ones_stay(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let over = down_site(&app, &team).await?;
    let open = down_site(&app, &team).await?;
    minutes(&app, &over, 3, 500).await?;
    minutes(&app, &over, 3, 200).await?;
    minutes(&app, &open, 3, 500).await?;
    app.travel(29.days());
    prune_outages().await?;
    app.assert_database_count("outages", 2).await;
    app.travel(2.days());
    prune_outages().await?;
    app.assert_database_count("outages", 1).await;
    open_outage(&open).await?;
    Ok(())
}
