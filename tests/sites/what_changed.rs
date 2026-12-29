//! What a site's page, the alert and MCP say changed before the site went down.

use crate::support;

use app::actions::what_changed::{ChangeKind, WhatChanged};
use app::models::{
    ActorType, AuditLog, Deployment, DeploymentStatus, HealthCheck, Release, Server, ServerChange, ServerMetric, Site,
    SiteStatus, Team, User,
};
use app::notifications::SiteMonitor;
use laravel::db::Json;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde_json::{Value, json};
use sokmo_engine::updates::changes::ProgramChange;

struct Shop {
    owner: User,
    team: Team,
    site: Site,
    server: Server,
    releases: Vec<Release>,
    since: Timestamp,
}

impl Shop {
    /// A site whose checks began to fail six minutes ago.
    async fn down() -> laravel::Result<Self> {
        let (owner, team) = support::owner().await?;
        let (mut site, releases) = support::site_with_releases(&team, 2).await?;
        let since = laravel::now().timestamp().minus(6.minutes());
        update!(site {
            status: SiteStatus::Down
        })
        .await?;
        create!(SiteMonitor {
            site_id: site.id,
            consecutive_failures: 6,
            failing_since: since,
            down_since: since,
        })
        .await?;
        let mut server = Server::find_or_fail(site.server_id).await?;
        update!(server {
            created_at: since.minus(48.hours())
        })
        .await?;
        Ok(Self {
            owner,
            team,
            site,
            server,
            releases,
            since,
        })
    }

    fn before(&self, minutes: i64) -> Timestamp {
        self.since.minus(minutes.minutes())
    }

    async fn wrote(
        &self,
        (actor_type, actor_name): (ActorType, &str),
        (action, result): (&str, &str),
        target: &str,
        at: Timestamp,
        meta: Value,
    ) -> laravel::Result<()> {
        create!(AuditLog {
            team_id: self.team.id,
            actor_type,
            actor_name,
            action,
            target,
            result,
            meta,
            created_at: at,
        })
        .await?;
        Ok(())
    }

    /// Jo asks, and the job of Sokmo makes the change `seconds` later.
    async fn environment(&self, key: &str, at: Timestamp, seconds: i64, restarted: bool) -> laravel::Result<()> {
        let domain = &self.site.domain;
        self.wrote(
            (ActorType::User, "Jo"),
            ("env.update", "queued"),
            domain,
            at,
            json!({ "key": key, "removed": false, "restart": restarted }),
        )
        .await?;
        self.wrote(
            (ActorType::Sokmo, "Sokmo"),
            ("env.update", "succeeded"),
            domain,
            at.plus(seconds.seconds()),
            json!({ "keys": [key], "key": key, "restarted": restarted }),
        )
        .await
    }

    async fn deploy(&self, release: usize, status: DeploymentStatus, at: Timestamp) -> laravel::Result<Deployment> {
        let release = &self.releases[release];
        let deployment = create!(Deployment {
            team_id: self.team.id,
            site_id: self.site.id,
            release_id: release.id,
            trigger: app::models::Trigger::Manual,
            actor: "Sam",
            status,
        })
        .await?;
        let result = match status {
            DeploymentStatus::Succeeded => "succeeded",
            DeploymentStatus::RolledBack => "rolled_back",
            _ => "failed",
        };
        self.wrote(
            (ActorType::Sokmo, "Sokmo"),
            ("deploy", result),
            &self.site.domain,
            at,
            json!({ "sha": release.sha, "deployment_id": deployment.id }),
        )
        .await?;
        Ok(deployment)
    }

    async fn checks(&self, passed: impl Fn(i64) -> bool) -> laravel::Result<()> {
        for minute in (1..=50).rev() {
            create!(HealthCheck {
                site_id: self.site.id,
                status_code: if passed(minute) { 200 } else { 500 },
                checked_at: self.before(minute),
            })
            .await?;
        }
        Ok(())
    }

    async fn changed(&self) -> laravel::Result<WhatChanged> {
        Ok(WhatChanged::load(&self.site).await?.unwrap())
    }

    async fn whats(&self) -> laravel::Result<Vec<String>> {
        let changed = self.changed().await?;
        Ok(changed.changes.into_iter().map(|change| change.what).collect())
    }
}

