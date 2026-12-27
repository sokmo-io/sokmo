//! The parts of a server's page: each has an address and only its own props, and every role reads
//! them. A server that is not set up, or whose host key is not known, has one page. The overview
//! says how long the disk lasts only when the readings can say so.

use crate::support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use app::http::resources::{MetricsSnapshot, ServerMetrics};
use app::models::{
    Deployment, DeploymentStatus, HealthCheck, Server, ServerMetric, ServerStatus, Site, SiteDatabase, SiteStatus,
    Team, TeamRole, User,
};
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const GB: i64 = 1_000_000_000;
const TABS: [&str; 9] = [
    "",
    "/sites",
    "/databases",
    "/backups",
    "/access",
    "/updates",
    "/tuning",
    "/settings",
    "/logs",
];

/// A server that is set up, with a host key that Sokmo trusts.
async fn settled(team: &Team) -> laravel::Result<Server> {
    let mut server = Server::factory().recycle(team).create().await?;
    update!(server {
        host_key: "ssh-ed25519 AAAAexample",
        host_key_fingerprint: "SHA256:example"
    })
    .await?;
    Ok(server)
}

/// A site on the server with a database, so that every list has a row.
async fn site_with_database(team: &Team, server: &Server) -> laravel::Result<Site> {
    let site = Site::factory()
        .recycle(team)
        .for_(Site::server, server)
        .create()
        .await?;
    let name = format!("site_{}", site.id);
    create!(SiteDatabase {
        site: &site,
        name: &name,
        username: &name
    })
    .await?;
    Ok(site)
}

fn address(server: &Server, tab: &str) -> String {
    format!("/servers/{}{tab}", server.public_id)
}

/// A reading of a 100 GB disk, `hours` ago.
async fn reading(server: &Server, hours: i64, used: i64) -> laravel::Result<ServerMetric> {
    create!(ServerMetric {
        server_id: server.id,
        captured_at: laravel::now().minus(hours.hours()),
        root_total_bytes: Some(100 * GB),
        root_used_bytes: Some(used),
        root_free_bytes: Some(100 * GB - used),
        root_used_percent: Some((used / GB) as i16),
        home_same_fs: Some(true),
        reboot_required: Some(false),
    })
    .await
}

async fn disk(app: &Application, user: &User, server: &Server) -> Value {
    app.get(address(server, ""))
        .acting_as(user)
        .await
        .assert_ok()
        .assert_inertia()
        .prop("disk")
        .cloned()
        .unwrap_or(Value::Null)
}

#[laravel::test]
async fn each_tab_has_an_address_and_only_its_own_props(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = settled(&team).await?;
    site_with_database(&team, &server).await?;
    reading(&server, 0, 40 * GB).await?;

    // Props that only some tabs send. The header needs the server, its sites and the disk on all of them.
    for (tab, name, sends) in [
        ("", "overview", &["metrics"][..]),
        ("/sites", "sites", &["read_at"]),
        ("/databases", "databases", &["databases.0"]),
        ("/backups", "backups", &["backups.sites.0"]),
        ("/access", "access", &[]),
        ("/updates", "updates", &["snapshot"]),
        ("/settings", "settings", &["steps.0"]),
        ("/logs", "logs", &["logs.sources.0"]),
    ] {
        let response = app.get(address(&server, tab)).acting_as(&owner).await;
        let page = response.assert_ok().assert_inertia();
        page.component("Servers/Show").equals("tab", name);
        for prop in [
            "metrics",
            "snapshot",
            "steps.0",
            "read_at",
            "databases.0",
            "backups.sites.0",
            "logs.sources.0",
        ] {
            let value = page.prop(prop).cloned().unwrap_or(Value::Null);
            assert_eq!(!value.is_null(), sends.contains(&prop), "{prop} on {name}");
        }
        page.has("server.id")
            .has("sites.0.id")
            .equals("disk.used_percent", 40)
            .equals("reading.reboot_required", false)
            .has("reading.at");
    }

    app.get(address(&server, "/files"))
        .acting_as(&owner)
        .await
        .assert_not_found();
    Ok(())
}

