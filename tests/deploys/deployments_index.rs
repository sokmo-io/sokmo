use crate::support;

use app::models::{Deployment, DeploymentStatus, Release, Server, Site, Team, TeamRole, User};
use laravel::db;
use laravel::model::update;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

async fn site_on(team: &Team, server: &Server, name: &str, port: i32) -> laravel::Result<(Site, Release)> {
    let site = Site::factory()
        .recycle(team)
        .recycle(server)
        .create()
        .name(name)
        .port(port)
        .await?;
    let release = Release::factory().for_(Release::site, &site).create().await?;
    Ok((site, release))
}

async fn deploy(
    site: &Site,
    release: &Release,
    status: DeploymentStatus,
    created_at: Timestamp,
) -> laravel::Result<Deployment> {
    Deployment::factory()
        .recycle(&Team::find_or_fail(site.team_id).await?)
        .recycle(site)
        .recycle(release)
        .create()
        .status(status)
        .created_at(created_at)
        .await
}

async fn open(app: &Application, user: &User, path: &str) -> TestResponse {
    let response = app.get(path).acting_as(user).await;
    response.assert_ok().assert_inertia().component("Deployments/Index");
    response
}

fn text(response: &TestResponse, path: &str) -> Option<String> {
    response
        .assert_inertia()
        .prop(path)
        .and_then(|value| value.as_str())
        .map(str::to_owned)
}

fn ids(response: &TestResponse, group: &str) -> Vec<String> {
    let page = response.assert_inertia();
    let rows = page.prop(group).and_then(|rows| rows.as_array()).unwrap();
    rows.iter().map(|row| row["id"].as_str().unwrap().to_owned()).collect()
}

fn public_ids(deployments: &[&Deployment]) -> Vec<String> {
    deployments.iter().map(|d| d.public_id.to_string()).collect()
}

#[laravel::test]
async fn only_the_current_teams_deployments_are_listed(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (_, other) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let other_server = Server::factory().recycle(&other).create().await?;
    let (site, release) = site_on(&team, &server, "shop", 9001).await?;
    let (theirs, their_release) = site_on(&other, &other_server, "secret", 9002).await?;
    let now = laravel::now().timestamp();
    let mine = deploy(&site, &release, DeploymentStatus::Succeeded, now).await?;
    let running = deploy(&site, &release, DeploymentStatus::Running, now).await?;
    deploy(&theirs, &their_release, DeploymentStatus::Failed, now).await?;
    deploy(&theirs, &their_release, DeploymentStatus::Queued, now).await?;

    let page = open(&app, &user, "/deployments").await;
    assert_eq!(ids(&page, "deployments"), public_ids(&[&mine]));
    assert_eq!(ids(&page, "active"), public_ids(&[&running]));

    let page = open(&app, &user, &format!("/deployments?site={}", theirs.public_id)).await;
    page.assert_inertia().equals("filters.site", json!(null));
    assert_eq!(ids(&page, "deployments"), public_ids(&[&mine]));
    assert_eq!(ids(&page, "active"), public_ids(&[&running]));
    Ok(())
}

#[laravel::test]
async fn guests_sign_in_first_and_viewers_may_read(app: Application) -> laravel::Result<()> {
    app.get("/deployments").await.assert_redirect_to("/login");
    let (viewer, _) = support::member(TeamRole::Viewer).await?;
    open(&app, &viewer, "/deployments")
        .await
        .assert_inertia()
        .has_count("active", 0)
        .has_count("deployments", 0)
        .equals("newer_page", json!(null))
        .equals("older_page", json!(null));
    Ok(())
}