#[laravel::test]
async fn a_change_names_the_person_and_the_key_once(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let shop = Shop::down().await?;
    shop.environment("DB_PASSWORD", shop.before(1), 2, true).await?;

    let changed = shop.changed().await?;

    assert_eq!(changed.since, shop.since);
    assert_eq!(changed.changes.len(), 1);
    let change = &changed.changes[0];
    assert_eq!(change.kind, ChangeKind::Environment);
    assert_eq!(change.what, "DB_PASSWORD was changed");
    assert_eq!(change.note.as_deref(), Some("The app was restarted at once."));
    assert_eq!(change.by.as_deref(), Some("Jo"));
    assert_eq!(changed.nearest(30), Some(change));
    Ok(())
}

#[laravel::test]
async fn a_change_that_ends_after_the_first_failed_check_still_came_before(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let shop = Shop::down().await?;
    let asked = shop.since.minus(20.seconds());
    shop.environment("APP_KEY", asked, 45, true).await?;
    // Somebody tries to repair it later.
    shop.environment("DB_HOST", shop.since.plus(3.minutes()), 2, true)
        .await?;

    let changed = shop.changed().await?;

    assert_eq!(changed.changes.len(), 1);
    assert_eq!(changed.changes[0].what, "APP_KEY was changed");
    assert_eq!(changed.changes[0].at, asked);
    Ok(())
}

#[laravel::test]
async fn a_deploy_that_never_went_live_changed_nothing(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let shop = Shop::down().await?;
    shop.deploy(0, DeploymentStatus::Succeeded, shop.before(41)).await?;
    shop.deploy(1, DeploymentStatus::Failed, shop.before(30)).await?;
    shop.deploy(1, DeploymentStatus::RolledBack, shop.before(20)).await?;
    shop.checks(|_| true).await?;

    let changed = shop.changed().await?;

    let [back, live] = changed.changes.as_slice() else {
        panic!("{:?}", changed.changes);
    };
    assert!(
        back.note
            .as_deref()
            .is_some_and(|note| note.contains("put the release before it back"))
    );
    assert_eq!(back.good_minutes, None);
    assert!(
        live.what
            .starts_with(&format!("{} went live", shop.releases[0].short_sha()))
    );
    assert_eq!(live.by.as_deref(), Some("Sam"));
    assert_eq!(live.good_minutes, Some(41));
    Ok(())
}

#[laravel::test]
async fn a_failed_check_after_a_deploy_is_no_good_time(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let shop = Shop::down().await?;
    shop.deploy(0, DeploymentStatus::Succeeded, shop.before(41)).await?;
    shop.checks(|minute| minute != 12).await?;

    assert_eq!(shop.changed().await?.changes[0].good_minutes, None);
    Ok(())
}

#[laravel::test]
async fn only_this_site_and_its_server_count(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let shop = Shop::down().await?;
    let server = shop.server.name.clone();
    let person = (ActorType::User, "Jo");
    for (action, target, minutes) in [
        ("env.update", "other.example.com", 1),
        ("server.postgres_restart", "another-server", 2),
        ("environment.reveal", &shop.site.domain, 3),
        ("backup.finish", &shop.site.domain, 60),
        ("server.postgres_restart", &server, 10),
        ("site.php", &shop.site.domain, 47 * 60),
        ("daemon.restart", &shop.site.domain, 49 * 60),
    ] {
        let meta = json!({ "from": "8.4", "to": "8.5" });
        shop.wrote(person, (action, "succeeded"), target, shop.before(minutes), meta)
            .await?;
    }

    assert_eq!(
        shop.whats().await?,
        [
            format!("PostgreSQL was restarted on {server}"),
            "PHP changed from 8.4 to 8.5".to_owned()
        ]
    );
    Ok(())
}

