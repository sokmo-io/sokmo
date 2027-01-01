//! How a status page looks: layouts, brand, images, groups, periods and the history page.

use crate::support;

use app::models::{
    AuditLog, ImageKind, IncidentNote, IncidentState, PageLayout, PageTheme, Site, SiteIncident, StatusPage,
    StatusPageImage, StatusPageSite, Team, TeamRole,
};
use base64ct::{Base64, Encoding};
use laravel::http::client::Attachment;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::{Application, db};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

async fn page_for(team: &Team, sites: &[(&Site, &str, Option<&str>)]) -> laravel::Result<StatusPage> {
    let page = create!(StatusPage {
        team_id: team.id,
        name: "Acme",
        slug: "acme",
        published: true,
    })
    .await?;
    for ((site, name, group), position) in sites.iter().zip(0..) {
        create!(StatusPageSite {
            status_page_id: page.id,
            site_id: site.id,
            public_name: *name,
            group_name: *group,
            position,
        })
        .await?;
    }
    Ok(page)
}

#[laravel::test]
async fn a_status_page_still_lists_sites_with_names_from_a_newer_panel(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let make = async || Site::factory().recycle(&team).create().await;
    let (first, second, third) = (make().await?, make().await?, make().await?);
    let saved = page_for(
        &team,
        &[(&first, "Shop", None), (&second, "Blog", None), (&third, "Docs", None)],
    )
    .await?;
    let (status, setup, runtime) = (first.id.cast_signed(), second.id.cast_signed(), third.id.cast_signed());
    db::query!("UPDATE sites SET status = 'dreaming' WHERE id = {status}")
        .update()
        .await?;
    db::query!("UPDATE sites SET setup_status = 'dreaming' WHERE id = {setup}")
        .update()
        .await?;
    db::query!("UPDATE sites SET runtime = 'future' WHERE id = {runtime}")
        .update()
        .await?;
    let url = format!("/status-pages/{}", saved.public_id);
    for path in ["/status-pages", "/status-pages/create", &url, &format!("{url}/edit")] {
        app.get(path).acting_as(&owner).await.assert_ok();
    }
    incident(&third, "Delayed mail", 241, Some(240)).await?;
    let public = page(&app, "/status/acme").await;
    for name in ["Shop", "Blog", "Docs"] {
        assert!(public.contains(name));
    }
    assert!(page(&app, "/status/acme/history").await.contains("Delayed mail"));
    Ok(())
}

/// The sites answered every check in these days, counted back from today.
async fn good_days(site: &Site, days: std::ops::Range<i64>) -> laravel::Result<()> {
    let (id, today) = (i64::try_from(site.id)?, laravel::now().date());
    let (from, to) = (days.start, days.end - 1);
    db::query!(
        "INSERT INTO site_uptime_days (site_id, day, checks, passed)
         SELECT {id}, {today}::date - ago::int, 1440, 1440
         FROM generate_series({from}::bigint, {to}::bigint) AS ago"
    )
    .statement()
    .await?;
    Ok(())
}

async fn incident(site: &Site, title: &str, started: i64, ended: Option<i64>) -> laravel::Result<SiteIncident> {
    let ago = |hours: i64| laravel::now().minus(hours.hours()).timestamp();
    create!(SiteIncident {
        site_id: site.id,
        title,
        started_at: ago(started),
        ended_at: ended.map(ago),
    })
    .await
}

fn look() -> Value {
    json!({
        "layout": "classic",
        "theme": "system",
        "show_bars": true,
        "show_uptime": true,
        "show_past_incidents": true,
    })
}

fn form(sites: &[(&Site, &str, Option<&str>)], look: &Value) -> Value {
    let sites: Vec<Value> = sites
        .iter()
        .map(|(site, name, group)| json!({ "id": site.public_id, "name": name, "group": group }))
        .collect();
    json!({ "name": "Acme", "slug": "acme", "sites": sites, "look": look })
}

