//! What the overview says of a team: how its sites are, what is wrong with one line for each cause, and
//! the servers that have something to see.

use crate::support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use app::models::{
    Deployment, DeploymentStatus, HealthCheck, Server, ServerMetric, ServerStatus, Site, SiteDatabase, SiteStatus,
    Team, User,
};
use app::notifications::SiteMonitor;
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

fn now() -> Timestamp {
    "2026-12-19T12:00:00Z".parse().expect("a time")
}

fn ago(minutes: i64) -> Timestamp {
    now().minus(minutes.minutes())
}

async fn server(team: &Team, name: &str) -> laravel::Result<Server> {
    Server::factory().recycle(team).create().name(name).await
}

async fn site(team: &Team, server: &Server, name: &str, status: SiteStatus) -> laravel::Result<Site> {
    let port = 9000 + i32::try_from(Site::query().count().await?)?;
    Site::factory()
        .recycle(team)
        .for_(Site::server, server)
        .create()
        .name(name)
        .status(status)
        .port(port)
        .await
}

async fn check(site: &Site, code: i32, ms: Option<i32>, minutes_ago: i64) -> laravel::Result<()> {
    create!(HealthCheck {
        site: site,
        status_code: code,
        response_ms: ms,
        checked_at: ago(minutes_ago),
    })
    .await?;
    Ok(())
}

/// A site whose last check failed with `code`.
async fn down(team: &Team, server: &Server, name: &str, code: i32, minutes_ago: i64) -> laravel::Result<Site> {
    let site = site(team, server, name, SiteStatus::Down).await?;
    create!(SiteMonitor {
        site_id: site.id,
        down_since: ago(minutes_ago),
    })
    .await?;
    check(&site, code, None, 1).await?;
    Ok(site)
}

async fn overview(app: &Application, user: &User) -> Value {
    let page = app.get("/").acting_as(user).await;
    page.assert_ok();
    json!(page.assert_inertia().page().props)
}

fn kinds(page: &Value) -> Vec<&str> {
    let lines = page["troubles"].as_array().expect("the lines");
    lines.iter().filter_map(|line| line["kind"].as_str()).collect()
}

#[laravel::test]
async fn sites_that_are_down_are_one_line_for_each_cause(app: Application) -> laravel::Result<()> {
    app.travel_to(now());
    let (user, team) = support::owner().await?;
    let (one, two) = (server(&team, "web-1").await?, server(&team, "web-2").await?);
    for name in ["a", "b", "c"] {
        down(&team, &one, name, 500, 10).await?;
    }
    down(&team, &two, "alone", 0, 20).await?;
    // Another team's trouble is not this one's.
    let (_, other) = support::owner().await?;
    down(&other, &server(&other, "theirs").await?, "theirs", 500, 10).await?;

    let page = overview(&app, &user).await;
    assert_eq!(kinds(&page), ["sites", "site"]);
    assert_eq!(page["troubles"][0]["sites"], 3);
    assert_eq!(page["troubles"][0]["server_name"], "web-1");
    assert_eq!(page["troubles"][1]["name"], "alone");
    assert_eq!(page["troubles"][1]["status_code"], 0);
    assert_eq!(page["troubles"][1]["since"], "2026-12-19T11:40:00Z");
    assert_eq!(page["troubles_total"], 2);

    // The same answer from different servers is one cause, too.
    let three = server(&team, "web-3").await?;
    down(&team, &two, "d", 502, 5).await?;
    down(&team, &three, "e", 502, 5).await?;
    down(&team, &three, "f", 502, 5).await?;
    let page = overview(&app, &user).await;
    assert_eq!(kinds(&page), ["same_answer", "sites", "site"]);
    assert_eq!(page["troubles"][0]["status_code"], 502);
    assert_eq!(page["troubles"][0]["names"], json!(["d", "e", "f"]));
    Ok(())
}

#[laravel::test]
async fn sites_that_went_down_soon_after_their_deploy_are_one_line(app: Application) -> laravel::Result<()> {
    app.travel_to(now());
    let (user, team) = support::owner().await?;
    for (index, minutes_after) in [2, 14, 16].into_iter().enumerate() {
        let (mut site, releases) = support::site_with_releases(&team, 1).await?;
        update!(site {
            name: format!("site-{index}"),
            status: SiteStatus::Down,
            current_release_id: releases[0].id,
        })
        .await?;
        Deployment::factory()
            .recycle(&team)
            .for_(Deployment::site, &site)
            .for_(Deployment::release, &releases[0])
            .create()
            .status(DeploymentStatus::Succeeded)
            .created_at(ago(60))
            .await?;
        create!(SiteMonitor {
            site_id: site.id,
            down_since: ago(60 - minutes_after),
        })
        .await?;
    }

    let page = overview(&app, &user).await;
    assert_eq!(kinds(&page), ["after_deploy", "site"]);
    assert_eq!(page["troubles"][0]["sites"], 2);
    assert_eq!(page["troubles"][1]["after_deploy"], false);
    // Its link leads to these two.
    let sites = app.get("/sites").acting_as(&user).await;
    let sites = json!(sites.assert_inertia().page().props)["sites"].clone();
    let after = sites
        .as_array()
        .map(|sites| sites.iter().filter(|site| site["after_deploy"] == true).count());
    assert_eq!(after, Some(2));
    Ok(())
}

