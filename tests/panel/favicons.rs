use crate::support;

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use app::actions::favicons;
use app::jobs::{FetchFavicon, RunDeployment};
use app::models::{Deployment, DeploymentStatus, Site, SiteFavicon, SiteStatus, TeamRole, User};
use app::services::public_http::Resolver;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Dates;
use laravel::{db, queue};

const PNG: &[u8] = include_bytes!("../../public/apple-touch-icon.png");
const PAGE: &str = "https://shop.example.com/";
const FALLBACK: &str = "https://shop.example.com/favicon.ico";

fn without_database() -> Application {
    app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("CACHE_STORE", "memory"),
            ("SESSION_DRIVER", "memory"),
            ("OTEL_SDK_DISABLED", "true"),
        ])
        .create()
}

#[laravel::test(app = without_database)]
async fn guest_image_requests_do_not_replace_a_page_visit(app: Application) {
    let url = format!("/sites/{}/favicon", laravel::str::uuid());
    app.get(&url)
        .header("accept", "image/*")
        .with_session(json!({"url.intended": "/sites", "_previous.url": "/servers"}))
        .await
        .assert_status(401)
        .assert_header_missing("x-inertia")
        .assert_session_has("url.intended", "/sites")
        .assert_session_has("_previous.url", "/servers");
}

fn public_dns() -> Resolver {
    Resolver::fake(vec![IpAddr::from([203, 0, 113, 8])])
}

async fn live_site(app: &Application) -> laravel::Result<(User, Site)> {
    app.swap(public_dns());
    let (user, team) = support::member(TeamRole::Viewer).await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        domain: "shop.example.com"
    })
    .await?;
    Ok((user, site))
}

async fn fetch(app: &Application, site: &Site) -> laravel::Result<SiteFavicon> {
    app.job(FetchFavicon { site: site.clone() }).await.assert_succeeded();
    site.favicon().first_or_fail().await
}

fn assert_empty(icon: &SiteFavicon) {
    assert!(icon.bytes.is_none());
    assert!(icon.content_type.is_none());
    assert!(icon.version.is_none());
}

#[laravel::test(app = without_database)]
async fn uses_the_first_preferred_link_and_sniffs_the_type(_app: Application) -> laravel::Result<()> {
    let url = "https://shop.example.com/brand.png?a=1&b=2";
    let http = client::fake()
        .prevent_stray_requests()
        .with(
            PAGE,
            r#"<link rel=icon href=/first.gif>
            <LINK HREF = 'https://shop.example.com:443/brand.png?a=1&amp;b=2' sizes=any REL="Shortcut ICON">
            <link rel="icon" href="/other.ico">"#,
        )
        .with(url, client::response().header("content-type", "text/html").body(PNG));

    let icon = discover().await?.unwrap();
    assert_eq!(icon.bytes, PNG);
    assert_eq!(icon.content_type, "image/png");
    http.assert_sent_count(2);
    assert_eq!(http.sent()[0].url(), PAGE);
    assert_eq!(http.sent()[1].url(), url);
    assert!(http.sent().iter().all(|request| request.method() == "GET"));
    Ok(())
}

async fn discover() -> Result<Option<favicons::Icon>, favicons::TemporaryFailure> {
    favicons::discover("shop.example.com", &public_dns()).await
}

#[laravel::test(app = without_database)]
async fn resolves_a_relative_unquoted_link(_app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with(PAGE, "<link href=assets/icon rel=icon>")
        .with("https://shop.example.com/assets/icon", client::response().body(PNG));
    assert_eq!(discover().await?.unwrap().bytes, PNG);
    http.assert_sent_count(2);
    Ok(())
}

#[laravel::test(app = without_database)]
async fn skips_svg_and_other_hosts_and_uses_the_default_icon(_app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with(
            PAGE,
            r#"<link rel="icon" href="/brand.svg?v=1">
            <link type="image/svg+xml" href="/brand" rel=icon>
            <link rel=icon href="//elsewhere.example.com/icon.png">"#,
        )
        .with(FALLBACK, client::response().body("\0\0\x01\0\x01\0"));

    assert_eq!(discover().await?.unwrap().content_type, "image/x-icon");
    http.assert_sent_count(2);
    assert_eq!(http.sent()[1].url(), FALLBACK);
    Ok(())
}

