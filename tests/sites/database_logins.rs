use crate::support;

use crate::support::SignsIn as _;
use app::http::resources::DiaryEntry;
use app::models::{AuditLog, Server, ServerMetric, Site, TeamRole};
use laravel::model::{create, update};
use laravel::testing::prelude::*;

const URL: &str = "postgres://shop_2:sensitive-word@127.0.0.1:5432/shop_2";

async fn site_with_login(team: &app::models::Team) -> laravel::Result<Site> {
    site_with(team, URL).await
}

async fn site_with(team: &app::models::Team, url: &str) -> laravel::Result<Site> {
    let mut site = Site::factory().recycle(team).create().await?;
    update!(site {
        environment: format!("APP_ENV=production\nDATABASE_URL={url}\n")
    })
    .await?;
    Ok(site)
}

#[laravel::test]
async fn a_manager_sees_or_copies_the_login_and_the_diary_says_which(app: Application) -> laravel::Result<()> {
    assert_login_is_shown(&app, URL).await
}

/// The app comes over the socket. A person's computer still comes through the tunnel, with the password.
#[laravel::test]
async fn an_app_on_the_socket_has_the_same_login_for_a_person(app: Application) -> laravel::Result<()> {
    assert_login_is_shown(&app, &format!("{URL}?host=/var/run/postgresql")).await
}

async fn assert_login_is_shown(app: &Application, address: &str) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let site = site_with(&team, address).await?;
    let path = format!("/sites/{}/database/login", site.public_id);
    for (purpose, how, sentence) in [
        (
            "show",
            "shown",
            format!("looked at the database password of {}.", site.domain),
        ),
        (
            "copy",
            "copied",
            format!("copied the database login of {}.", site.domain),
        ),
    ] {
        let response = app
            .post(&path)
            .signed_in_as(&user)
            .json(json!({"purpose": purpose}))
            .await;
        response.assert_ok().assert_header("cache-control", "no-store");
        assert_eq!(
            response.json(),
            json!({
                "host": "127.0.0.1", "port": 5433, "database": "shop_2", "user": "shop_2",
                "password": "sensitive-word", "tunnel": true,
                "url": "postgres://shop_2:sensitive-word@127.0.0.1:5433/shop_2",
            })
        );
        let entry = AuditLog::query()
            .filter(AuditLog::action.eq("site.database_login"))
            .order_by(AuditLog::id.desc())
            .first_or_fail()
            .await?;
        assert_eq!(entry.actor_name, user.name);
        assert_eq!(entry.target, site.domain);
        assert_eq!(entry.meta, Some(json!({"how": how})));
        let lines = DiaryEntry::for_team(team.id, vec![entry], true).await?;
        assert_eq!(lines[0].text, sentence);
        assert_eq!(
            lines[0].target.target_url.as_deref(),
            Some(format!("/sites/{}", site.public_id).as_str())
        );
    }
    Ok(())
}

#[laravel::test]
async fn nobody_else_gets_the_login_and_no_page_holds_it(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let site = site_with_login(&team).await?;
    let path = format!("/sites/{}/database/login", site.public_id);
    let body = json!({"purpose": "show"});

    app.post(&path).json(body.clone()).await.assert_status(401);
    let (other, _) = support::owner().await?;
    app.post(&path)
        .signed_in_as(&other)
        .json(body.clone())
        .await
        .assert_not_found();
    for role in [TeamRole::Deployer, TeamRole::Viewer] {
        let (member, own) = support::member(role).await?;
        let theirs = site_with_login(&own).await?;
        app.post(format!("/sites/{}/database/login", theirs.public_id))
            .signed_in_as(&member)
            .json(body.clone())
            .await
            .assert_forbidden();
    }
    app.post(&path)
        .signed_in_as(&owner)
        .json(json!({"purpose": "mail"}))
        .await
        .assert_status(422);
    assert_eq!(AuditLog::query().count().await?, 0);

    let page = app
        .get(format!("/sites/{}/database", site.public_id))
        .acting_as(&owner)
        .await;
    assert!(!page.assert_ok().text().contains("sensitive-word"));
    Ok(())
}

#[laravel::test]
async fn a_site_without_a_login_says_so_and_tries_are_limited(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let (user, team) = support::owner().await?;
    let mut site = site_with_login(&team).await?;
    update!(site { database: "none" }).await?;
    let path = format!("/sites/{}/database/login", site.public_id);
    for attempt in 0..11 {
        app.post(&path)
            .signed_in_as(&user)
            .json(json!({"purpose": "show"}))
            .await
            .assert_status(if attempt < 10 { 404 } else { 429 });
    }
    assert_eq!(AuditLog::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn the_page_knows_the_disk_of_the_database_only_from_a_new_reading(app: Application) -> laravel::Result<()> {
    support::FakeRemote::new().install(&app);
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let site = Site::factory().recycle(&team).recycle(&server).create().await?;
    let path = format!("/sites/{}/database", site.public_id);
    let mut metric = create!(ServerMetric {
        server_id: site.server_id,
        captured_at: laravel::now().timestamp(),
        root_used_bytes: Some(40_i64),
        root_total_bytes: Some(100_i64),
    })
    .await?;
    let page = app.get(&path).acting_as(&user).await.assert_inertia();
    page.missing("database_disk");
    page.reload_only(&["database_disk"])
        .await
        .equals("database_disk", json!([40, 100]));
    update!(metric {
        captured_at: laravel::now().timestamp().minus(3.hours())
    })
    .await?;
    app.get(&path)
        .acting_as(&user)
        .await
        .assert_inertia()
        .reload_only(&["database_disk"])
        .await
        .equals("database_disk", json!(null));
    Ok(())
}