#[laravel::test]
async fn a_change_of_another_server_with_the_same_name_does_not_count(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let shop = Shop::down().await?;
    let name = shop.server.name.clone();
    let other = Server::factory().recycle(&shop.team).create().name(&name).await?;
    for (server, from, minutes) in [(&other, "2001:db8::1", 2), (&shop.server, "2001:db8::2", 5)] {
        let meta = json!({ "server": server.public_id, "from": from, "to": null });
        let sokmo = (ActorType::Sokmo, "Sokmo");
        shop.wrote(
            sokmo,
            ("server.address", "succeeded"),
            &name,
            shop.before(minutes),
            meta,
        )
        .await?;
    }

    let restart = ("server.postgres_restart", "succeeded");
    let meta = json!({ "server_id": other.id });
    shop.wrote((ActorType::User, "Jo"), restart, &name, shop.before(1), meta)
        .await?;

    let changed = shop.changed().await?;
    assert_eq!(changed.changes.len(), 1);
    assert_eq!(changed.changes[0].server, Some(shop.server.public_id));
    assert_eq!(changed.changes[0].at, shop.before(5));
    app.get("/audit")
        .acting_as(&shop.owner)
        .await
        .assert_inertia()
        .equals("entries.2.target_url", format!("/servers/{}", shop.server.public_id));
    Ok(())
}

#[laravel::test]
async fn a_removed_servers_entries_do_not_follow_its_name_to_the_replacement(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let mut shop = Shop::down().await?;
    app.travel_to(shop.before(20));
    let old = Server::factory().recycle(&shop.team).create().name("db").await?;
    let actor = (ActorType::User, "Jo");
    let restart = ("server.postgres_restart", "succeeded");
    shop.wrote(actor, restart, &old.name, shop.before(15), json!({}))
        .await?;
    old.delete().await?;

    app.travel_to(shop.before(10));
    let new = Server::factory().recycle(&shop.team).create().name("db").await?;
    update!(shop.site { database: "server", database_server_id: Some(new.id) }).await?;
    shop.wrote(actor, restart, &new.name, shop.before(5), json!({})).await?;
    app.travel_to(shop.since);

    let changed = shop.changed().await?;
    assert_eq!(changed.changes.len(), 1);
    assert_eq!(changed.changes[0].at, shop.before(5));
    assert_eq!(changed.changes[0].server, Some(new.public_id));
    app.get("/audit")
        .acting_as(&shop.owner)
        .await
        .assert_inertia()
        .equals("entries.0.target_id", new.public_id)
        .equals("entries.1.target_id", Value::Null)
        .equals("entries.1.target_url", Value::Null);
    Ok(())
}

#[laravel::test]
async fn only_an_unambiguous_server_name_counts_without_an_id(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let shop = Shop::down().await?;
    let name = &shop.server.name;
    Server::factory().create().name(name).await?;
    let actor = (ActorType::Sokmo, "Sokmo");
    for action in [
        "agent.update",
        "server.provision",
        "server.database_install",
        "server.address",
    ] {
        shop.wrote(actor, (action, "succeeded"), name, shop.before(4), json!({}))
            .await?;
    }
    assert_eq!(shop.changed().await?.changes.len(), 4);

    let other = Server::factory().recycle(&shop.team).create().name(name).await?;
    for action in ["agent.update", "server.provision", "server.database_install"] {
        let meta = json!({ "server_id": other.id });
        shop.wrote(actor, (action, "succeeded"), name, shop.before(2), meta)
            .await?;
    }
    assert!(shop.changed().await?.changes.is_empty());
    app.get("/audit")
        .acting_as(&shop.owner)
        .await
        .assert_inertia()
        .equals("entries.0.target_id", other.public_id)
        .missing("entries.0.meta.server_id")
        .equals("entries.3.target_url", Value::Null);

    Ok(())
}

#[laravel::test]
async fn the_overview_keeps_internal_server_numbers_out_of_the_diary(app: Application) -> laravel::Result<()> {
    let shop = Shop::down().await?;
    let other = Server::factory().recycle(&shop.team).create().await?;
    let moved = ("server.moved", "succeeded");
    let actor = (ActorType::User, "Jo");
    let one = json!({ "server_id": shop.server.id, "project": "Shop" });
    shop.wrote(actor, moved, &shop.server.name, shop.before(2), one).await?;
    let both = json!({ "server_ids": [shop.server.id, other.id], "project": "Shop" });
    shop.wrote(actor, moved, "two servers", shop.before(1), both).await?;
    app.get("/")
        .acting_as(&shop.owner)
        .await
        .assert_inertia()
        .equals("diary.0.meta", json!({ "project": "Shop" }))
        .equals("diary.1.meta", json!({ "project": "Shop" }))
        .equals("diary.1.target_id", shop.server.public_id);
    Ok(())
}

