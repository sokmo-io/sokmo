use crate::support;

use std::sync::Arc;

use app::jobs::ReadRelease;
use app::models::{Release, Runtime, Site, SiteAppReading, Team, User};
use app::services::github::GitHub;
use laravel::model::update;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use sokmo_github::FakeHttpClient;

const TOKEN: &str = r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#;

/// Two releases of a PHP 8.4 site. The newest is live.
async fn php_site(app: &Application) -> laravel::Result<(User, Site, Vec<Release>, Arc<FakeHttpClient>)> {
    let (user, team): (User, Team) = support::owner().await?;
    support::github_app(&team).await?;
    let (mut site, releases) = support::site_with_releases(&team, 2).await?;
    update!(site {
        runtime: Runtime::Php,
        php_version: Some("8.4".to_owned()),
    })
    .await?;
    let http = Arc::new(FakeHttpClient::new());
    app.swap(GitHub::fake(http.clone()));
    Ok((user, site, releases, http))
}

/// What GitHub says about `composer.json`, `composer.lock` and `app/Jobs`; the other paths are not there.
fn answers(http: &FakeHttpClient, composer: &str, jobs: bool) {
    let jobs = jobs.then(|| json!({"__typename":"Tree","entries":[{"name":"Ship.php","type":"blob"}]}));
    let body = json!({"data":{"repository":{
        "p0": {"__typename":"Blob","text":composer,"isTruncated":false},
        "p2": jobs,
    }}});
    http.respond(201, TOKEN).respond(200, body.to_string());
}

fn composer(php: &str) -> String {
    json!({"require":{"php":php,"laravel/framework":"^13.0"}}).to_string()
}

async fn read(app: &Application, site: &Site, release: &Release) {
    let job = ReadRelease {
        site_id: site.id,
        release: release.clone(),
    };
    app.job(job).await.assert_succeeded();
}

async fn news(app: &Application, user: &User, site: &Site) -> serde_json::Value {
    let page = app.get(format!("/sites/{}", site.public_id)).acting_as(user).await;
    page.assert_ok().assert_inertia().page().props["app_news"].clone()
}

#[laravel::test]
async fn a_site_says_what_its_app_asks_for_now(app: Application) -> laravel::Result<()> {
    let (user, mut site, releases, http) = php_site(&app).await?;
    answers(&http, &composer("^8.3"), false);
    read(&app, &site, &releases[0]).await;
    assert!(news(&app, &user, &site).await.is_null());

    answers(&http, &composer("^8.5"), true);
    read(&app, &site, &releases[1]).await;
    assert_eq!(http.requests().len(), 4);
    let sent = http.requests()[3].body.clone().unwrap_or_default();
    assert!(String::from_utf8_lossy(&sent).contains(&format!("{}:composer.json", releases[1].sha)));

    let said = news(&app, &user, &site).await;
    assert_eq!(said["php"]["runs"], "8.4");
    assert_eq!(said["php"]["asked"], "^8.5");
    assert_eq!(said["live"], true);
    assert_eq!(
        said["queue"],
        json!({"workers": site.workers, "driver": "database", "waits_for_restart": false})
    );
    // The page asks GitHub nothing, and the same release is read once.
    read(&app, &site, &releases[1]).await;
    assert_eq!(http.requests().len(), 4);

    // The line goes when the site runs the version. Nothing else changed the site.
    assert_eq!(Site::find_or_fail(site.id).await?.php_version.as_deref(), Some("8.4"));
    update!(site {
        php_version: Some("8.5".to_owned())
    })
    .await?;
    assert!(news(&app, &user, &site).await["php"].is_null());
    Ok(())
}

#[laravel::test]
async fn the_first_reading_says_nothing_about_the_queue(app: Application) -> laravel::Result<()> {
    let (user, site, releases, http) = php_site(&app).await?;
    answers(&http, &composer("^8.4"), true);
    read(&app, &site, &releases[1]).await;
    assert!(news(&app, &user, &site).await.is_null());
    Ok(())
}

#[laravel::test]
async fn a_queue_that_came_with_a_failed_release_is_told_later(app: Application) -> laravel::Result<()> {
    let (user, mut site, releases, http) = php_site(&app).await?;
    answers(&http, &composer("^8.4"), false);
    read(&app, &site, &releases[1]).await;
    let mut failed = Release::factory().for_(Release::site, &site).create().await?;
    let mut fixed = Release::factory().for_(Release::site, &site).create().await?;
    for release in [&mut failed, &mut fixed] {
        update!(release {
            github_installation_id: Some(77u64)
        })
        .await?;
        answers(&http, &composer("^8.4"), true);
        read(&app, &site, release).await;
        assert!(news(&app, &user, &site).await.is_null());
    }
    update!(site {
        current_release: &fixed
    })
    .await?;
    assert_eq!(news(&app, &user, &site).await["queue"]["driver"], "database");
    // Nobody knows which one the app has until then.
    update!(site {
        environment_changes: vec!["QUEUE_CONNECTION".to_owned()]
    })
    .await?;
    assert_eq!(news(&app, &user, &site).await["queue"]["waits_for_restart"], true);
    Ok(())
}