#[laravel::test(app = without_database)]
async fn neither_page_nor_image_redirects_are_followed(_app: Application) -> laravel::Result<()> {
    let redirect = || client::response().status(302).header("location", "/new.png").body(PNG);
    let http = client::fake()
        .prevent_stray_requests()
        .with(PAGE, redirect())
        .with(FALLBACK, redirect());
    assert!(discover().await?.is_none());
    http.assert_sent_count(2)
        .assert_sent(|request| request.url() == FALLBACK);
    Ok(())
}

#[laravel::test(app = without_database)]
async fn refuses_private_answers_even_alongside_a_public_address(_app: Application) -> laravel::Result<()> {
    let dns = Resolver::fake(vec!["203.0.113.8".parse()?, "10.0.0.1".parse()?]);
    let http = client::fake().prevent_stray_requests();
    assert!(favicons::discover("shop.example.com", &dns).await?.is_none());
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test(app = without_database)]
async fn refuses_local_names_and_literal_private_addresses(_app: Application) -> laravel::Result<()> {
    let http = client::fake().prevent_stray_requests();
    for domain in [
        "service.local",
        "admin.internal",
        "localhost",
        "127.0.0.1",
        "169.254.169.254",
    ] {
        assert!(favicons::discover(domain, &public_dns()).await?.is_none());
    }
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test(app = without_database)]
async fn limits_html_and_rejects_oversized_images_without_a_content_length(_app: Application) -> laravel::Result<()> {
    let mut page = vec![b' '; 256 * 1024];
    page.extend_from_slice(b"<link rel=icon href=/late.png>");
    let mut image = PNG.to_vec();
    image.resize(100 * 1024, b'a');
    let at_limit = image.clone();
    image.push(b'x');
    let http = client::fake()
        .prevent_stray_requests()
        .with(PAGE, client::response().body(page))
        .with(
            FALLBACK,
            client::sequence()
                .push(client::response().body(image))
                .push(client::response().body(at_limit)),
        );
    assert!(discover().await?.is_none());
    assert_eq!(discover().await?.unwrap().bytes.len(), 100 * 1024);
    http.assert_sent_count(4)
        .assert_sent(|request| request.url() == FALLBACK);
    assert!(http.recorded()[1].1.header("content-length").is_none());
    Ok(())
}

#[laravel::test(app = without_database)]
async fn rejects_html_disguised_as_an_image(_app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with(PAGE, "<link rel=icon href=/icon.png>")
        .with("https://shop.example.com/icon.png", "<svg/>")
        .with(
            FALLBACK,
            client::response()
                .header("content-type", "image/png")
                .body("<html>Welcome</html>"),
        );
    assert!(discover().await?.is_none());
    http.assert_sent_count(3);
    Ok(())
}

#[laravel::test(app = without_database)]
async fn temporary_errors_are_distinct_from_a_missing_icon(_app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with(PAGE, client::sequence().push(500).push("").push(""))
        .with(FALLBACK, client::sequence().push(client::failed_connection()).push(404));
    assert!(discover().await.is_err());
    assert!(discover().await.is_err());
    assert!(discover().await?.is_none());
    http.assert_sent_count(5);
    Ok(())
}

