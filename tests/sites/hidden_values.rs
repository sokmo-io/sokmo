//! Where values of the environment stay hidden after they changed.

use crate::support;
use crate::support::SignsIn as _;

use app::actions::diary_reasons;
use app::models::{AuditLog, DeploymentStatus, SetupStatus, Site, TeamRole, User};
use laravel::db;
use laravel::model::update;
use laravel::queue;
use laravel::testing::prelude::*;
use sokmo_engine::FakeResponse;

fn entry(cursor: &str, message: &str) -> String {
    json!({
        "__CURSOR": cursor, "__REALTIME_TIMESTAMP": "1704067200000000", "_SYSTEMD_UNIT": "", "MESSAGE": message
    })
    .to_string()
}

async fn live(environment: &str) -> laravel::Result<(User, Site)> {
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        setup_status: SetupStatus::Ok,
        environment: environment,
    })
    .await?;
    Ok((owner, site))
}

#[laravel::test]
async fn a_replaced_value_stays_hidden_and_is_stored_encrypted(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (owner, site) = live("API_TOKEN=not-a-real-one\nPART=not-a-real\nGONE=\"${PART}-two\"\n").await?;
    for body in [
        json!({"key": "API_TOKEN", "value": "not-a-real-three", "restart": false}),
        json!({"key": "GONE", "remove": true}),
        json!({"key": "API_TOKEN", "value": "not-a-real-four", "restart": true}),
    ] {
        app.post(format!("/sites/{}/environment", site.public_id))
            .signed_in_as(&owner)
            .json(body)
            .await
            .assert_redirect();
    }
    // Once the app has the new values, only the retired lines still know the old ones.
    runner.on_key(
        "site.status",
        FakeResponse::ok().stdout("active\nactive\nactive\nactive"),
    );
    app.job(support::environment_job(&site).await?).await.assert_succeeded();
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.environment_status(), Some("applied"));
    assert!(site.environment_before.is_none());
    runner.on_key(
        "site.journal",
        FakeResponse::ok().stdout(entry(
            "s=1",
            "not-a-real-one not-a-real-two not-a-real-three not-a-real-four",
        )),
    );
    app.get(format!("/sites/{}/logs/lines", site.public_id))
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_json_path("lines.0.msg", "[redacted] [redacted] [redacted] [redacted]");

    let stored: String = db::table("sites")
        .filter(db::col("id").eq(i64::try_from(site.id)?))
        .value("environment_retired")
        .await?
        .expect("the old values are kept for this");
    assert!(!stored.contains("not-a-real"));
    let page = app
        .get(format!("/sites/{}/environment", site.public_id))
        .acting_as(&owner)
        .await;
    assert!(!page.assert_ok().text().contains("not-a-real"));
    Ok(())
}

#[laravel::test]
async fn the_number_of_old_values_has_a_limit(_app: Application) -> laravel::Result<()> {
    let (_, site) = live("API_TOKEN=not-a-real-0\n").await?;
    for n in 1..=3 {
        let lines: String = (0..200).map(|key| format!("KEY_{key}=not-real-{n}-{key}\n")).collect();
        let mut latest = Site::find_or_fail(site.id).await?;
        let retired = app::actions::environments::retired_by(&latest, &lines);
        update!(latest {
            environment_retired: retired,
            environment: lines.as_str(),
        })
        .await?;
    }
    let latest = Site::find_or_fail(site.id).await?;
    let old = latest.environment_retired.as_deref().unwrap();
    // The newest stay.
    assert!(old.lines().count() <= 400 && old.contains("not-real-2-199") && !old.contains("not-a-real-0"));
    Ok(())
}