#[laravel::test]
async fn an_unreachable_server_says_how_many_of_its_sites_are_down(app: Application) -> laravel::Result<()> {
    app.travel_to(now());
    let (user, team) = support::owner().await?;
    let mut silent = server(&team, "silent").await?;
    update!(silent {
        metrics_failures: 2,
        metrics_failed_at: ago(30),
    })
    .await?;
    site(&team, &silent, "up", SiteStatus::Up).await?;
    down(&team, &silent, "down", 502, 25).await?;
    let mut failed = server(&team, "failed").await?;
    update!(failed {
        status: ServerStatus::Failed,
        provision_step: 3
    })
    .await?;

    let page = overview(&app, &user).await;
    assert_eq!(kinds(&page), ["unreachable", "setup_failed"]);
    assert_eq!(page["troubles"][0]["sites"], 2);
    assert_eq!(page["troubles"][0]["down"], 1);
    assert_eq!(page["troubles"][1]["step"], 3);
    assert_eq!(page["map"]["servers"][0]["name"], "silent");
    assert_eq!(page["map"]["servers"][0]["unreachable_since"], "2026-12-19T11:30:00Z");
    Ok(())
}

#[laravel::test]
async fn six_servers_have_a_line_with_every_site_that_is_not_up(app: Application) -> laravel::Result<()> {
    app.travel_to(now());
    let (user, team) = support::owner().await?;
    for number in 1..=8 {
        let server = server(&team, &format!("web-{number}")).await?;
        for index in 0..2 {
            let site = site(&team, &server, &format!("s{number}-{index}"), SiteStatus::Up).await?;
            check(&site, 200, Some(if number == 8 { 900 } else { 80 }), 1).await?;
        }
    }

    let page = overview(&app, &user).await;
    assert_eq!(
        page["summary"]["sites"],
        json!({ "down": 0, "slow": 2, "deploying": 0, "unchecked": 0, "waiting": 0, "up": 14 })
    );
    // Nothing is down, so the slow sites are the only line, and few fine servers stand beside it.
    assert_eq!(kinds(&page), ["slow"]);
    let map = &page["map"];
    assert_eq!(map["servers"][0]["name"], "web-8");
    assert_eq!(map["servers"][0]["sites"][0]["state"], "slow");
    assert_eq!(map["servers"].as_array().map(Vec::len), Some(2));
    assert_eq!(map["rest"]["servers"], 6);
    assert_eq!(map["rest"]["unsettled"], false);
    // Sixteen sites on eight servers have neither a list nor cards.
    assert_eq!(page["sites"], json!([]));
    assert_eq!(page["servers"], json!([]));

    HealthCheck::query().delete().await?;
    let page = overview(&app, &user).await;
    assert_eq!(page["map"]["servers"].as_array().map(Vec::len), Some(6));
    Ok(())
}

#[laravel::test]
async fn a_small_team_gets_its_sites_and_how_full_its_server_is(app: Application) -> laravel::Result<()> {
    app.travel_to(now());
    let (user, team) = support::owner().await?;
    let web = server(&team, "web-1").await?;
    for index in 0..12 {
        site(&team, &web, &format!("site-{index:02}"), SiteStatus::Up).await?;
    }
    down(&team, &web, "zoo", 500, 3).await?;

    let page = overview(&app, &user).await;
    let sites = page["sites"].as_array().expect("the sites");
    assert_eq!(sites.len(), 10);
    assert_eq!(sites[0]["name"], "zoo");
    assert_eq!(page["servers"].as_array().map(Vec::len), Some(1));
    Ok(())
}

#[laravel::test]
async fn the_answer_times_leave_a_gap_where_no_check_was(app: Application) -> laravel::Result<()> {
    app.travel_to(now());
    let (user, team) = support::owner().await?;
    let web = server(&team, "web-1").await?;
    for (index, ms) in [100, 200, 300].into_iter().enumerate() {
        let site = site(&team, &web, &format!("s{index}"), SiteStatus::Up).await?;
        check(&site, 200, Some(ms), 1).await?;
        check(&site, 500, Some(9_000), 5).await?;
        // Older than the hour.
        check(&site, 200, Some(5_000), 61).await?;
    }

    let page = overview(&app, &user).await;
    let times = &page["answer_times"];
    let points = times["points"].as_array().expect("the points");
    assert_eq!(times["typical"], 200.0);
    assert_eq!(points.len(), 30);
    assert_eq!(points[29]["typical"], 200.0);
    assert_eq!(points[29]["checks"], 3);
    // Failed checks say nothing about how fast a site is.
    assert_eq!(points[27]["typical"], Value::Null);
    assert_eq!(points[27]["failed"], 3);
    assert_eq!(points[10]["checks"], 0);
    Ok(())
}