#[laravel::test]
async fn temporary_failures_keep_the_icon_until_a_definitive_miss(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (user, site) = live_site(&app).await?;
    let http = client::fake().prevent_stray_requests().with(PAGE, "").with(
        FALLBACK,
        client::sequence()
            .push(client::response().body(PNG))
            .push(503)
            .push(client::failed_connection())
            .push(404),
    );

    let original = fetch(&app, &site).await?;
    assert_eq!(original.bytes.as_deref(), Some(PNG));
    assert_eq!(original.content_type.as_deref(), Some("image/png"));
    assert_eq!(original.version.as_ref().unwrap().len(), 16);
    let serialized = json!(original);
    assert!(serialized.get("content_type").is_none());
    assert!(serialized.get("bytes").is_none());
    for _ in 0..2 {
        app.travel(1.hour());
        let saved = fetch(&app, &site).await?;
        assert_eq!(saved.checked_at, laravel::now().timestamp());
        assert_eq!(saved.version, original.version);
        assert_eq!(saved.bytes, original.bytes);
        assert_eq!(saved.content_type, original.content_type);
    }
    app.travel(1.hour());
    let missing = fetch(&app, &site).await?;
    assert_empty(&missing);
    assert_eq!(missing.checked_at, laravel::now().timestamp());
    http.assert_sent_count(8);
    app.get(format!("/sites/{}/favicon", site.public_id))
        .acting_as(&user)
        .await
        .assert_not_found();
    Ok(())
}

#[laravel::test]
async fn only_the_sites_team_can_load_the_image_and_only_the_current_version_is_immutable(
    app: Application,
) -> laravel::Result<()> {
    let (user, site) = live_site(&app).await?;
    let (other, _) = support::owner().await?;
    let url = format!("/sites/{}/favicon", site.public_id);
    app.get(&url).acting_as(&user).await.assert_not_found();

    let http = client::fake()
        .prevent_stray_requests()
        .with(PAGE, "")
        .with(FALLBACK, client::response().body(PNG));
    let version = fetch(&app, &site).await?.version.unwrap();
    let versioned = format!("{url}?v={version}");
    let response = app.get(&versioned).acting_as(&user).await;
    response
        .assert_ok()
        .assert_header("content-type", "image/png")
        .assert_header("x-content-type-options", "nosniff")
        .assert_header("content-security-policy", "default-src 'none'; sandbox")
        .assert_header("content-disposition", "inline")
        .assert_header("cache-control", "private, max-age=31536000, immutable")
        .assert_header_missing("x-inertia")
        .assert_session_missing("_previous.url");
    assert_eq!(response.bytes().as_ref(), PNG);
    for path in [url.clone(), format!("{url}?v=old")] {
        app.get(&path)
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_header("cache-control", "private, no-cache");
    }
    app.get(&versioned).acting_as(&other).await.assert_not_found();
    http.assert_sent_count(2);
    Ok(())
}

#[laravel::test]
async fn a_stale_fetch_cannot_recreate_a_deleted_sites_icon(app: Application) -> laravel::Result<()> {
    let (_, site) = live_site(&app).await?;
    let http = client::fake()
        .prevent_stray_requests()
        .with(PAGE, "")
        .with(FALLBACK, client::response().body(PNG));
    fetch(&app, &site).await?;
    site.clone().delete().await?;
    favicons::fetch(&site, &public_dns()).await?;
    assert!(!site.favicon().exists().await?);
    http.assert_sent_count(4);
    Ok(())
}