#[laravel::test]
async fn a_reason_in_the_diary_hides_what_is_a_secret_now(app: Application) -> laravel::Result<()> {
    let (viewer, team) = support::member(TeamRole::Viewer).await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        environment: "HOOK=https://example.com/not-a-real-one\n"
    })
    .await?;
    let reason = "it stopped at https://example.com/not-a-real-one";
    for (target, meta) in [
        (site.domain.as_str(), json!({ "reason": reason })),
        ("another.example.com", json!({ "reason": reason })),
        (site.domain.as_str(), json!({ "note": 1 })),
    ] {
        AuditLog::for_team(&viewer, team.id, "site.setup", target, "failed", Some(meta)).await?;
    }
    for page in ["/audit", "/"] {
        let shown = app
            .get(page)
            .acting_as(&viewer)
            .await
            .assert_ok()
            .text()
            .replace("\\/", "/");
        assert_eq!(shown.matches("it stopped at [redacted]").count(), 1, "{page}");
    }
    Ok(())
}

/// What the Diary has stored as the reasons, in order.
async fn stored() -> laravel::Result<Vec<String>> {
    let logs = AuditLog::query().order_by(AuditLog::id).get().await?;
    Ok(logs
        .into_iter()
        .filter_map(|log| Some(log.meta?.get("reason")?.as_str()?.to_owned()))
        .collect())
}

#[laravel::test]
async fn old_reasons_are_cleaned_by_their_deployment(_app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let mut ids = Vec::new();
    let mut names = Vec::new();
    for value in ["not-a-real-one", "ordinary", "unreadable"] {
        let (mut site, releases) = support::site_with_releases(&team, 1).await?;
        let deployment = support::deployed(&site, &releases[0], DeploymentStatus::Failed).await?;
        names.push(site.domain.clone());
        update!(site {
            environment: format!("API_TOKEN={value}")
        })
        .await?;
        ids.push((site, deployment.id));
    }
    // The second site has the name that the first one had.
    let reason = "an ordinary reason with not-a-real-one";
    for (target, deployment) in [
        (&names[0], Some(ids[0].1)),
        (&names[1], Some(ids[0].1)),
        (&names[1], None),
        (&names[2], Some(ids[2].1)),
        (&names[1], Some(u64::from(u32::MAX))),
    ] {
        let meta = json!({ "reason": reason, "deployment_id": deployment });
        AuditLog::for_team(&owner, team.id, "deploy", target, "failed", Some(meta)).await?;
    }
    garble(&ids[2].0).await?;
    for _ in 0..2 {
        diary_reasons::clean_stored(&db::default_connection()?).await?;
    }
    let cleaned = "an ordinary reason with [redacted]";
    assert_eq!(stored().await?, [cleaned, cleaned, reason, reason, reason]);

    // Trouble in the database ends the upgrade, which then runs again.
    db::query!("ALTER TABLE sites RENAME COLUMN environment_config_keys TO away")
        .statement()
        .await?;
    assert!(diary_reasons::clean_stored(&db::default_connection()?).await.is_err());
    Ok(())
}

/// Another key encrypted what is stored.
async fn garble(site: &Site) -> laravel::Result<()> {
    let id = i64::try_from(site.id)?;
    db::query!("UPDATE sites SET environment = 'not a payload' WHERE id = {id}")
        .statement()
        .await?;
    Ok(())
}

#[laravel::test]
async fn the_diary_opens_also_when_a_site_cannot_be_read(app: Application) -> laravel::Result<()> {
    let (viewer, team) = support::member(TeamRole::Viewer).await?;
    for name in ["first", "second"] {
        let (mut site, _) = support::site_with_releases(&team, 1).await?;
        update!(site {
            environment: "API_TOKEN=not-a-real-one"
        })
        .await?;
        let meta = json!({ "reason": format!("{name} stopped at not-a-real-one") });
        AuditLog::for_team(&viewer, team.id, "site.setup", &site.domain, "failed", Some(meta)).await?;
        if name == "first" {
            garble(&site).await?;
            // Other things can have the name of a site.
            let meta = json!({ "reason": "the bucket is away" });
            AuditLog::for_team(&viewer, team.id, "storage.test", &site.domain, "failed", Some(meta)).await?;
        }
    }
    let page = app.get("/audit").acting_as(&viewer).await;
    let page = page.assert_ok().text();
    assert!(page.contains("second stopped at [redacted]") && page.contains("the bucket is away"));
    assert!(!page.contains("first stopped") && !page.contains("not-a-real-one"));
    assert!(page.contains("Sokmo cannot read the environment of this site"));
    Ok(())
}