/// The public page, past the short cache.
async fn page(app: &Application, path: &str) -> String {
    app.travel(21.seconds());
    let response = app.get(path).await;
    response.assert_ok();
    response.text()
}

fn count(html: &str, part: &str) -> usize {
    html.matches(part).count()
}

#[laravel::test]
async fn an_owner_gives_a_page_a_brand_and_takes_it_back(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (shop, _) = support::site_with_releases(&team, 1).await?;
    let (api, _) = support::site_with_releases(&team, 1).await?;
    let sites = [(&shop, "Shop", Some("Website")), (&api, "Orders", Some("API"))];
    let saved = page_for(&team, &sites).await?;
    let path = format!("/status-pages/{}", saved.public_id);
    let plain = page(&app, "/status/acme").await;
    assert!(plain.contains("class=\"layout-classic\"") && !plain.contains("<style>"));

    let mut brand = look();
    brand["layout"] = json!("cards");
    brand["theme"] = json!("dark");
    brand["accent"] = json!("#0B5394");
    brand["intro"] = json!("Tickets & <timetables>.");
    brand["links"] = json!([
        { "label": "Contact support", "url": "https://example.com/help" },
        { "label": "Website", "url": "http://example.com" },
    ]);
    app.put(&path)
        .acting_as(&user)
        .json(form(&sites, &brand))
        .await
        .assert_redirect();

    // A change is public at once.
    let response = app.get("/status/acme").await;
    let html = response.text();
    assert!(html.contains("class=\"layout-cards\"") && html.contains("data-theme=\"dark\""));
    assert!(html.contains("Tickets &amp; &lt;timetables&gt;."));
    assert!(html.contains("href=\"https://example.com/help\" rel=\"nofollow noreferrer\" class=\"button\""));
    assert_eq!(count(&html, "class=\"button\""), 1);
    let style = html
        .split_once("<style>")
        .and_then(|(_, rest)| rest.split_once("</style>"))
        .map(|(style, _)| style)
        .expect("the brand's style");
    assert!(style.contains("--brand:#0b5394"));
    let allowed = format!("'sha256-{}'", Base64::encode_string(&Sha256::digest(style)));
    let policy = response
        .header("content-security-policy")
        .unwrap_or_default()
        .to_owned();
    assert!(
        policy.contains(&allowed) && !policy.contains("unsafe-inline"),
        "{policy}"
    );

    // The form gets back what was saved. A request that does not speak of the look keeps it.
    app.get(format!("{path}/edit"))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("page.look.accent", "#0b5394")
        .equals("page.look.links.1.url", "http://example.com/")
        .equals("page.sites.0.group", "Website");
    let mut without = form(&sites, &brand);
    without.as_object_mut().expect("an object").remove("look");
    app.put(&path).acting_as(&user).json(without).await.assert_redirect();
    let kept = StatusPage::query().first_or_fail().await?;
    assert_eq!((kept.layout, kept.theme), (PageLayout::Cards, PageTheme::Dark));

    app.put(&path)
        .acting_as(&user)
        .json(form(&sites, &look()))
        .await
        .assert_redirect();
    let reset = StatusPage::query().first_or_fail().await?;
    assert!(reset.accent.is_none() && reset.intro.is_none() && reset.links.is_empty());
    assert!(!page(&app, "/status/acme").await.contains("<style>"));
    assert_eq!(
        StatusPageSite::query()
            .order_by(StatusPageSite::position)
            .pluck(StatusPageSite::group_name)
            .await?,
        [Some("Website".to_owned()), Some("API".to_owned())]
    );
    Ok(())
}