#[laravel::test]
async fn daily_refresh_queues_only_live_sites_due_for_a_check(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (_, team) = support::owner().await?;
    let (new, _) = support::site_with_releases(&team, 1).await?;
    let (mut stale, _) = support::site_with_releases(&team, 1).await?;
    let (fresh, _) = support::site_with_releases(&team, 1).await?;
    let (mut removing, _) = support::site_with_releases(&team, 1).await?;
    let (waiting, _) = support::site_with_releases(&team, 0).await?;
    update!(removing {
        removing_at: laravel::now()
    })
    .await?;
    update!(stale {
        status: SiteStatus::Down
    })
    .await?;
    create!(SiteFavicon {
        site: &stale,
        checked_at: laravel::now().minus(24.hours())
    })
    .await?;
    create!(SiteFavicon {
        site: &fresh,
        checked_at: laravel::now().minus(23.hours())
    })
    .await?;

    let queue = queue::fake();
    favicons::refresh_due().await?;
    queue.assert_pushed_times::<FetchFavicon>(2);
    queue.assert_pushed_where::<FetchFavicon>(|job| job.site.id == new.id && job.queue() == "background");
    queue.assert_pushed_where::<FetchFavicon>(|job| job.site.id == stale.id);
    let http = client::fake().prevent_stray_requests();
    for site in [removing, waiting] {
        app.job(FetchFavicon { site: site.clone() }).await.assert_succeeded();
        assert!(!site.favicon().exists().await?);
    }
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn many_sites_do_not_ask_for_their_icons_at_once(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (_, team) = support::owner().await?;
    for _ in 0..25 {
        support::site_with_releases(&team, 1).await?;
    }
    let mut asked = std::collections::BTreeSet::new();
    for new in [20, 5, 0] {
        let queue = queue::fake();
        favicons::refresh_due().await?;
        queue.assert_pushed_times::<FetchFavicon>(new);
        for job in queue.pushed::<FetchFavicon>() {
            assert!(asked.insert(job.site.id));
        }
    }
    assert_eq!(asked.len(), 25);
    Ok(())
}

#[laravel::test]
async fn a_successful_deploy_queues_a_refresh(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (site, releases, deployment, _) = support::queued_deploy(&app).await?;
    support::switch_from(&runner, &releases[0].sha);
    let id = deployment.id;
    let queue = queue::fake();
    app.job(RunDeployment { deployment }).await.assert_succeeded();
    assert_eq!(Deployment::find_or_fail(id).await?.status, DeploymentStatus::Succeeded);
    queue.assert_pushed_times::<FetchFavicon>(1);
    queue.assert_pushed_where::<FetchFavicon>(|job| job.site.id == site.id);
    Ok(())
}

#[laravel::test]
async fn a_failed_deploy_does_not_queue_a_refresh(app: Application) -> laravel::Result<()> {
    support::FakeRemote::new().refusing("Unavailable").install(&app);
    let (_, _, deployment, _) = support::queued_deploy(&app).await?;
    let id = deployment.id;
    let queue = queue::fake();
    app.job(RunDeployment { deployment }).await.assert_succeeded();
    assert_eq!(Deployment::find_or_fail(id).await?.status, DeploymentStatus::Failed);
    queue.assert_not_pushed::<FetchFavicon>();
    Ok(())
}

#[laravel::test]
async fn pages_load_only_versions_in_a_fixed_number_of_queries(app: Application) -> laravel::Result<()> {
    let (user, site) = live_site(&app).await?;
    let http = client::fake()
        .prevent_stray_requests()
        .with(PAGE, "")
        .with(FALLBACK, client::response().body(PNG));
    let version = fetch(&app, &site).await?.version.unwrap();
    let url = format!("/sites/{}/favicon?v={version}", site.public_id);
    let count = Arc::new(AtomicUsize::new(0));
    let counted = count.clone();
    db::listen(move |query| {
        if query.sql.contains("site_favicons") {
            assert!(query.sql.contains("site_id") && query.sql.contains("version"));
            assert!(!query.sql.contains("bytes") && !query.sql.contains("content_type") && !query.sql.contains('*'));
            counted.fetch_add(1, Ordering::SeqCst);
        }
    });
    for (path, key) in [
        ("/sites".to_owned(), "sites.0.favicon_url"),
        ("/".to_owned(), "sites.0.favicon_url"),
        (format!("/sites/{}", site.public_id), "site.favicon_url"),
    ] {
        app.get(&path)
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_inertia()
            .equals(key, &url);
        assert_eq!(count.swap(0, Ordering::SeqCst), 1);
    }
    app.get("/search")
        .acting_as(&user)
        .await
        .assert_json_path("sites.0.runtime", site.runtime)
        .assert_json_path("sites.0.favicon_url", &url);
    assert_eq!(count.swap(0, Ordering::SeqCst), 1);
    let team = app::models::Team::find_or_fail(site.team_id).await?;
    for _ in 0..5 {
        support::site_with_releases(&team, 1).await?;
    }
    let response = app.get("/sites").acting_as(&user).await;
    let page = response.assert_ok().assert_inertia();
    page.has_count("sites", 6);
    let sites = page.prop("sites").unwrap().as_array().unwrap();
    assert_eq!(sites.iter().filter(|site| site.get("favicon_url").is_some()).count(), 1);
    assert_eq!(count.load(Ordering::SeqCst), 1);
    http.assert_sent_count(2);
    Ok(())
}
