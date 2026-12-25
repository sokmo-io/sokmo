use crate::support;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use app::actions::{health, incidents, status_report};
use app::jobs::{CheckSites, RunDeployment};
use app::models::{
    AuditLog, IncidentNote, IncidentState, Project, Server, Site, SiteIncident, StatusPage, StatusPageSite, Team,
    TeamRole, User,
};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::{Application, db};
use serde_json::{Value, json};
use sokmo_engine::{FakeHealth, FakeHealthChecker};

/// A published page at `/status/acme` that lists `sites` as "Shop", "Blog", and so on.
async fn page_for(team: &Team, sites: &[&Site]) -> laravel::Result<StatusPage> {
    let page = create!(StatusPage {
        team_id: team.id,
        name: "Acme",
        slug: "acme",
        published: true,
    })
    .await?;
    for ((site, name), position) in sites.iter().zip(["Shop", "Blog", "Docs"]).zip(0..) {
        create!(StatusPageSite {
            status_page_id: page.id,
            site_id: site.id,
            public_name: name,
            position,
        })
        .await?;
    }
    Ok(page)
}

async fn check(times: usize, answer: u16) -> laravel::Result<()> {
    for _ in 0..times {
        health::check_all(&FakeHealthChecker::always(answer)).await?;
    }
    Ok(())
}

/// `times` checks a minute apart.
async fn minutes(app: &Application, times: usize, answer: u16) -> laravel::Result<()> {
    for _ in 0..times {
        app.travel(1.minute());
        check(1, answer).await?;
    }
    Ok(())
}

/// The public JSON, past the short cache.
async fn public(app: &Application) -> Value {
    app.travel(21.seconds());
    let response = app.get("/status/acme.json").await;
    response.assert_ok();
    response.json()
}

fn form(site: &Site, slug: &str) -> Value {
    json!({
        "name": "Acme status",
        "slug": slug,
        "indexable": false,
        "sites": [{ "id": site.public_id, "name": "Shop", "show_domain": false }],
    })
}

fn keys(value: &Value) -> BTreeSet<&str> {
    value
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect()
}

fn same_answer(one: &TestResponse, other: &TestResponse) {
    assert_eq!(one.status(), other.status());
    assert_eq!(one.text(), other.text());
    for header in ["cache-control", "content-type", "x-robots-tag", "etag"] {
        assert_eq!(one.header(header), other.header(header), "{header}");
    }
}

#[laravel::test]
async fn visitors_need_no_session_and_get_no_cookie(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (shop, _) = support::site_with_releases(&team, 1).await?;
    let (blog, _) = support::site_with_releases(&team, 1).await?;
    check(1, 200).await?;
    page_for(&team, &[&shop, &blog]).await?;

    for path in ["/status/acme", "/status/acme.json", "/status/acme/badge.svg"] {
        app.get(path)
            .await
            .assert_ok()
            .assert_header_missing("set-cookie")
            .assert_header("cache-control", "public, max-age=20")
            .assert_header_present("etag")
            .assert_header("x-robots-tag", "noindex")
            .assert_header_present("content-type");
    }
    app.get("/status/acme")
        .await
        .assert_see_html("<h2>All systems operational</h2>")
        .assert_see_html("content=\"noindex\"")
        .assert_see_text_in_order(&["Acme", "Shop", "Blog", "Days and times are in UTC"])
        .assert_see_text("No incidents ended in the last 7 days.")
        .assert_header_contains("content-security-policy", "default-src 'none'");
    app.get("/status/acme/badge.svg")
        .await
        .assert_header("content-type", "image/svg+xml")
        .assert_see_html("<title>status: operational</title>");
    Ok(())
}

#[laravel::test]
async fn an_unpublished_page_looks_like_one_that_never_existed(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let mut page = page_for(&team, &[&site]).await?;
    update!(page { published: false }).await?;

    for end in ["", ".json", "/badge.svg", "/history", "/images/0123456789abcdef.png"] {
        let unpublished = app.get(format!("/status/acme{end}")).await;
        let unknown = app.get(format!("/status/nobody{end}")).await;
        unpublished
            .assert_not_found()
            .assert_header("cache-control", "no-store")
            .assert_header_missing("set-cookie")
            .assert_dont_see("Acme");
        same_answer(&unpublished, &unknown);
    }
    // Being signed in changes nothing.
    app.get("/status/acme").acting_as(&user).await.assert_not_found();
    Ok(())
}