#[laravel::test]
async fn a_look_that_could_harm_a_visitor_is_refused(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (shop, _) = support::site_with_releases(&team, 1).await?;
    let sites = [(&shop, "Shop", None)];
    let path = format!("/status-pages/{}", page_for(&team, &sites).await?.public_id);
    let link = |url: &str| json!([{ "label": "Help", "url": url }]);
    for (field, value, error) in [
        ("accent", json!("red"), "look.accent"),
        ("accent", json!("#0b5394;}body{display:none"), "look.accent"),
        ("intro", json!("x".repeat(201)), "look.intro"),
        ("links", link("javascript:alert(1)"), "look.links.0.url"),
        ("links", link("data:text/html,x"), "look.links.0.url"),
        ("links", link("mailto:help@example.com"), "look.links.0.url"),
        ("links", link("https://shop:secret@example.com"), "look.links.0.url"),
        (
            "links",
            json!(vec![link("https://example.com")[0].clone(); 6]),
            "look.links",
        ),
        ("layout", json!("wild"), "look.layout"),
    ] {
        let mut wrong = look();
        wrong[field] = value;
        app.put(&path)
            .acting_as(&user)
            .json(form(&sites, &wrong))
            .await
            .assert_invalid(&[error]);
    }
    let kept = StatusPage::query().first_or_fail().await?;
    assert!(kept.accent.is_none() && kept.links.is_empty());
    Ok(())
}

#[laravel::test]
async fn images_are_made_again_and_belong_to_the_published_page(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (shop, _) = support::site_with_releases(&team, 1).await?;
    let sites = [(&shop, "Shop", None)];
    let mut saved = page_for(&team, &sites).await?;
    let path = format!("/status-pages/{}", saved.public_id);
    let id = shop.public_id.to_string();
    let send = |more: Vec<(&'static str, &'static str)>| {
        let mut fields = vec![
            ("name", "Acme"),
            ("slug", "acme"),
            ("sites[0][id]", id.as_str()),
            ("sites[0][name]", "Shop"),
            ("sites[0][show_domain]", "0"),
            ("look[layout]", "compact"),
            ("look[theme]", "system"),
            ("look[show_bars]", "1"),
            ("look[show_uptime]", "0"),
            ("look[show_past_incidents]", "1"),
        ];
        fields.extend(more);
        app.put(&path).acting_as(&user).form(fields)
    };

    send(vec![])
        .attach("logo", Attachment::fake_image("logo.png", 1_760, 200))
        .attach("icon", Attachment::fake_image("icon.png", 64, 32))
        .await
        .assert_redirect()
        .assert_valid(&["logo", "icon"]);
    let page_now = StatusPage::query().first_or_fail().await?;
    assert!(page_now.layout == PageLayout::Compact && page_now.show_bars && !page_now.show_uptime);
    let logo = StatusPageImage::first_where(StatusPageImage::kind.eq(ImageKind::Logo))
        .await?
        .expect("a logo");
    assert_eq!((logo.width, logo.height), (880, 100));
    let public = format!("/status/acme/images/{}.png", logo.version);
    assert!(page(&app, "/status/acme").await.contains(&public));
    let served = app.get(&public).await;
    served
        .assert_ok()
        .assert_header("content-type", "image/png")
        .assert_header("x-content-type-options", "nosniff")
        .assert_header("content-security-policy", "default-src 'none'; sandbox")
        .assert_header("cache-control", "private, max-age=31536000, immutable")
        .assert_header_missing("set-cookie");
    assert_eq!(served.bytes().as_ref(), logo.bytes.as_slice());

    // The panel shows the same image to those who may change the page.
    let own = format!("{path}/images/{}.png", logo.version);
    app.get(&own).acting_as(&user).await.assert_ok();
    let (stranger, _) = support::owner().await?;
    app.get(&own).acting_as(&stranger).await.assert_not_found();
    let viewer = support::member(TeamRole::Viewer).await?.0;
    app.get(&own).acting_as(&viewer).await.assert_not_found();

    // A new logo has a new address, and the old one is gone.
    send(vec![("remove_images[0]", "icon")])
        .attach("logo", Attachment::fake_image("logo.png", 90, 30))
        .await
        .assert_redirect();
    app.get(&public).await.assert_not_found();
    let images = StatusPageImage::all().await?;
    assert_eq!(images.len(), 1);
    let public = format!("/status/acme/images/{}.png", images[0].version);
    app.get(&public).await.assert_ok();

    for wrong in [
        format!("/status/nobody/images/{}.png", images[0].version),
        format!("/status/acme/images/{}", images[0].version),
        "/status/acme/images/..%2f..%2fx.png".to_owned(),
    ] {
        app.get(&wrong).await.assert_not_found();
    }
    app.put(format!("{path}/publication"))
        .acting_as(&user)
        .json(json!({ "published": false }))
        .await
        .assert_redirect();
    app.get(&public)
        .await
        .assert_not_found()
        .assert_header("cache-control", "no-store");

    saved.refresh().await?;
    saved.delete().await?;
    app.assert_database_count("status_page_images", 0).await;
    let log = AuditLog::query().get().await?;
    assert!(!serde_json::to_string(&log)?.contains(&images[0].version));
    Ok(())
}