#[laravel::test]
async fn the_lists_get_what_decides_the_state_of_a_server(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = settled(&team).await?;
    reading(&server, 1, 95 * GB).await?;
    // Another server and another team, whose sites are not counted here.
    support::site_with_releases(&team, 1).await?;
    support::site_with_releases(&support::owner().await?.1, 1).await?;
    // A site counts once, by its worst.
    for (status, answer, deploy) in [
        (SiteStatus::Down, 20, Some(DeploymentStatus::Failed)),
        (SiteStatus::Up, 900, Some(DeploymentStatus::RolledBack)),
        (SiteStatus::Up, 30, Some(DeploymentStatus::RolledBack)),
        (SiteStatus::Waiting, 30, Some(DeploymentStatus::Failed)),
        (SiteStatus::Up, 900, Some(DeploymentStatus::Queued)),
        (SiteStatus::Up, 30, Some(DeploymentStatus::Succeeded)),
        (SiteStatus::Up, 30, None),
    ] {
        let mut site = Site::factory()
            .recycle(&team)
            .for_(Site::server, &server)
            .create()
            .await?;
        update!(site { status }).await?;
        for (response_ms, minutes) in [(2000, 5), (answer, 1)] {
            create!(HealthCheck {
                site: &site,
                status_code: 200,
                response_ms,
                checked_at: laravel::now().minus(minutes.minutes()),
            })
            .await?;
        }
        if let Some(status) = deploy {
            let mut deployment = Deployment::factory()
                .recycle(&team)
                .for_(Deployment::site, &site)
                .create()
                .await?;
            update!(deployment { status }).await?;
        }
    }

    let page = app.get("/servers").acting_as(&owner).await;
    let servers = page
        .assert_ok()
        .assert_inertia()
        .prop("servers")
        .cloned()
        .unwrap_or_default();
    let found: Value = app.get("/search").acting_as(&owner).await.json();
    for list in [&servers, &found["servers"]] {
        let marks = |id| {
            &list
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["id"] == json!(id))
                .unwrap()["marks"]
        };
        let these = marks(server.public_id);
        assert_eq!(
            [
                &these["down"],
                &these["slow"],
                &these["failed"],
                &these["disk_almost_full"]
            ],
            [&json!(1), &json!(1), &json!(2), &json!(true)]
        );
        assert!(these["measured_at"].is_string());
    }
    Ok(())
}