/// Every key of the public answer is listed here. A new field must be added on purpose, after
/// asking whether a stranger may see it.
#[laravel::test]
async fn the_public_answer_holds_these_keys_and_nothing_private(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    let page = page_for(&team, &[&site]).await?;
    minutes(&app, 3, 502).await?;
    let incident = SiteIncident::query().first_or_fail().await?;
    app.post(format!("/incidents/{}/notes", incident.public_id))
        .acting_as(&user)
        .form([("state", "identified"), ("body", "We found the cause.")])
        .await
        .assert_redirect();

    let answer = public(&app).await;
    assert_eq!(
        keys(&answer),
        BTreeSet::from(["headline", "incidents", "name", "sites", "state", "updated_at"])
    );
    assert_eq!(
        keys(&answer["sites"][0]),
        BTreeSet::from(["days", "name", "state", "uptime_percent"])
    );
    assert_eq!(
        keys(&answer["sites"][0]["days"][0]),
        BTreeSet::from(["date", "percent", "state"])
    );
    assert_eq!(
        keys(&answer["incidents"][0]),
        BTreeSet::from([
            "duration_seconds",
            "ended_at",
            "notes",
            "site",
            "started_at",
            "state",
            "title"
        ])
    );
    assert_eq!(
        keys(&answer["incidents"][0]["notes"][0]),
        BTreeSet::from(["at", "state", "text"])
    );

    let server = site.server().first_or_fail().await?;
    let private = [
        site.domain.clone(),
        site.slug.clone(),
        site.repository.clone(),
        site.public_id.to_string(),
        site.health_path.clone(),
        server.name.clone(),
        server.ip_address.to_string(),
        server.public_id.to_string(),
        releases[0].sha.clone(),
        releases[0].sha[..7].to_owned(),
        team.name.clone(),
        team.public_id.to_string(),
        user.name.clone(),
        user.email.clone(),
        page.public_id.to_string(),
        incident.public_id.to_string(),
        "502".to_owned(),
    ];
    for path in [
        "/status/acme",
        "/status/acme?ago=30",
        "/status/acme/history",
        "/status/acme.json",
        "/status/acme/badge.svg",
    ] {
        let body = app.get(path).await.text();
        // The health path is `/up`, which "/uptime" could hold too, so look for it as a value.
        for secret in private.iter().filter(|secret| secret.len() > 3) {
            assert!(!body.contains(secret.as_str()), "{path} shows {secret}");
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_domain_shows_only_when_it_is_switched_on(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (shop, _) = support::site_with_releases(&team, 1).await?;
    let (blog, _) = support::site_with_releases(&team, 1).await?;
    let page = page_for(&team, &[&shop, &blog]).await?;
    update!(StatusPageSite::query()
        .filter(StatusPageSite::status_page_id.eq(page.id) & StatusPageSite::site_id.eq(blog.id)) {
        show_domain: true
    })
    .await?;

    let answer = public(&app).await;
    assert!(answer["sites"][0].get("domain").is_none());
    assert_eq!(answer["sites"][1]["domain"], json!(blog.domain));
    app.get("/status/acme")
        .await
        .assert_see(&blog.domain)
        .assert_dont_see(&shop.domain);
    Ok(())
}

#[laravel::test]
async fn many_visitors_cost_one_build(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    check(1, 200).await?;
    page_for(&team, &[&site]).await?;
    app.freeze_second();

    app.get("/status/acme").await.assert_ok();
    let queries = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&queries);
    db::listen(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    for visitor in 1..=20 {
        for path in ["/status/acme", "/status/acme.json", "/status/acme/badge.svg"] {
            app.get(path).with_ip([203, 0, 113, visitor]).await.assert_ok();
        }
    }
    assert_eq!(queries.load(Ordering::SeqCst), 0);

    app.travel(21.seconds());
    app.get("/status/acme").await.assert_ok();
    let one_site = queries.swap(0, Ordering::SeqCst);
    assert!(one_site > 0);

    let page = StatusPage::query().first_or_fail().await?;
    for position in 1..=4 {
        let (more, _) = support::site_with_releases(&team, 1).await?;
        create!(StatusPageSite {
            status_page_id: page.id,
            site_id: more.id,
            public_name: "More",
            position,
        })
        .await?;
    }
    app.travel(21.seconds());
    queries.store(0, Ordering::SeqCst);
    app.get("/status/acme").await.assert_ok();
    assert_eq!(queries.load(Ordering::SeqCst), one_site);
    Ok(())
}

#[laravel::test]
async fn a_visitor_who_asks_too_often_is_told_to_wait(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    for _ in 0..60 {
        app.get("/status/nobody").await.assert_not_found();
    }
    app.get("/status/nobody")
        .await
        .assert_too_many_requests()
        .assert_header("retry-after", "60");
    app.get("/status/nobody")
        .with_ip([203, 0, 113, 9])
        .await
        .assert_not_found();
    app.travel(61.seconds());
    app.get("/status/nobody").await.assert_not_found();
    Ok(())
}

#[laravel::test]
async fn a_browser_that_has_the_page_downloads_nothing(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    page_for(&team, &[&site]).await?;
    app.freeze_second();
    let etag = app
        .get("/status/acme")
        .await
        .header("etag")
        .expect("an etag")
        .to_owned();
    app.get("/status/acme")
        .header("if-none-match", etag)
        .await
        .assert_status(304);
    Ok(())
}

#[laravel::test]
async fn the_checks_open_and_close_an_incident(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (_, team) = support::owner().await?;
    let (shop, _) = support::site_with_releases(&team, 1).await?;
    page_for(&team, &[&shop]).await?;

    minutes(&app, 2, 200).await?;
    assert_eq!(public(&app).await["headline"], "All systems operational");

    minutes(&app, 2, 502).await?;
    let answer = public(&app).await;
    assert_eq!(answer["state"], "degraded");
    assert_eq!(answer["incidents"], json!([]));

    minutes(&app, 1, 502).await?;
    let answer = public(&app).await;
    assert_eq!(answer["headline"], "Down now: Shop");
    assert_eq!(answer["incidents"][0]["title"], "Shop is down");
    assert_eq!(answer["incidents"][0]["state"], "ongoing");
    assert_eq!(answer["incidents"][0]["ended_at"], Value::Null);
    app.get("/status/acme/badge.svg").await.assert_see("down");

    minutes(&app, 10, 502).await?;
    minutes(&app, 1, 200).await?;
    let answer = public(&app).await;
    assert_eq!(answer["state"], "operational");
    assert_eq!(answer["incidents"].as_array().map(Vec::len), Some(1));
    let incident = &answer["incidents"][0];
    assert_eq!(incident["title"], "Shop was down");
    assert_eq!(incident["state"], "resolved");
    // From the first failed check to the one that passed.
    let seconds = incident["duration_seconds"].as_i64().unwrap_or_default();
    assert!((13 * 60..15 * 60).contains(&seconds), "{seconds}");
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn a_deploy_that_rolled_back_is_no_incident(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new()
        .with_health(FakeHealthChecker::always(500))
        .install(&app);
    let (site, releases, deployment, _) = support::queued_deploy(&app).await?;
    support::switch_from(&runner, &releases[0].sha);
    app.job(RunDeployment { deployment }).await.assert_succeeded();
    app.assert_database_has("deployments", json!({ "status": "rolled_back" }))
        .await;
    let team = Team::find_or_fail(site.team_id).await?;
    page_for(&team, &[&site]).await?;
    check(3, 200).await?;

    let answer = public(&app).await;
    assert_eq!(answer["state"], "operational");
    assert_eq!(answer["incidents"], json!([]));
    Ok(())
}

#[laravel::test]
async fn time_the_panel_was_offline_is_no_data(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (_, team) = support::owner().await?;
    let (shop, _) = support::site_with_releases(&team, 1).await?;
    page_for(&team, &[&shop]).await?;
    minutes(&app, 3, 200).await?;

    // The panel's line is cut: no site answers, and the panel reaches nothing else either.
    let mut remote = support::FakeRemote::new().with_health(FakeHealthChecker::new(vec![
        FakeHealth::Error(
            "no route to host".into()
        );
        6
    ]));
    remote.panel_offline = true;
    remote.install(&app);
    for _ in 0..6 {
        app.travel(1.minute());
        Box::pin(app.job(CheckSites).into_future()).await.assert_succeeded();
    }
    app.assert_database_count("health_checks", 3).await;
    let answer = public(&app).await;
    assert_eq!(answer["headline"], "No data for Shop");
    assert_eq!(answer["incidents"], json!([]));
    assert_eq!(answer["sites"][0]["uptime_percent"], 100.0);

    // The panel is online and the site is not: that is an outage.
    support::FakeRemote::new()
        .with_health(FakeHealthChecker::new(vec![
            FakeHealth::Error(
                "connection refused".into()
            );
            3
        ]))
        .install(&app);
    for _ in 0..3 {
        app.travel(1.minute());
        Box::pin(app.job(CheckSites).into_future()).await.assert_succeeded();
    }
    assert_eq!(public(&app).await["state"], "down");

    // The panel itself was off for two days while the site was down. Nobody knows what happened.
    app.travel(2.days());
    let answer = public(&app).await;
    assert_eq!(answer["state"], "no_data");
    assert_ne!(answer["incidents"][0]["ended_at"], Value::Null);
    let days = answer["sites"][0]["days"].as_array().cloned().unwrap_or_default();
    assert_eq!(days.len(), 90);
    assert_eq!(
        days[88],
        json!({ "date": days[88]["date"], "state": "no_data", "percent": null })
    );
    assert_eq!(days[89]["state"], "no_data");

    minutes(&app, 1, 200).await?;
    let ended = SiteIncident::query().first_or_fail().await?;
    assert_eq!(ended.ended_at, ended.last_failed_at);
    Ok(())
}

#[laravel::test]
async fn slow_answers_make_a_site_degraded(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (shop, _) = support::site_with_releases(&team, 1).await?;
    page_for(&team, &[&shop]).await?;
    check(3, 200).await?;
    db::query!("UPDATE health_checks SET response_ms = 2500")
        .statement()
        .await?;
    let answer = public(&app).await;
    assert_eq!(answer["headline"], "Problems with Shop");
    assert_eq!(answer["sites"][0]["state"], "degraded");
    Ok(())
}

#[laravel::test]
async fn members_with_deploy_rights_tell_visitors_about_an_incident(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (user, team) = support::member(TeamRole::Deployer).await?;
    let (shop, _) = support::site_with_releases(&team, 1).await?;
    let page = page_for(&team, &[&shop]).await?;
    minutes(&app, 3, 200).await?;
    let open = format!("/status-pages/{}/incidents", page.public_id);
    let id = shop.public_id.to_string();

    app.post(&open)
        .acting_as(&user)
        .form([
            ("site", id.as_str()),
            ("title", "Slow payments"),
            ("state", "resolved"),
            ("body", "Done."),
        ])
        .await
        .assert_invalid(&["state"]);
    app.post(&open)
        .acting_as(&user)
        .form([
            ("site", id.as_str()),
            ("title", "Slow payments"),
            ("state", "investigating"),
            ("body", "<b>We are looking</b> into it."),
        ])
        .await
        .assert_redirect();
    let answer = public(&app).await;
    assert_eq!(answer["headline"], "Problems with Shop");
    assert_eq!(answer["incidents"][0]["title"], "Slow payments");
    assert_eq!(answer["incidents"][0]["state"], "investigating");
    app.get("/status/acme")
        .await
        .assert_see_text("<b>We are looking</b> into it.")
        .assert_dont_see_html("<b>We are looking</b>");

    let incident = SiteIncident::query().first_or_fail().await?;
    let path = format!("/incidents/{}", incident.public_id);
    app.put(&path)
        .acting_as(&user)
        .form([("title", "Payments are slow")])
        .await
        .assert_redirect();
    let note = IncidentNote::query().first_or_fail().await?;
    app.put(format!("{path}/notes/{}", note.public_id))
        .acting_as(&user)
        .form([("body", "We are looking into it.")])
        .await
        .assert_redirect();
    app.travel(5.minutes());
    app.post(format!("{path}/notes"))
        .acting_as(&user)
        .form([("state", "resolved"), ("body", "Payments are fast again.")])
        .await
        .assert_redirect();

    check(1, 200).await?;
    let answer = public(&app).await;
    assert_eq!(answer["state"], "operational");
    let told = &answer["incidents"][0];
    assert_eq!(told["title"], "Payments are slow");
    assert_eq!(told["state"], "resolved");
    assert_eq!(told["notes"][0]["text"], "We are looking into it.");
    assert_eq!(told["notes"][1]["state"], "resolved");

    let actions = AuditLog::query().order_by(AuditLog::id).pluck(AuditLog::action).await?;
    assert_eq!(
        actions,
        ["incident.open", "incident.edit", "incident.note.edit", "incident.close"]
    );
    app.delete(&path).acting_as(&user).await.assert_redirect();
    assert_eq!(public(&app).await["incidents"], json!([]));
    Ok(())
}

#[laravel::test]
async fn an_incident_has_so_many_notes_and_can_still_be_closed(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (shop, _) = support::site_with_releases(&team, 1).await?;
    page_for(&team, &[&shop]).await?;
    let first = incidents::open(&user, &shop, "Slow payments", IncidentState::Investigating, "Note 0").await?;
    for n in 1..100 {
        incidents::add_note(&user, &first, IncidentState::Monitoring, &format!("Note {n}")).await?;
    }
    let path = format!("/incidents/{}/notes", first.public_id);
    let note = |state: &'static str| {
        app.post(&path)
            .acting_as(&user)
            .form([("state", state), ("body", "One more.")])
    };
    note("monitoring").await.assert_invalid(&["body"]);
    note("resolved").await.assert_redirect().assert_valid(&["body"]);
    note("resolved").await.assert_invalid(&["body"]);
    // The page has the newest of them, the oldest first.
    let notes = public(&app).await["incidents"][0]["notes"].clone();
    let notes = notes.as_array().unwrap();
    assert_eq!(notes.len(), 100);
    assert_eq!(
        (&notes[0]["text"], &notes[99]["text"]),
        (&json!("Note 1"), &json!("One more."))
    );

    // Very long ones leave when all together are too much for a page.
    let body = "a".repeat(200_000);
    update!(IncidentNote::query().filter(IncidentNote::incident_id.eq(first.id)) { body: body }).await?;
    let told = status_report::history(&[shop.id], 30).await?;
    assert_eq!(told[0].notes.len(), 5);
    Ok(())
}

#[laravel::test]
async fn every_incident_keeps_its_newest_note(_app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (shop, _) = support::site_with_releases(&team, 1).await?;
    let (blog, _) = support::site_with_releases(&team, 1).await?;
    let first = incidents::open(&user, &shop, "Slow payments", IncidentState::Investigating, "One").await?;
    incidents::add_note(&user, &first, IncidentState::Monitoring, "Two").await?;
    let busy = incidents::open(&user, &blog, "Slow pages", IncidentState::Investigating, "One").await?;
    for _ in 0..6 {
        incidents::add_note(&user, &busy, IncidentState::Investigating, "More").await?;
    }
    let body = "a".repeat(200_000);
    update!(IncidentNote::query().filter(IncidentNote::incident_id.eq(busy.id)) { body: body }).await?;
    let told = status_report::history(&[shop.id, blog.id], 30).await?;
    let notes = |id: u64| told.iter().find(|told| told.incident.id == id).unwrap().notes.clone();
    assert_eq!(notes(busy.id).len(), 5);
    // An open one keeps what the page shows without a press.
    assert_eq!(notes(first.id).len(), 2);
    incidents::add_note(&user, &first, IncidentState::Resolved, "Three").await?;
    incidents::add_note(&user, &busy, IncidentState::Investigating, "More").await?;
    update!(IncidentNote::query().filter(IncidentNote::incident_id.eq(busy.id)) { body: "a".repeat(1_100_000) })
        .await?;
    let told = status_report::history(&[shop.id, blog.id], 30).await?;
    let notes = |id: u64| told.iter().find(|told| told.incident.id == id).unwrap().notes.clone();
    assert_eq!(notes(busy.id).len(), status_report::OPEN_NOTES);
    let kept = notes(first.id);
    assert_eq!((kept.len(), kept[0].state), (1, IncidentState::Resolved));
    Ok(())
}

#[laravel::test]
async fn what_the_checks_recorded_cannot_be_rewritten(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (user, team) = support::owner().await?;
    let (shop, _) = support::site_with_releases(&team, 1).await?;
    page_for(&team, &[&shop]).await?;
    minutes(&app, 3, 502).await?;
    let incident = SiteIncident::query().first_or_fail().await?;
    let path = format!("/incidents/{}", incident.public_id);
    let note = |state: &'static str| {
        app.post(format!("{path}/notes"))
            .acting_as(&user)
            .form([("state", state), ("body", "A note.")])
    };

    app.put(&path)
        .acting_as(&user)
        .form([("title", "All good")])
        .await
        .assert_invalid(&["incident"]);
    app.delete(&path).acting_as(&user).await.assert_invalid(&["incident"]);
    note("resolved").await.assert_invalid(&["state"]);
    note("monitoring").await.assert_redirect().assert_valid(&["state"]);
    assert_eq!(public(&app).await["incidents"][0]["state"], "monitoring");

    minutes(&app, 1, 200).await?;
    note("monitoring").await.assert_invalid(&["state"]);
    note("resolved").await.assert_valid(&["state"]);
    assert_eq!(IncidentNote::query().count().await?, 2);
    let kept = SiteIncident::find_or_fail(incident.id).await?;
    assert!(kept.automatic && kept.title.is_none() && kept.ended_at.is_some());
    Ok(())
}

#[laravel::test]
async fn an_owner_creates_changes_publishes_and_deletes_a_page(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;

    let created = app.get("/status-pages/create").acting_as(&user).await;
    let slug = created
        .assert_ok()
        .assert_inertia()
        .component("StatusPages/Create")
        .prop("slug")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .expect("a slug");
    assert_eq!(slug.len(), 12);

    let answer = app
        .post("/status-pages")
        .acting_as(&user)
        .json(form(&site, &slug))
        .await;
    let page = StatusPage::query().first_or_fail().await?;
    answer.assert_redirect_to(format!("/status-pages/{}/edit", page.public_id));
    assert!(!page.published && !page.indexable);
    app.get(format!("/status/{slug}")).await.assert_not_found();

    let path = format!("/status-pages/{}", page.public_id);
    let publish = |published: bool| {
        app.put(format!("{path}/publication"))
            .acting_as(&user)
            .json(json!({ "published": published }))
    };
    publish(true).await.assert_redirect();
    app.get(format!("/status/{slug}")).await.assert_ok();

    // A change in the panel is public at once, and the old address is gone at once.
    let mut changed = form(&site, "acme");
    changed["name"] = json!("Acme now");
    changed["indexable"] = json!(true);
    app.put(&path).acting_as(&user).json(changed).await.assert_redirect();
    app.get(format!("/status/{slug}")).await.assert_not_found();
    app.get("/status/acme")
        .await
        .assert_ok()
        .assert_see_text("Acme now")
        .assert_header_missing("x-robots-tag")
        .assert_dont_see_html("noindex");

    publish(false).await.assert_redirect();
    app.get("/status/acme").await.assert_not_found();
    app.delete(&path)
        .acting_as(&user)
        .await
        .assert_redirect_to("/status-pages");
    app.assert_database_count("status_page_sites", 0).await;
    assert_eq!(
        AuditLog::query().order_by(AuditLog::id).pluck(AuditLog::action).await?,
        [
            "status_page.create",
            "status_page.publish",
            "status_page.update",
            "status_page.unpublish",
            "status_page.delete"
        ]
    );
    app.get("/")
        .acting_as(&user)
        .await
        .assert_see("published the status page Acme now.");
    Ok(())
}

#[laravel::test]
async fn a_page_needs_a_free_address_and_sites_of_the_team(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (_, other) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let (foreign, _) = support::site_with_releases(&other, 1).await?;
    page_for(&other, &[&foreign]).await?;

    for slug in ["", "ab", "Shop", "my shop", "-shop", "a--b", "shop.json", "acme"] {
        app.post("/status-pages")
            .acting_as(&user)
            .json(form(&site, slug))
            .await
            .assert_invalid(&["slug"]);
    }
    let mut none = form(&site, "shop");
    none["sites"] = json!([]);
    let mut twice = form(&site, "shop");
    twice["sites"] = json!([twice["sites"][0], twice["sites"][0]]);
    for input in [none, twice, form(&foreign, "shop")] {
        app.post("/status-pages")
            .acting_as(&user)
            .json(input)
            .await
            .assert_invalid(&["sites"]);
    }
    app.assert_database_count("status_pages", 1).await;

    // Eleven were tried. After twenty in a minute nobody learns more about the addresses of others.
    for n in 11..20 {
        let answer = app
            .post("/status-pages")
            .acting_as(&user)
            .json(form(&site, "acme"))
            .await;
        assert_eq!(answer.status(), 422, "{n}");
    }
    let answer = app
        .post("/status-pages")
        .acting_as(&user)
        .json(form(&site, "acme"))
        .await;
    assert_eq!(answer.status(), 429);
    Ok(())
}

#[laravel::test]
async fn the_preview_is_the_public_page_with_sites_of_the_team_only(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (_, other) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let (foreign, _) = support::site_with_releases(&other, 1).await?;
    check(1, 200).await?;

    let preview = |site: &Site| {
        app.post("/status-pages/preview").acting_as(&user).json(json!({
            "name": "Acme",
            "sites": [{ "id": site.public_id, "name": "Shop", "show_domain": true }],
            "look": {
                "layout": "classic", "theme": "system",
                "show_bars": true, "show_uptime": true, "show_past_incidents": true,
            },
        }))
    };
    let response = preview(&site).await;
    let html = response.assert_ok().json()["html"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(html.contains("<h2>All systems operational</h2>") && html.contains(&site.domain));
    assert!(!html.contains("<script") && !html.contains(" href=\"?ago") && !html.contains("/status/"));
    preview(&foreign).await.assert_invalid(&["sites"]);
    Ok(())
}

#[laravel::test]
async fn each_role_can_do_its_part(app: Application) -> laravel::Result<()> {
    for role in TeamRole::ALL {
        let (user, team) = support::member(role).await?;
        let (site, _) = support::site_with_releases(&team, 1).await?;
        let page = page_for(&team, &[&site]).await?;
        let path = format!("/status-pages/{}", page.public_id);
        app.get("/status-pages").acting_as(&user).await.assert_ok();
        app.get(&path)
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_inertia()
            .component("StatusPages/Show")
            .equals("can_manage", role.can_manage())
            .equals("can_deploy", role.can_deploy());

        let manage = if role.can_manage() { 302 } else { 403 };
        let opened = if role.can_manage() { 200 } else { 403 };
        let deploy = if role.can_deploy() { 302 } else { 403 };
        app.get("/status-pages/create")
            .acting_as(&user)
            .await
            .assert_status(opened);
        app.get(format!("{path}/edit"))
            .acting_as(&user)
            .await
            .assert_status(opened);
        app.post(format!("{path}/incidents"))
            .acting_as(&user)
            .json(json!({ "site": site.public_id, "title": "Slow", "state": "identified", "body": "A note." }))
            .await
            .assert_status(deploy);
        app.put(&path)
            .acting_as(&user)
            .json(form(&site, "acme"))
            .await
            .assert_status(manage);
        app.put(format!("{path}/publication"))
            .acting_as(&user)
            .json(json!({ "published": false }))
            .await
            .assert_status(manage);
        app.delete(&path).acting_as(&user).await.assert_status(manage);
        StatusPage::query().delete().await?;
    }
    Ok(())
}

#[laravel::test]
async fn another_team_finds_nothing(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (stranger, _) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let page = page_for(&team, &[&site]).await?;
    let incident = create!(SiteIncident {
        site_id: site.id,
        title: "Slow",
        started_at: laravel::now(),
    })
    .await?;
    let note = create!(IncidentNote {
        incident_id: incident.id,
        state: IncidentState::Identified,
        body: "A note.",
        author_name: "Ada",
    })
    .await?;
    let as_stranger = |request: laravel::testing::TestRequest| request.acting_as(&stranger);
    let pages = format!("/status-pages/{}", page.public_id);
    let incidents = format!("/incidents/{}", incident.public_id);

    as_stranger(app.get("/status-pages")).await.assert_dont_see("Acme");
    for request in [
        app.get(&pages),
        app.get(format!("{pages}/edit")),
        app.put(&pages).json(form(&site, "taken")),
        app.delete(&pages),
        app.put(format!("{pages}/publication"))
            .json(json!({ "published": false })),
        app.post(format!("{pages}/incidents"))
            .json(json!({ "site": site.public_id, "title": "x", "state": "identified", "body": "x" })),
        app.put(&incidents).json(json!({ "title": "x" })),
        app.delete(&incidents),
        app.post(format!("{incidents}/notes"))
            .json(json!({ "state": "resolved", "body": "x" })),
        app.put(format!("{incidents}/notes/{}", note.public_id))
            .json(json!({ "body": "x" })),
    ] {
        as_stranger(request).await.assert_not_found();
    }

    // A note is only found under its own incident.
    let (user, own_team) = support::owner().await?;
    let (own, _) = support::site_with_releases(&own_team, 1).await?;
    let own = create!(SiteIncident {
        site_id: own.id,
        title: "Mine",
        started_at: laravel::now(),
    })
    .await?;
    app.put(format!("/incidents/{}/notes/{}", own.public_id, note.public_id))
        .acting_as(&user)
        .json(json!({ "body": "x" }))
        .await
        .assert_not_found();
    assert_eq!(IncidentNote::find_or_fail(note.id).await?.body, "A note.");
    app.assert_database_count("status_pages", 1).await;
    Ok(())
}

#[laravel::test]
async fn a_page_whose_sites_are_gone_says_so(app: Application) -> laravel::Result<()> {
    let (user, team): (User, Team) = support::owner().await?;
    let page = page_for(&team, &[]).await?;
    let answer = public(&app).await;
    assert_eq!(answer["headline"], "No sites to show yet");
    assert_eq!(answer["state"], "no_data");
    app.get("/status/acme").await.assert_ok().assert_dont_see_text("Uptime");

    let path = format!("/status-pages/{}/publication", page.public_id);
    for (published, invalid) in [(false, false), (true, true)] {
        let response = app
            .put(&path)
            .acting_as(&user)
            .json(json!({ "published": published }))
            .await;
        if invalid {
            response.assert_invalid(&["published"]);
        } else {
            response.assert_redirect();
        }
    }
    Ok(())
}

/// The ids in a list of sites.
fn ids(sites: &Value) -> Vec<String> {
    let list = sites.as_array().expect("a list");
    list.iter()
        .map(|site| site["id"].as_str().or(site.as_str()).expect("an id").to_owned())
        .collect()
}

#[laravel::test]
async fn a_page_starts_from_a_project_or_a_site(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (shop, _) = support::site_with_releases(&team, 1).await?;
    let (blog, _) = support::site_with_releases(&team, 1).await?;
    let (mut wiki, _) = support::site_with_releases(&team, 1).await?;
    let tools = create!(Project {
        team_id: team.id,
        name: "Tools",
    })
    .await?;
    let server = Server::find_or_fail(wiki.server_id).await?;
    update!(wiki { project_id: tools.id }).await?;
    let main = Project::resolve(team.id, None).await?;
    let (_, others) = support::owner().await?;
    let (theirs, _) = support::site_with_releases(&others, 1).await?;
    let foreign = Project::resolve(others.id, None).await?;

    for (query, expected) in [
        (String::new(), vec![]),
        (format!("?project={}", main.public_id), vec![&shop, &blog]),
        (format!("?project={}", tools.public_id), vec![&wiki]),
        (format!("?server={}", server.public_id), vec![&wiki]),
        (format!("?site={}", blog.public_id), vec![&blog]),
        (format!("?project={}", foreign.public_id), vec![]),
        (
            format!("?server={}", support::server_public_id(theirs.server_id).await?),
            vec![],
        ),
        (format!("?site={}", theirs.public_id), vec![]),
    ] {
        let page = app.get(format!("/status-pages/create{query}")).acting_as(&user).await;
        let page = page.assert_ok().assert_inertia();
        assert_eq!(ids(page.prop("sites").expect("sites")).len(), 3);
        let chosen: BTreeSet<String> = ids(page.prop("chosen").expect("chosen")).into_iter().collect();
        let expected: BTreeSet<String> = expected.iter().map(|site| site.public_id.to_string()).collect();
        assert_eq!(chosen, expected, "{query}");
    }
    Ok(())
}

#[laravel::test]
async fn a_new_site_of_the_project_is_offered_and_never_public_by_itself(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (shop, _) = support::site_with_releases(&team, 1).await?;
    let (blog, _) = support::site_with_releases(&team, 1).await?;
    let mut page = page_for(&team, &[&shop, &blog]).await?;
    let alone = create!(StatusPage {
        team_id: team.id,
        name: "Shop",
        slug: "shop",
        published: true,
    })
    .await?;
    create!(StatusPageSite {
        status_page_id: alone.id,
        site_id: shop.id,
        public_name: "Shop",
        position: 0,
    })
    .await?;
    app.travel(1.minute());
    let (api, _) = support::site_with_releases(&team, 1).await?;

    let offered = async |page: &StatusPage, end: &str| {
        let answer = app
            .get(format!("/status-pages/{}{end}", page.public_id))
            .acting_as(&user)
            .await;
        ids(answer
            .assert_ok()
            .assert_inertia()
            .prop("new_sites")
            .expect("new_sites"))
    };
    assert_eq!(offered(&page, "").await, [api.public_id.to_string()]);
    assert_eq!(offered(&page, "/edit").await, [api.public_id.to_string()]);
    // This page is about one site, not about the project.
    assert!(offered(&alone, "").await.is_empty());
    assert_eq!(public(&app).await["sites"].as_array().map(Vec::len), Some(2));

    let projects = app.get("/projects").acting_as(&user).await;
    let rows = projects
        .assert_ok()
        .assert_inertia()
        .prop("rows")
        .expect("rows")
        .clone();
    assert_eq!(rows[0]["status_page"], json!(page.public_id));
    let site = app.get(format!("/sites/{}", shop.public_id)).acting_as(&user).await;
    let shown = site.assert_ok().assert_inertia().prop("status_page").cloned();
    assert_eq!(shown, Some(json!(alone.public_id)));

    // Two of many sites were picked by hand.
    let mut others = Vec::new();
    for _ in 0..3 {
        others.push(support::site_with_releases(&team, 1).await?.0);
    }
    app.travel(1.minute());
    update!(page {
        updated_at: laravel::now()
    })
    .await?;
    app.travel(1.minute());
    support::site_with_releases(&team, 1).await?;
    assert!(offered(&page, "").await.is_empty());

    // Unless they are most of what is on one server.
    for site in [&shop, &blog] {
        let mut site = Site::find_or_fail(site.id).await?;
        update!(site {
            server_id: api.server_id
        })
        .await?;
    }
    let mut fresh = support::site_with_releases(&team, 1).await?.0;
    update!(fresh {
        server_id: api.server_id
    })
    .await?;
    assert_eq!(offered(&page, "").await, [fresh.public_id.to_string()]);

    // Saving without it is an answer too.
    app.travel(1.minute());
    let mut kept = form(&shop, "acme");
    kept["sites"] = json!([{ "id": shop.public_id, "name": "Shop" }, { "id": blog.public_id, "name": "Blog" }]);
    app.put(format!("/status-pages/{}", page.public_id))
        .acting_as(&user)
        .json(kept)
        .await
        .assert_redirect();
    assert!(offered(&page, "").await.is_empty());
    Ok(())
}

#[laravel::test]
async fn a_draft_can_be_saved_and_published_at_once(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let mut page = page_for(&team, &[&site]).await?;
    update!(page { published: false }).await?;
    app.get("/status/acme").await.assert_not_found();

    let mut draft = form(&site, "acme");
    draft["publish"] = json!(true);
    app.put(format!("/status-pages/{}", page.public_id))
        .acting_as(&user)
        .json(draft)
        .await
        .assert_redirect();
    app.get("/status/acme").await.assert_ok().assert_see_text("Acme status");
    assert_eq!(
        AuditLog::query().order_by(AuditLog::id).pluck(AuditLog::action).await?,
        ["status_page.update", "status_page.publish"]
    );
    Ok(())
}

/// The page a site offers for "Tell visitors".
async fn offered(app: &Application, user: &User, site: &Site) -> Value {
    let response = app.get(format!("/sites/{}", site.public_id)).acting_as(user).await;
    response.assert_ok();
    response
        .assert_inertia()
        .prop("incident_page")
        .cloned()
        .unwrap_or(Value::Null)
}

#[laravel::test]
async fn a_site_offers_to_tell_visitors_only_on_a_published_page(app: Application) -> laravel::Result<()> {
    for role in TeamRole::ALL {
        let (user, team) = support::member(role).await?;
        let (shop, _) = support::site_with_releases(&team, 1).await?;
        let (blog, _) = support::site_with_releases(&team, 1).await?;
        let mut page = page_for(&team, &[&shop]).await?;

        let expected = if role.can_deploy() {
            json!(page.public_id)
        } else {
            Value::Null
        };
        assert_eq!(offered(&app, &user, &shop).await, expected, "{role:?}");
        assert_eq!(offered(&app, &user, &blog).await, Value::Null);

        update!(page { published: false }).await?;
        assert_eq!(offered(&app, &user, &shop).await, Value::Null);
        StatusPage::query().delete().await?;
    }
    Ok(())
}