#[laravel::test]
async fn a_file_that_is_no_picture_is_refused_and_nothing_is_kept(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (shop, _) = support::site_with_releases(&team, 1).await?;
    let saved = page_for(&team, &[(&shop, "Shop", None)]).await?;
    let id = shop.public_id.to_string();
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>".to_vec();
    let files = || {
        [
            Attachment::from_data(svg.clone(), "logo.png"),
            Attachment::from_data(b"GIF89a\x01\x00\x01\x00\x00\x00\x00;".to_vec(), "logo.png"),
            Attachment::fake("logo.png", 10),
            Attachment::fake("logo.png", 1_100),
            Attachment::fake_image("logo.png", 4_100, 10),
        ]
    };
    for file in files() {
        app.put(format!("/status-pages/{}", saved.public_id))
            .acting_as(&user)
            .form([
                ("name", "Changed"),
                ("slug", "acme"),
                ("sites[0][id]", id.as_str()),
                ("sites[0][name]", "Shop"),
            ])
            .attach("logo", file)
            .await
            .assert_invalid(&["logo"]);
    }
    for file in files() {
        app.post("/status-pages/images/preview")
            .acting_as(&user)
            .header("accept", "application/json")
            .form([("kind", "logo")])
            .attach("file", file)
            .await
            .assert_status(422);
    }
    assert_eq!(StatusPage::query().first_or_fail().await?.name, "Acme");

    let shown = app
        .post("/status-pages/images/preview")
        .acting_as(&user)
        .form([("kind", "icon")])
        .attach("file", Attachment::fake_image("icon.png", 40, 20))
        .await;
    let shown = shown.assert_ok().json();
    assert_eq!((&shown["width"], &shown["height"]), (&json!(40), &json!(40)));
    assert!(
        shown["src"]
            .as_str()
            .is_some_and(|src| src.starts_with("data:image/png;base64,"))
    );
    app.assert_database_count("status_page_images", 0).await;

    for role in [TeamRole::Viewer, TeamRole::Deployer] {
        app.post("/status-pages/images/preview")
            .acting_as(&support::member(role).await?.0)
            .form([("kind", "icon")])
            .attach("file", Attachment::fake_image("icon.png", 40, 20))
            .await
            .assert_forbidden();
    }
    Ok(())
}