#[laravel::test]
async fn a_row_has_the_site_the_commit_and_the_run(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 2).await?;
    let start: Timestamp = "2026-12-20T10:00:00Z".parse()?;
    let first = deploy(&site, &releases[1], DeploymentStatus::Succeeded, start).await?;
    deploy(
        &site,
        &releases[1],
        DeploymentStatus::Succeeded,
        start.plus(1.minutes()),
    )
    .await?;
    deploy(
        &site,
        &releases[0],
        DeploymentStatus::Succeeded,
        start.plus(2.minutes()),
    )
    .await?;
    update!(Deployment::query().filter(Deployment::id.eq(first.id)) {
        started_at: Some(start.plus(2.seconds())),
        finished_at: Some(start.plus(44.seconds())),
    })
    .await?;

    open(&app, &user, "/deployments")
        .await
        .assert_inertia()
        .equals("deployments.2.site.name", site.name.as_str())
        .equals("deployments.2.site.branch", site.branch.as_str())
        .equals("deployments.2.site.repository", site.repository.as_str())
        .equals("deployments.2.full_sha", releases[1].sha.as_str())
        .equals("deployments.2.sha", releases[1].short_sha())
        .equals("deployments.2.message", releases[1].message.as_str())
        .equals("deployments.2.trigger", "manual")
        .equals("deployments.2.actor", first.actor.as_str())
        .equals("deployments.2.duration_ms", 42_000)
        // Only the newest deploy of the live release serves.
        .equals("deployments.0.serving", false)
        .equals("deployments.1.serving", true)
        .equals("deployments.2.serving", false);

    // A deploy can fail after its release went live.
    deploy(&site, &releases[1], DeploymentStatus::Failed, start.plus(3.minutes())).await?;
    open(&app, &user, "/deployments")
        .await
        .assert_inertia()
        .equals("deployments.0.status", "failed")
        .equals("deployments.0.serving", true)
        .equals("deployments.2.serving", false);
    Ok(())
}

#[laravel::test]
async fn pages_hold_every_deployment_once_newest_first(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let (site, release) = site_on(&team, &server, "shop", 9001).await?;
    let now = laravel::now().timestamp();
    let waiting = deploy(&site, &release, DeploymentStatus::Queued, now.minus(9.days())).await?;
    let running = deploy(&site, &release, DeploymentStatus::Running, now.minus(8.days())).await?;
    let mut expected = Vec::new();
    // All at one moment, so only the row ID can order them.
    for _ in 0..60 {
        expected.push(deploy(&site, &release, DeploymentStatus::Succeeded, now).await?);
    }
    expected.reverse();
    let expected = public_ids(&expected.iter().collect::<Vec<_>>());

    let first = open(&app, &user, &format!("/deployments?site={}", site.public_id)).await;
    assert_eq!(
        ids(&first, "active"),
        public_ids(&[&running, &waiting]),
        "running, then waiting"
    );
    assert_eq!(text(&first, "newer_page"), None);
    let second = open(&app, &user, &text(&first, "older_page").unwrap()).await;
    assert_eq!(ids(&second, "active"), Vec::<String>::new(), "only on page one");
    second
        .assert_inertia()
        .equals("filters.site", site.public_id.to_string());
    let third = open(&app, &user, &text(&second, "older_page").unwrap()).await;
    assert_eq!(text(&third, "older_page"), None);

    let mut listed = ids(&first, "deployments");
    listed.extend(ids(&second, "deployments"));
    listed.extend(ids(&third, "deployments"));
    assert_eq!(listed, expected);

    let back = open(&app, &user, &text(&second, "newer_page").unwrap()).await;
    assert_eq!(ids(&back, "deployments"), ids(&first, "deployments"));
    assert_eq!(ids(&back, "active").len(), 2);
    Ok(())
}