#[laravel::test]
async fn an_app_that_is_not_at_the_top_is_left_alone(app: Application) -> laravel::Result<()> {
    let (user, site, releases, http) = php_site(&app).await?;
    answers(&http, &composer("^8.5"), false);
    read(&app, &site, &releases[1]).await;
    assert!(!news(&app, &user, &site).await.is_null());

    let mut next = Release::factory().for_(Release::site, &site).create().await?;
    update!(next {
        github_installation_id: Some(77u64)
    })
    .await?;
    answers(&http, r#"{"require":{}}"#, false);
    read(&app, &site, &next).await;
    assert_eq!(SiteAppReading::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn github_not_answering_changes_nothing(app: Application) -> laravel::Result<()> {
    let (_, site, releases, http) = php_site(&app).await?;
    http.respond(201, TOKEN).respond(502, "");
    let job = ReadRelease {
        site_id: site.id,
        release: releases[1].clone(),
    };
    app.job(job).await.assert_failed();
    assert_eq!(SiteAppReading::query().count().await?, 0);
    assert_eq!(http.requests().len(), 2);
    Ok(())
}

#[laravel::test]
async fn an_extension_that_the_site_lacks_is_told_with_who_needs_it(app: Application) -> laravel::Result<()> {
    let (user, site, releases, http) = php_site(&app).await?;
    let composer = json!({"require":{"php":"^8.3","laravel/framework":"^13.0","ext-gd":"*","ext-acme":"*"}});
    let lock = json!({"packages":[
        {"name":"laravel/framework","version":"v13.1.0","require":{"php":"^8.3","ext-mbstring":"*"}},
        {"name":"acme/images","version":"1.0.0","require":{"ext-imagick":"^3.7"}},
    ]});
    let body = json!({"data":{"repository":{
        "p0": {"__typename":"Blob","text":composer.to_string(),"isTruncated":false},
        "p1": {"__typename":"Blob","text":lock.to_string(),"isTruncated":false},
    }}});
    http.respond(201, TOKEN).respond(200, body.to_string());
    read(&app, &site, &releases[1]).await;
    assert_eq!(
        news(&app, &user, &site).await["extensions"],
        json!([
            {"id": null, "name": "acme", "by": "composer.json"},
            {"id": "imagick", "name": "imagick", "by": "acme/images"},
        ])
    );
    // A reading from before Sokmo looked at extensions says nothing about them.
    let old = json!({"php":{"asked":null,"suggested":null,"refused":[]},"jobs":false,"jobs_began":false});
    let mut reading = SiteAppReading::query().first_or_fail().await?;
    update!(reading {
        facts: laravel::db::Json(serde_json::from_value(old).unwrap())
    })
    .await?;
    assert!(news(&app, &user, &site).await.is_null());
    Ok(())
}

/// Protection asks for it: a reading from before Sokmo looked at the pages of an app says nothing about them.
#[laravel::test]
async fn an_old_reading_is_made_again_for_the_pages_and_its_news_stays(app: Application) -> laravel::Result<()> {
    let (user, site, releases, http) = php_site(&app).await?;
    answers(&http, &composer("^8.4"), false);
    read(&app, &site, &releases[0]).await;
    answers(&http, &composer("^8.4"), true);
    read(&app, &site, &releases[1]).await;
    let queue = news(&app, &user, &site).await["queue"].clone();
    assert!(!queue.is_null());

    let mut reading = SiteAppReading::query().first_or_fail().await?;
    let mut old = reading.facts.0.clone();
    assert_eq!(old.pages.as_deref(), Some(&[][..]));
    old.pages = None;
    update!(reading {
        facts: laravel::db::Json(old)
    })
    .await?;
    answers(&http, &composer("^8.4"), true);
    read(&app, &site, &releases[1]).await;
    assert_eq!(http.requests().len(), 6);
    let reading = SiteAppReading::query().first_or_fail().await?;
    assert_eq!(reading.facts.pages.as_deref(), Some(&[][..]));
    assert_eq!(news(&app, &user, &site).await["queue"], queue);
    Ok(())
}

/// GitHub's answer for an app whose `composer.lock` has this version of Laravel.
fn locked(http: &FakeHttpClient, version: &str) {
    let lock = json!({"packages":[{"name":"laravel/framework","version":version}]});
    let body = json!({"data":{"repository":{
        "p0": {"__typename":"Blob","text":composer("^8.4"),"isTruncated":false},
        "p1": {"__typename":"Blob","text":lock.to_string(),"isTruncated":false},
    }}});
    http.respond(201, TOKEN).respond(200, body.to_string());
}

#[laravel::test]
async fn a_site_says_how_long_its_live_laravel_gets_security_fixes(app: Application) -> laravel::Result<()> {
    let (user, mut site, releases, http) = php_site(&app).await?;
    let path = format!("/sites/{}", site.public_id);
    let page = async || {
        let page = app.get(&path).acting_as(&user).await;
        page.assert_ok().assert_inertia().page().props["site"].clone()
    };
    assert!(page().await.get("laravel_major").is_none());

    locked(&http, "v11.9.2");
    read(&app, &site, &releases[1]).await;
    let said = page().await;
    assert_eq!(said["laravel_major"], 11);
    assert_eq!(
        said["laravel_support"],
        json!({"until": "2026-03-12", "state": "ended", "newer": 13})
    );

    // A release that did not go live changes nothing. Once it is live, the warning goes.
    let mut next = Release::factory().for_(Release::site, &site).create().await?;
    update!(next {
        github_installation_id: Some(77u64)
    })
    .await?;
    locked(&http, "v14.0.1");
    read(&app, &site, &next).await;
    assert_eq!(page().await["laravel_major"], 11);
    update!(site { current_release: &next }).await?;
    assert!(page().await.get("laravel_major").is_none());
    read(&app, &site, &next).await;
    let said = page().await;
    assert_eq!(said["laravel_major"], 14);
    assert!(said.get("laravel_support").is_none());
    Ok(())
}

#[laravel::test]
async fn the_list_and_site_agree_on_the_last_day_and_after_a_laravel_upgrade(app: Application) -> laravel::Result<()> {
    let (user, mut site, releases, http) = php_site(&app).await?;
    let path = format!("/sites/{}", site.public_id);
    let support = async || {
        let page = app.get(&path).acting_as(&user).await;
        page.assert_ok().assert_inertia().page().props["site"]["laravel_support"].clone()
    };
    let listed = async || {
        let page = app.get("/sites").acting_as(&user).await;
        page.assert_ok().assert_inertia().page().props["sites"][0].clone()
    };

    locked(&http, "v12.1.0");
    read(&app, &site, &releases[1]).await;
    for day in ["2027-02-23", "2027-02-24"] {
        app.travel_to(format!("{day}T23:59:59Z").parse::<Timestamp>()?);
        assert_eq!(support().await["state"], "ending");
        assert!(listed().await.get("laravel_ended").is_none());
    }
    let open_since = laravel::now().timestamp().to_string();
    app.travel_to("2027-02-25T00:00:00Z".parse::<Timestamp>()?);
    // A list that stayed open hears of it too, although no row changed.
    let open = app
        .get("/sites")
        .header("x-sokmo-since", open_since)
        .acting_as(&user)
        .await;
    open.assert_inertia().equals("sites.0.laravel_ended", true);
    assert_eq!(support().await["state"], "ended");
    assert_eq!(listed().await["laravel_ended"], true);

    let mut next = Release::factory().for_(Release::site, &site).create().await?;
    update!(next {
        github_installation_id: Some(77u64)
    })
    .await?;
    locked(&http, "v13.0.1");
    read(&app, &site, &next).await;
    assert_eq!(listed().await["laravel_ended"], true);
    update!(site { current_release: &next }).await?;
    read(&app, &site, &next).await;
    assert_eq!(
        support().await,
        json!({"until": "2028-03-17", "state": "supported", "newer": null})
    );
    assert!(listed().await.get("laravel_ended").is_none());
    Ok(())
}

#[laravel::test]
async fn a_range_in_composer_json_does_not_say_which_laravel_runs(app: Application) -> laravel::Result<()> {
    let (user, site, releases, http) = php_site(&app).await?;
    answers(&http, &composer("^8.4"), false);
    read(&app, &site, &releases[1]).await;
    let page = app.get(format!("/sites/{}", site.public_id)).acting_as(&user).await;
    assert!(
        page.assert_inertia().page().props["site"]
            .get("laravel_major")
            .is_none()
    );
    Ok(())
}

#[laravel::test]
async fn queued_readings_skip_an_unknown_runtime(app: Application) -> laravel::Result<()> {
    let (_, known, releases, http) = php_site(&app).await?;
    let team = Team::find_or_fail(known.team_id).await?;
    let (mut future, other) = support::site_with_releases(&team, 1).await?;
    update!(future {
        server_id: known.server_id
    })
    .await?;
    let id = future.id.cast_signed();
    laravel::db::query!("UPDATE sites SET runtime = 'future' WHERE id = {id}")
        .update()
        .await?;

    read(&app, &future, &other[0]).await;
    app.job(app::jobs::ReadLiveCode { site_id: future.id })
        .await
        .assert_succeeded();
    assert!(http.requests().is_empty());
    answers(&http, &composer("^8.4"), true);
    read(&app, &known, &releases[1]).await;
    assert_eq!(
        SiteAppReading::query().pluck(SiteAppReading::site_id).await?,
        [known.id]
    );
    app.assert_database_has(
        "sites",
        json!({"id": future.id, "runtime": "future", "protection_code": null}),
    )
    .await;
    Ok(())
}