#[laravel::test]
async fn a_page_goes_back_two_periods(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-22T09:00:00Z".parse::<laravel::time::Timestamp>()?);
    let (_, team) = support::owner().await?;
    let (shop, _) = support::site_with_releases(&team, 1).await?;
    page_for(&team, &[(&shop, "Shop", None)]).await?;
    let id = i64::try_from(shop.id)?;
    db::query!(
        "INSERT INTO site_uptime_days (site_id, day, checks, passed)
         VALUES ({id}, '2026-12-22', 100, 100), ({id}, '2026-12-18', 1440, 1417),
                ({id}, '2026-11-20', 1440, 1440)"
    )
    .statement()
    .await?;
    create!(SiteIncident {
        site_id: shop.id,
        automatic: true,
        started_at: "2026-12-18T05:52:00Z".parse::<laravel::time::Timestamp>()?,
        ended_at: "2026-12-18T06:15:00Z".parse::<laravel::time::Timestamp>()?,
    })
    .await?;

    let newest = page(&app, "/status/acme").await;
    assert_eq!(count(&newest, "data-day="), 30);
    for part in [
        "23 Nov to 22 Dec",
        "18 Dec 2026: Down, 98.40%\nShop was down, 23 minutes\"",
        "98.50%",
        "href=\"?ago=30#uptime\" aria-label=\"Earlier: 24 Oct to 22 Nov\"",
        "Data up to",
    ] {
        assert!(newest.contains(part), "{part}");
    }
    assert!(!newest.contains("aria-label=\"Later"));

    let earlier = page(&app, "/status/acme?ago=30").await;
    for part in [
        "24 Oct to 22 Nov",
        "20 Nov 2026: Operational, 100%",
        "No trouble on any day.",
        "?ago=60#uptime",
        "?ago=0#uptime",
    ] {
        assert!(earlier.contains(part), "{part}");
    }
    // The state is of now, so it does not stand beside older days.
    assert!(!earlier.contains("Data up to"));
    assert_eq!(count(&earlier, "class=\"state "), 1, "only the incident has one");

    let oldest = page(&app, "/status/acme?ago=60").await;
    assert!(oldest.contains("24 Sep to 23 Oct") && !oldest.contains("ago=90"));
    for wrong in ["90", "-30", "030", "x", ""] {
        let html = app.get(format!("/status/acme?ago={wrong}")).await.text();
        assert!(html.contains("23 Nov to 22 Dec"), "{wrong}");
    }

    // The JSON keeps all its days.
    let answer = app.get("/status/acme.json?ago=30").await.json();
    assert_eq!(answer["sites"][0]["days"].as_array().map(Vec::len), Some(90));
    Ok(())
}

#[laravel::test]
async fn groups_start_open_on_a_small_page_or_with_a_problem(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let mut sites = Vec::new();
    for _ in 0..9 {
        let (site, _) = support::site_with_releases(&team, 1).await?;
        create!(app::models::HealthCheck {
            site_id: site.id,
            status_code: 200,
            response_ms: 80,
            checked_at: laravel::now(),
        })
        .await?;
        good_days(&site, 0..3).await?;
        sites.push(site);
    }
    let list: Vec<(&Site, &str, Option<&str>)> = sites
        .iter()
        .enumerate()
        .map(|(index, site)| (site, "Service", Some(if index < 4 { "Website" } else { "API" })))
        .collect();
    let small = page_for(&team, &list[..8]).await?;
    let html = page(&app, "/status/acme").await;
    assert_eq!(count(&html, "<details class=\"group\""), 2);
    assert_eq!(count(&html, "\" open>"), 2);
    assert!(html.contains("4 sites") && html.contains("All systems operational"));

    small.delete().await?;
    page_for(&team, &list).await?;
    assert_eq!(count(&page(&app, "/status/acme").await, "\" open>"), 0);

    incident(&sites[8], "Orders are late", 1, None).await?;
    let html = page(&app, "/status/acme").await;
    assert_eq!(count(&html, "\" open>"), 1);
    assert!(html.contains("data-keep=\"API\" open"));
    assert!(html.contains("Orders are late. All other sites work."));
    Ok(())
}