#[laravel::test]
async fn another_servers_entries_do_not_use_up_the_hundred_read(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let shop = Shop::down().await?;
    let name = &shop.server.name;
    let other = Server::factory().recycle(&shop.team).create().name(name).await?;
    let actor = (ActorType::Sokmo, "Sokmo");
    let action = ("agent.update", "succeeded");
    let meta = json!({ "server_id": shop.server.id });
    shop.wrote(actor, action, name, shop.before(10), meta).await?;
    for _ in 0..100 {
        let meta = json!({ "server": other.public_id });
        shop.wrote(actor, action, name, shop.before(1), meta).await?;
    }
    let changed = shop.changed().await?;
    assert_eq!(changed.changes.len(), 1);
    assert_eq!(changed.changes[0].server, Some(shop.server.public_id));
    Ok(())
}

#[laravel::test]
async fn each_installation_names_who_asked_on_that_server(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let mut shop = Shop::down().await?;
    let name = &shop.server.name;
    let database = Server::factory().recycle(&shop.team).create().name(name).await?;
    update!(shop.site { database: "server", database_server_id: Some(database.id) }).await?;
    let action = "server.database_install";
    for (server, who) in [(&shop.server, "Jo"), (&database, "Sam")] {
        let meta = json!({ "server_id": server.id });
        shop.wrote((ActorType::User, who), (action, "started"), name, shop.before(4), meta)
            .await?;
    }
    let pending = shop.changed().await?;
    assert_eq!(pending.changes.len(), 2);
    for (server, who) in [(&shop.server, "Jo"), (&database, "Sam")] {
        assert!(
            pending
                .changes
                .iter()
                .any(|change| { change.server == Some(server.public_id) && change.by.as_deref() == Some(who) })
        );
    }
    for (server, minutes) in [(&shop.server, 2), (&database, 1)] {
        let meta = json!({ "server": server.public_id });
        shop.wrote(
            (ActorType::Sokmo, "Sokmo"),
            (action, "succeeded"),
            name,
            shop.before(minutes),
            meta,
        )
        .await?;
    }
    let changed = shop.changed().await?;
    let people: Vec<_> = changed.changes.iter().map(|c| (c.server, c.by.as_deref())).collect();
    assert_eq!(
        people,
        [
            (Some(database.public_id), Some("Sam")),
            (Some(shop.server.public_id), Some("Jo"))
        ]
    );
    Ok(())
}

#[laravel::test]
async fn a_change_of_the_environment_says_how_the_app_took_it(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let shop = Shop::down().await?;
    let person = (ActorType::User, "Jo");
    for (minutes, restarted, health) in [(1, true, json!(500)), (2, true, json!(0)), (3, false, json!(null))] {
        let meta = json!({ "keys": ["DB_PASSWORD"], "restarted": restarted, "health": health });
        let at = shop.before(minutes);
        shop.wrote(person, ("env.update", "failed"), &shop.site.domain, at, meta)
            .await?;
    }
    let meta = json!({ "changed": ["memory for one request from 128 MB to 256 MB", "time from 30 s to 60 s"] });
    let at = shop.before(4);
    shop.wrote(person, ("site.php_settings", "succeeded"), &shop.site.domain, at, meta)
        .await?;

    let changed = shop.changed().await?;
    let notes: Vec<_> = changed
        .changes
        .iter()
        .map(|change| change.note.as_deref().unwrap_or_default())
        .collect();
    assert_eq!(
        notes,
        [
            "The app was restarted at once, and its health check answered 500.",
            "The app was restarted at once, and its health check got no answer.",
            "It did not reach the app.",
            "Memory for one request from 128 MB to 256 MB, time from 30 s to 60 s.",
        ]
    );
    Ok(())
}