#[laravel::test]
async fn deployments_filter_by_site_and_result(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let (shop, shop_release) = site_on(&team, &server, "shop", 9001).await?;
    let (blog, blog_release) = site_on(&team, &server, "blog", 9002).await?;
    let now = laravel::now().timestamp();
    let at = |minutes: i64| now.minus(minutes.minutes());
    let queued = deploy(&shop, &shop_release, DeploymentStatus::Queued, at(1)).await?;
    let running = deploy(&blog, &blog_release, DeploymentStatus::Running, at(2)).await?;
    let failed = deploy(&shop, &shop_release, DeploymentStatus::Failed, at(3)).await?;
    let rolled_back = deploy(&shop, &shop_release, DeploymentStatus::RolledBack, at(4)).await?;
    let succeeded = deploy(&blog, &blog_release, DeploymentStatus::Succeeded, at(5)).await?;
    let shop_only = format!("site={}", shop.public_id);

    let cases: [(String, Vec<&Deployment>, Vec<&Deployment>); 8] = [
        (
            String::new(),
            vec![&running, &queued],
            vec![&failed, &rolled_back, &succeeded],
        ),
        ("result=running".into(), vec![&running, &queued], vec![]),
        ("result=failed".into(), vec![], vec![&failed]),
        ("result=rolled_back".into(), vec![], vec![&rolled_back]),
        ("result=succeeded".into(), vec![], vec![&succeeded]),
        (shop_only.clone(), vec![&queued], vec![&failed, &rolled_back]),
        (format!("{shop_only}&result=running"), vec![&queued], vec![]),
        (format!("{shop_only}&result=succeeded"), vec![], vec![]),
    ];
    for (query, active, finished) in cases {
        let page = open(&app, &user, &format!("/deployments?{query}")).await;
        assert_eq!(ids(&page, "active"), public_ids(&active), "active for {query:?}");
        assert_eq!(
            ids(&page, "deployments"),
            public_ids(&finished),
            "finished for {query:?}"
        );
    }
    Ok(())
}

#[laravel::test]
async fn unknown_filters_and_cursors_are_ignored(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let (site, release) = site_on(&team, &server, "shop", 9001).await?;
    deploy(&site, &release, DeploymentStatus::Failed, laravel::now().timestamp()).await?;

    for query in [
        "result=exploded",
        "result=",
        "result=queued",
        "site=1",
        "site=%27%20OR%201%3D1",
        "site=019b0000-0000-7000-8000-000000000000",
        "cursor=nonsense",
        "site[]=a&result[]=b",
    ] {
        open(&app, &user, &format!("/deployments?{query}"))
            .await
            .assert_inertia()
            .has_count("deployments", 1)
            .equals("filters", json!({ "site": null, "result": null }));
    }
    Ok(())
}

#[laravel::test]
async fn the_list_runs_as_many_queries_for_many_sites_as_for_one(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let now = laravel::now().timestamp();
    let queries = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&queries);
    db::listen(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    });

    // The first visit also notes when they were last active.
    open(&app, &user, "/deployments").await;
    let mut runs = Vec::new();
    for (sites, first_port) in [(1, 9001), (12, 9101)] {
        for port in first_port..first_port + sites {
            let (site, release) = site_on(&team, &server, &format!("site-{port}"), port).await?;
            deploy(&site, &release, DeploymentStatus::Succeeded, now).await?;
            deploy(&site, &release, DeploymentStatus::Running, now).await?;
        }
        queries.store(0, Ordering::SeqCst);
        open(&app, &user, "/deployments").await;
        runs.push(queries.load(Ordering::SeqCst));
    }
    assert!(runs[0] > 0);
    assert_eq!(runs[0], runs[1], "queries with 1 site, then 13");
    Ok(())
}

#[laravel::test]
async fn the_site_filter_comes_with_a_few_sites_and_not_with_many(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let mut sites = Vec::new();
    for index in 0..10 {
        sites.push(site_on(&team, &server, &format!("shop-{index}"), 9100 + index).await?.0);
    }
    open(&app, &owner, "/deployments")
        .await
        .assert_inertia()
        .has_count("sites", 10)
        .equals("many_sites", false)
        .equals("site", serde_json::Value::Null);

    site_on(&team, &server, "shop-10", 9110).await?;
    open(&app, &owner, &format!("/deployments?site={}", sites[3].public_id))
        .await
        .assert_inertia()
        .has_count("sites", 0)
        .equals("many_sites", true)
        .equals("site.name", "shop-3");
    Ok(())
}