#[laravel::test]
async fn the_banner_says_what_a_visitor_notices(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-22T09:02:00Z".parse::<laravel::time::Timestamp>()?);
    let (_, team) = support::owner().await?;
    let mut sites = Vec::new();
    for _ in 0..5 {
        sites.push(support::site_with_releases(&team, 1).await?.0);
    }
    let names = ["Shop", "Payments", "Blog", "Docs", "Mail"];
    let list: Vec<(&Site, &str, Option<&str>)> =
        sites.iter().zip(names).map(|(site, name)| (site, name, None)).collect();
    page_for(&team, &list).await?;
    let check = async |answers: [i32; 5]| -> laravel::Result<()> {
        app::models::HealthCheck::query().delete().await?;
        for (site, status_code) in sites.iter().zip(answers) {
            if status_code > 0 {
                create!(app::models::HealthCheck {
                    site_id: site.id,
                    status_code,
                    response_ms: 80,
                    checked_at: laravel::now(),
                })
                .await?;
            }
        }
        Ok(())
    };
    let says = async |line: &str, sentence: &str| {
        let html = page(&app, "/status/acme").await;
        assert!(
            html.contains(&format!("<h2>{line}</h2>\n                <p>{sentence}</p>")),
            "{line}: {sentence}"
        );
    };

    check([200; 5]).await?;
    says(
        "All systems operational",
        "Every site answered its last check, and no incident is open.",
    )
    .await;
    check([200, 502, 200, 200, 200]).await?;
    says(
        "Problems with Payments",
        "You may meet slow pages or errors there. All other sites work.",
    )
    .await;
    // Not "all other sites": nobody knows about Mail.
    check([200, 502, 200, 200, 0]).await?;
    says("Problems with Payments", "You may meet slow pages or errors there.").await;
    check([502, 502, 502, 502, 200]).await?;
    says(
        "Problems with 4 sites",
        "Shop, Payments, Blog and 1 more. All other sites work.",
    )
    .await;
    check([200, 200, 200, 0, 200]).await?;
    says(
        "No data for Docs",
        "The last checks are missing, so the state is not known. All other sites work.",
    )
    .await;

    check([502, 200, 200, 200, 200]).await?;
    let since = |time: &str| format!("2026-12-22T{time}:00Z").parse::<laravel::time::Timestamp>();
    let mut down = create!(SiteIncident {
        site_id: sites[0].id,
        automatic: true,
        started_at: since("08:41")?,
        last_failed_at: laravel::now(),
    })
    .await?;
    says("Down now: Shop", "Not reachable since 08:41 UTC. All other sites work.").await;
    update!(down {
        started_at: "2026-12-20T23:10:00Z".parse::<laravel::time::Timestamp>()?
    })
    .await?;
    says(
        "Down now: Shop",
        "Not reachable since 20 Dec, 23:10 UTC. All other sites work.",
    )
    .await;
    Ok(())
}

#[laravel::test]
async fn an_open_incident_with_the_most_notes_shows_the_newest(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (shop, _) = support::site_with_releases(&team, 1).await?;
    page_for(&team, &[(&shop, "Shop", None)]).await?;
    let open = incident(&shop, "Slow today", 2, None).await?;
    let add = async |number: u64| {
        create!(IncidentNote {
            incident_id: open.id,
            state: IncidentState::Investigating,
            body: format!("Update {number}."),
            author_name: "Ada",
        })
        .await
        .map(drop)
    };
    for number in 1..=3 {
        add(number).await?;
    }
    let few = page(&app, "/status/acme").await;
    assert!(few.contains("Update 1.") && !few.contains("earlier update"));

    let most = app::actions::incidents::MOST_NOTES;
    for number in 4..=most {
        add(number).await?;
    }
    app.travel(1.minutes());
    let full = page(&app, "/status/acme").await;
    let (shown, folded) = full
        .split_once(&format!("{} earlier updates", most - 3))
        .expect("the older notes are folded");
    for number in most - 2..=most {
        assert!(shown.contains(&format!("Update {number}.")), "{number}");
    }
    assert!(!shown.contains(&format!("Update {}.", most - 3)));
    assert!(folded.contains("Update 1.") && folded.contains(&format!("Update {}.", most - 3)));
    Ok(())
}