#[laravel::test]
async fn more_than_three_servers_are_marks_and_a_server_measured_long_ago_is_none(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to(now());
    let (user, team) = support::owner().await?;
    for number in 1..=5 {
        let web = server(&team, &format!("web-{number}")).await?;
        create!(ServerMetric {
            server_id: web.id,
            captured_at: ago(if number == 5 { 600 } else { 1 }),
            root_used_percent: Some(90i16 + number),
            mem_used_percent: Some(40i16),
            load_1m: Some(1.0),
            cpus: Some(2),
        })
        .await?;
        if number == 3 {
            let usage = overview(&app, &user).await["usage"].clone();
            assert_eq!(usage, json!([]), "three have their levels beside their names");
        }
    }
    let page = overview(&app, &user).await;
    let usage = page["usage"].as_array().expect("the levels");
    assert_eq!(usage.len(), 4);
    let first = usage.iter().find(|level| level["name"] == "web-1").expect("web-1");
    assert_eq!(
        (&first["cpu"], &first["memory"], &first["disk"]),
        (&json!(50.0), &json!(40), &json!(91))
    );
    Ok(())
}

#[laravel::test]
async fn the_page_of_a_server_counts_only_its_own_sites(app: Application) -> laravel::Result<()> {
    app.travel_to(now());
    let (user, team) = support::owner().await?;
    let (own, releases) = support::site_with_releases(&team, 1).await?;
    let other = site(&team, &server(&team, "other").await?, "elsewhere", SiteStatus::Up).await?;
    check(&own, 200, Some(100), 1).await?;
    check(&other, 200, Some(900), 1).await?;
    for site in [&own, &own, &other] {
        Deployment::factory()
            .recycle(&team)
            .for_(Deployment::site, site)
            .for_(Deployment::release, &releases[0])
            .create()
            .status(DeploymentStatus::Succeeded)
            .await?;
    }

    for site in [&own, &other] {
        create!(SiteDatabase {
            site_id: site.id,
            name: site.slug.as_str(),
            username: site.slug.as_str(),
        })
        .await?;
    }
    let mut host = Server::find_or_fail(own.server_id).await?;
    update!(host {
        host_key: Some("ssh-ed25519 AAAA"),
    })
    .await?;
    let page = app.get(format!("/servers/{}", host.public_id)).acting_as(&user).await;
    page.assert_ok();
    let page = json!(page.assert_inertia().page().props);
    assert_eq!(page["answer_times"]["typical"], 100.0);
    assert_eq!(page["deploys_per_day"][13]["succeeded"], 2);
    let contents = &page["contents"];
    assert_eq!(contents["databases"], 1);
    assert_eq!(contents["backed_up"], 0);
    assert_eq!(contents["latest_deploy"]["site"], own.name.as_str());
    assert_eq!(contents["others"], json!([]));
    let access = app
        .get(format!("/servers/{}/access", host.public_id))
        .acting_as(&user)
        .await;
    access
        .assert_inertia()
        .missing("answer_times")
        .missing("contents")
        .missing("deploys_per_day");
    assert_eq!(overview(&app, &user).await["deploys_per_day"][13]["succeeded"], 3);
    Ok(())
}

#[laravel::test]
async fn it_names_the_last_deploy_that_went_back_only_while_nothing_is_down(app: Application) -> laravel::Result<()> {
    app.travel_to(now());
    let (user, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 1).await?;
    Deployment::factory()
        .recycle(&team)
        .for_(Deployment::site, &site)
        .for_(Deployment::release, &releases[0])
        .create()
        .status(DeploymentStatus::RolledBack)
        .finished_at(ago(30))
        .await?;
    assert_eq!(overview(&app, &user).await["went_back"]["site"], site.name.as_str());

    update!(site {
        status: SiteStatus::Down
    })
    .await?;
    assert_eq!(overview(&app, &user).await["went_back"], Value::Null);
    Ok(())
}

#[laravel::test]
async fn more_sites_and_servers_need_no_more_queries(app: Application) -> laravel::Result<()> {
    app.travel_to(now());
    let (user, team) = support::owner().await?;
    let fill = async |servers: usize| -> laravel::Result<()> {
        for number in 0..servers {
            let taken = Server::query().count().await?;
            let server = server(&team, &format!("web-{taken}-{number}")).await?;
            for index in 0..4 {
                let status = if index == 0 { SiteStatus::Down } else { SiteStatus::Up };
                let site = site(&team, &server, &format!("s{taken}-{index}"), status).await?;
                check(&site, if index == 0 { 500 } else { 200 }, Some(80), 1).await?;
            }
        }
        Ok(())
    };
    let count = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&count);
    db::listen(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    let queries = async || {
        let before = count.load(Ordering::SeqCst);
        overview(&app, &user).await;
        count.load(Ordering::SeqCst) - before
    };

    fill(5).await?;
    // The first visit also notes when they were last active.
    overview(&app, &user).await;
    let few = queries().await;
    fill(10).await?;
    assert_eq!(queries().await, few);
    Ok(())
}