#[laravel::test]
async fn a_server_that_started_again_is_a_change(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let shop = Shop::down().await?;
    create!(ServerMetric {
        server_id: shop.server.id,
        captured_at: laravel::now().timestamp(),
        // It was on again a minute after the first failed check.
        uptime_seconds: 5 * 60,
    })
    .await?;

    let changed = shop.changed().await?;

    assert_eq!(
        changed.changes[0].what,
        format!("{} was started again", shop.server.name)
    );
    assert_eq!(changed.changes[0].by, None);
    assert_eq!(changed.changes[0].at, shop.since);
    Ok(())
}

#[laravel::test]
async fn packages_that_the_server_installed_are_a_change(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let mut shop = Shop::down().await?;
    assert!(!shop.changed().await?.sees_updates);
    update!(shop.server {
        ssh_user: "sokmo",
        agent_version: Some("0.15.0"),
    })
    .await?;
    let program = |source: &str, from: &str, to: &str| ProgramChange {
        source: source.into(),
        from: from.into(),
        to: to.into(),
        packages: 1,
    };
    let nginx = program("nginx", "1.30.1-1", "1.30.2-1");
    for (record, minutes, automatic, programs) in [
        (1, 1, true, vec![nginx.clone(), program("bash", "5.2", "5.3")]),
        (2, 60, false, vec![nginx.clone()]),
        // Sokmo updated its agent, which has its own line, and this was too long ago.
        (3, 30, false, vec![program("sokmo-agent", "0.15.0", "0.15.1")]),
        (4, 49 * 60, true, vec![nginx]),
    ] {
        create!(ServerChange {
            server_id: shop.server.id,
            record,
            happened_at: shop.before(minutes),
            checked_at: shop.before(minutes),
            checked_by_server: 1u64,
            restarted: false,
            automatic,
            programs: Json(programs),
            more_programs: 0,
            sites: 1,
            stopped: Json(Vec::new()),
            more_stopped: 0,
            services: Json(Vec::new()),
            told_services: Some(Json(Vec::new())),
            told_sites: Json(Vec::new()),
        })
        .await?;
    }

    let changed = shop.changed().await?;
    assert!(changed.sees_updates);
    let name = &shop.server.name;
    let said: Vec<_> = changed
        .changes
        .iter()
        .map(|change| (change.kind, change.what.as_str(), change.note.clone().unwrap()))
        .collect();
    assert_eq!(
        said,
        [
            (
                ChangeKind::Packages,
                "Nginx was updated from 1.30.1 to 1.30.2, with one other program",
                format!("{name} installed it by itself.")
            ),
            (
                ChangeKind::Packages,
                "Nginx was updated from 1.30.1 to 1.30.2",
                format!("On {name}.")
            ),
        ]
    );
    assert_eq!(changed.changes[0].server, Some(shop.server.public_id));
    Ok(())
}

#[laravel::test]
async fn the_page_says_it_when_nothing_changed_and_nothing_while_the_site_is_up(
    app: Application,
) -> laravel::Result<()> {
    let mut shop = Shop::down().await?;
    let address = format!("/sites/{}", shop.site.public_id);

    app.get(&address)
        .acting_as(&shop.owner)
        .await
        .assert_inertia()
        .equals("what_changed.changes", json!([]))
        .equals("what_changed.hours", 48)
        .equals("what_changed.more", 0);
    app.get(format!("{address}/environment"))
        .acting_as(&shop.owner)
        .await
        .assert_inertia()
        .equals("what_changed", Value::Null);

    let site = &mut shop.site;
    update!(site { status: SiteStatus::Up }).await?;
    app.get(&address)
        .acting_as(&shop.owner)
        .await
        .assert_inertia()
        .equals("what_changed", Value::Null);
    Ok(())
}

#[laravel::test]
async fn the_page_lists_the_nearest_five(app: Application) -> laravel::Result<()> {
    let shop = Shop::down().await?;
    for minutes in 1..=7 {
        shop.environment(&format!("KEY_{minutes}"), shop.before(minutes), 1, false)
            .await?;
    }

    app.get(format!("/sites/{}", shop.site.public_id))
        .acting_as(&shop.owner)
        .await
        .assert_inertia()
        .has_count("what_changed.changes", 5)
        .equals("what_changed.changes.0.what", "KEY_1 was changed")
        .equals("what_changed.changes.0.note", "The app was not restarted after it.")
        .equals("what_changed.more", 2);
    Ok(())
}