#[laravel::test]
async fn the_history_page_lists_what_is_kept_by_month(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-22T09:00:00Z".parse::<laravel::time::Timestamp>()?);
    let (user, team) = support::owner().await?;
    let (shop, _) = support::site_with_releases(&team, 1).await?;
    let (other, _) = support::site_with_releases(&team, 1).await?;
    let sites = [(&shop, "Shop", None)];
    let saved = page_for(&team, &sites).await?;
    let day = 24;
    incident(&shop, "Slow today", 2, None).await?;
    let recent = incident(&shop, "Broken images", 3 * day + 2, Some(3 * day)).await?;
    incident(&shop, "Late mail", 31 * day + 2, Some(31 * day)).await?;
    incident(&shop, "Too old", 91 * day + 2, Some(91 * day)).await?;
    incident(&other, "Not on this page", 5, Some(4)).await?;
    for (state, body) in [
        (IncidentState::Investigating, "We are looking."),
        (IncidentState::Identified, "Found it."),
        (IncidentState::Resolved, "Fixed."),
    ] {
        create!(IncidentNote {
            incident_id: recent.id,
            state,
            body,
            author_name: "Ada",
        })
        .await?;
    }

    // The first page tells about the last days only.
    let first = page(&app, "/status/acme").await;
    assert!(first.contains("Open incident") && first.contains("Slow today") && first.contains("Broken images"));
    assert!(first.contains("2 earlier updates") && first.contains("/status/acme/history"));
    let (_, below) = first.split_once("Last 7 days").expect("the recent part");
    assert!(!below.contains("Late mail"));

    let response = app.get("/status/acme/history").await;
    response
        .assert_ok()
        .assert_header("cache-control", "public, max-age=20")
        .assert_header_contains("content-security-policy", "default-src 'none'")
        .assert_see_text_in_order(&[
            "December 2026",
            "2 incidents",
            "Slow today",
            "Broken images",
            "November 2026",
            "Late mail",
        ])
        .assert_see_text("Every incident of the last 90 days. Older ones are not kept.")
        .assert_dont_see_text("Too old")
        .assert_dont_see_text("Not on this page")
        .assert_dont_see_text("Ada");

    // More than fit on the page.
    let (id, now) = (i64::try_from(shop.id)?, laravel::now().timestamp());
    db::query!(
        "INSERT INTO site_incidents (site_id, title, started_at, ended_at, created_at, updated_at)
         SELECT {id}, 'Short trouble', {now}::timestamp - n * interval '1 hour', {now}::timestamp - n * interval '1 hour', {now}, {now}
         FROM generate_series(1, 120) AS n"
    )
    .statement()
    .await?;
    let html = page(&app, "/status/acme/history").await;
    assert_eq!(count(&html, "<li class=\"incident\">"), 100);
    assert!(html.contains("The newest 100 incidents"));

    // Switched off, the part and its page are gone at once. An open incident still shows.
    let mut quiet = look();
    quiet["show_past_incidents"] = json!(false);
    app.put(format!("/status-pages/{}", saved.public_id))
        .acting_as(&user)
        .json(form(&sites, &quiet))
        .await
        .assert_redirect();
    app.get("/status/acme/history").await.assert_not_found();
    app.get("/status/acme")
        .await
        .assert_see_text("Slow today")
        .assert_dont_see_text("Last 7 days")
        .assert_dont_see_text("View history");
    Ok(())
}

#[laravel::test]
async fn what_an_owner_switches_off_is_not_on_the_page(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (shop, _) = support::site_with_releases(&team, 1).await?;
    good_days(&shop, 0..3).await?;
    let mut saved = page_for(&team, &[(&shop, "Shop", None)]).await?;
    update!(saved { show_bars: false }).await?;
    let html = page(&app, "/status/acme?ago=30").await;
    assert!(html.contains("100%") && html.contains("Uptime of the last 30 days") && html.contains("Data up to"));
    assert!(!html.contains("data-day=") && !html.contains("ago="));
    update!(saved { show_uptime: false }).await?;
    let html = page(&app, "/status/acme").await;
    assert!(!html.contains("100%") && !html.contains("Uptime of the last"));
    assert!(html.contains("layout-classic no-bars no-uptime"));
    Ok(())
}