#[laravel::test]
async fn every_role_reads_every_tab_but_the_logs_and_another_team_reads_none(app: Application) -> laravel::Result<()> {
    let (stranger, _) = support::owner().await?;
    for role in [TeamRole::Owner, TeamRole::Admin, TeamRole::Deployer, TeamRole::Viewer] {
        let manages = matches!(role, TeamRole::Owner | TeamRole::Admin);
        let (user, team) = support::member(role).await?;
        let server = settled(&team).await?;
        site_with_database(&team, &server).await?;
        for tab in TABS {
            let response = app.get(address(&server, tab)).acting_as(&user).await;
            if tab == "/logs" && !manages {
                response.assert_forbidden();
            } else {
                response.assert_ok().assert_inertia().equals("can_manage", manages);
            }
            app.get(address(&server, tab))
                .acting_as(&stranger)
                .await
                .assert_not_found();
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_server_that_is_not_set_up_or_not_trusted_has_one_page(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let mut waiting = settled(&team).await?;
    update!(waiting {
        status: ServerStatus::Waiting
    })
    .await?;
    let mut provisioning = settled(&team).await?;
    update!(provisioning {
        status: ServerStatus::Provisioning
    })
    .await?;
    let unknown = Server::factory().recycle(&team).create().await?;

    for server in [waiting, provisioning, unknown] {
        for tab in &TABS[1..] {
            app.get(address(&server, tab))
                .acting_as(&owner)
                .await
                .assert_redirect_to(address(&server, ""));
        }
        app.get(address(&server, ""))
            .acting_as(&owner)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("tab", Value::Null)
            .has("steps.0");
    }
    Ok(())
}

#[laravel::test]
async fn a_disk_that_fills_steadily_has_a_date(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let (owner, team) = support::owner().await?;
    let server = settled(&team).await?;
    // 2 GB a day for 6 days, with 40 GB left: full in 20 days.
    for day in 0..=6 {
        reading(&server, day * 24, (60 - 2 * day) * GB).await?;
    }
    let disk = disk(&app, &owner, &server).await;
    assert_eq!(disk["almost_full"], true);
    assert_eq!(disk["grew_bytes"], json!(12 * GB));
    assert_eq!(disk["over_days"], 6);
    let full = laravel::now().plus(20.days()).to_string();
    assert_eq!(disk["full_at"].as_str().unwrap_or_default()[..13], full[..13]);

    // Without a new reading for an hour, nobody knows.
    app.travel(1.hours());
    let stale = app.get(address(&server, "")).acting_as(&owner).await;
    stale
        .assert_inertia()
        .missing("disk.full_at")
        .equals("disk.almost_full", false);
    Ok(())
}

#[laravel::test]
async fn a_disk_gets_no_date_from_a_jump_a_short_history_or_a_slow_rise(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let (owner, team) = support::owner().await?;

    let jump = settled(&team).await?;
    for day in 0..=6 {
        reading(&jump, day * 24, if day == 0 { 70 * GB } else { 40 * GB }).await?;
    }
    let jump = disk(&app, &owner, &jump).await;
    assert_eq!(jump["grew_bytes"], json!(30 * GB));
    assert!(jump["full_at"].is_null() && jump["almost_full"] == false);

    let short = settled(&team).await?;
    for hour in 0..12 {
        reading(&short, hour, (60 - hour) * GB).await?;
    }
    let short = disk(&app, &owner, &short).await;
    assert!(short["full_at"].is_null() && short["grew_bytes"].is_null());

    // 100 MB a day, with 40 GB left: more than a year.
    let slow = settled(&team).await?;
    for day in 0..=6 {
        reading(&slow, day * 24, 60 * GB - day * GB / 10).await?;
    }
    assert!(disk(&app, &owner, &slow).await["full_at"].is_null());

    // Without a trend, 90 % is almost full.
    let full = settled(&team).await?;
    reading(&full, 0, 90 * GB).await?;
    assert_eq!(disk(&app, &owner, &full).await["almost_full"], true);

    // A server without readings has no disk to speak of.
    assert!(disk(&app, &owner, &settled(&team).await?).await.is_null());
    Ok(())
}

#[laravel::test]
async fn a_tab_runs_the_same_queries_for_3_sites_as_for_30(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let few = settled(&team).await?;
    let many = settled(&team).await?;
    for (server, sites) in [(&few, 3), (&many, 30)] {
        for _ in 0..sites {
            site_with_database(&team, server).await?;
        }
        reading(server, 0, 40 * GB).await?;
    }

    let queries = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&queries);
    db::listen(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    // The first request of a person reads what the later ones find in the session.
    app.get(address(&few, "")).acting_as(&owner).await.assert_ok();
    for tab in TABS {
        let mut counts = [0; 2];
        for (count, server) in counts.iter_mut().zip([&few, &many]) {
            let before = queries.load(Ordering::SeqCst);
            app.get(address(server, tab)).acting_as(&owner).await.assert_ok();
            *count = queries.load(Ordering::SeqCst) - before;
        }
        assert_eq!(counts[0], counts[1], "{tab} asks more for more sites");
    }
    Ok(())
}

#[laravel::test]
async fn a_measurement_saved_while_the_page_loads_waits_for_the_next_answer(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let server = settled(&team).await?;
    reading(&server, 2, 40 * GB).await?;
    reading(&server, 1, 40 * GB).await?;
    let latest = MetricsSnapshot::latest(server.id).await?.expect("a measurement");
    let at = latest.captured_at;
    reading(&server, 0, 44 * GB).await?;

    let metrics = ServerMetrics::with(latest, server.id).await?;
    let shown: Vec<_> = metrics.series.iter().map(|point| point.captured_at).collect();
    assert_eq!(shown.len(), 2);
    assert_eq!(shown.last(), Some(&at));
    Ok(())
}
