//! Values that the build writes into the JavaScript: a browser gets a change of one only with a new build.

use crate::support::{self, SignsIn as _};

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use app::jobs::DeployWorkflowRun;
use app::models::{
    ActorType, AuditLog, Deployment, DeploymentStatus, DomainChangeState, DomainRole, Membership, Release, SetupStatus,
    Site, SiteDomainChange, SiteStatus, TeamRole, User,
};
use app::services::github::GitHub;
use laravel::model::{create, joined, update};
use laravel::testing::prelude::*;
use laravel::time::{Dates, Timestamp, ToSpan};
use laravel::{db, queue};
use serde_json::{Value, json};
use sokmo_github::FakeHttpClient;

/// The names, without what the page knows about them.
async fn waiting(app: &Application, user: &User, site: &Site) -> laravel::Result<Value> {
    let keys = with_types(app, user, site).await?;
    let names = keys.as_array().or_abort(404)?.iter();
    Ok(names.map(|entry| entry["key"].clone()).collect())
}

async fn with_types(app: &Application, user: &User, site: &Site) -> laravel::Result<Value> {
    let page = app
        .get(format!("/sites/{}/environment", site.public_id))
        .acting_as(user)
        .await;
    let props = json!(page.assert_ok().assert_inertia().page().props);
    assert!(!props.to_string().contains("value-of-nobody"));
    Ok(props["env_next_build"].clone())
}

#[laravel::test]
async fn a_changed_value_for_the_browser_waits_for_the_next_build(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (mut site, mut releases) = support::site_with_releases(&team, 2).await?;
    update!(site {
        environment: "VITE_API_URL=old\nVITE_OLD=1\nVITE_GONE=1\nAPP_NAME=Shop",
        setup_status: SetupStatus::Ok,
    })
    .await?;
    let mut newest = releases.pop().or_abort(404)?;
    let mut before = releases.pop().or_abort(404)?;
    update!(before {
        created_at: Timestamp::now().minus(2.hours())
    })
    .await?;
    let site = support::is_live(&site, &before).await?;
    assert_eq!(waiting(&app, &owner, &site).await?, json!([]));

    for change in [
        json!({"key": "VITE_API_URL", "value": "value-of-nobody"}),
        json!({"key": "PAYMENT_SECRET", "value": "value-of-nobody"}),
        json!({"key": "VITE_GONE", "remove": true}),
        // The same value again is no change.
        json!({"key": "VITE_OLD", "value": "1"}),
        // It came and went, and no build saw it.
        json!({"key": "VITE_SHORT", "value": "value-of-nobody"}),
        json!({"key": "VITE_SHORT", "remove": true}),
    ] {
        app.post(format!("/sites/{}/environment", site.public_id))
            .signed_in_as(&owner)
            .json(change)
            .await
            .assert_redirect();
    }
    assert_eq!(
        waiting(&app, &owner, &site).await?,
        json!(["VITE_API_URL", "VITE_GONE"])
    );

    let (mut viewer, _) = support::member(TeamRole::Viewer).await?;
    viewer
        .teams()
        .attach((team.id, joined!(Membership { role: TeamRole::Viewer })))
        .await?;
    update!(viewer {
        current_team_id: team.id
    })
    .await?;
    assert_eq!(waiting(&app, &viewer, &site).await?, json!([]));

    // A build from after the change has it, and the one from before still does not.
    update!(newest {
        created_at: Timestamp::now().plus(1.minutes())
    })
    .await?;
    let site = support::is_live(&site, &newest).await?;
    assert_eq!(waiting(&app, &owner, &site).await?, json!([]));
    let mut site = support::is_live(&site, &before).await?;
    assert_eq!(
        waiting(&app, &owner, &site).await?,
        json!(["VITE_API_URL", "VITE_GONE"])
    );

    // Nothing was built yet, so nothing is old.
    update!(site {
        current_release_id: None
    })
    .await?;
    assert_eq!(waiting(&app, &owner, &site).await?, json!([]));
    Ok(())
}

/// A site that has been live for an hour, with one key for the browser.
async fn live(team: &app::models::Team) -> laravel::Result<Site> {
    let (mut site, mut releases) = support::site_with_releases(team, 1).await?;
    update!(site {
        environment: "VITE_API_URL=old\nAPP_NAME=Shop",
        setup_status: SetupStatus::Ok,
    })
    .await?;
    let mut release = releases.pop().or_abort(404)?;
    update!(release {
        created_at: Timestamp::now().minus(1.hours())
    })
    .await?;
    support::is_live(&site, &release).await
}

async fn set(app: &Application, user: &User, site: &Site, key: &str) {
    app.post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(user)
        .json(json!({"key": key, "value": "value-of-nobody"}))
        .await
        .assert_redirect();
}

/// Nothing in this name says that it is private. Only the person who added it knew.
#[laravel::test]
async fn a_removed_key_is_still_known_as_a_secret(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut site = live(&team).await?;
    update!(site {
        environment: "VITE_CODE=value-of-nobody\nVITE_NAME=value-of-nobody\nVITE_API_URL=old",
        environment_config_keys: vec!["VITE_NAME".to_owned(), "VITE_API_URL".to_owned()],
    })
    .await?;
    let post = async |change: Value| {
        app.post(format!("/sites/{}/environment", site.public_id))
            .signed_in_as(&owner)
            .json(change)
            .await
            .assert_redirect();
    };
    post(json!({"key": "VITE_CODE", "remove": true})).await;
    post(json!({"key": "VITE_NAME", "remove": true})).await;
    set(&app, &owner, &site, "VITE_API_URL").await;
    let removed = json!([
        {"key": "VITE_API_URL", "type": "config"},
        {"key": "VITE_CODE", "type": "secret"},
        {"key": "VITE_NAME", "type": "config"},
    ]);
    assert_eq!(with_types(&app, &owner, &site).await?, removed);
    let entries = AuditLog::query().filter(AuditLog::team_id.eq(team.id)).get().await?;
    let entries = json!(entries.iter().map(|entry| &entry.meta).collect::<Vec<_>>());
    assert!(!entries.to_string().contains("value-of-nobody"), "{entries}");

    // It came back and went again as Config. The live JavaScript still has the first one.
    post(json!({"key": "VITE_CODE", "value": "other", "type": "config"})).await;
    post(json!({"key": "VITE_CODE", "remove": true})).await;
    assert_eq!(with_types(&app, &owner, &site).await?, removed);
    Ok(())
}

/// A server takes the JavaScript as it is in the repository.
#[laravel::test]
async fn the_same_commit_from_the_server_has_the_same_javascript(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team).await?;
    let mut first = Release::find_or_fail(site.current_release_id.or_abort(404)?).await?;
    update!(first {
        built_here: true,
        build_id: Some(1_u64)
    })
    .await?;
    set(&app, &owner, &site, "VITE_API_URL").await;
    for (number, sha, waits) in [
        (2_u64, first.sha.clone(), json!(["VITE_API_URL"])),
        (3, "f".repeat(40), json!([])),
    ] {
        let again = create!(Release {
            site: &site,
            sha: &sha,
            build_id: Some(number),
            built_here: true,
            message: "Again",
            path: format!("{}/releases/{number}", site.base_dir()),
        })
        .await?;
        let site = support::is_live(&site, &again).await?;
        assert_eq!(waiting(&app, &owner, &site).await?, waits, "{number}");
    }
    Ok(())
}

/// After a deploy that was cut off, the release from before can still serve.
#[laravel::test]
async fn an_unknown_live_release_keeps_the_notice(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team).await?;
    let before = Release::find_or_fail(site.current_release_id.or_abort(404)?).await?;
    support::deployed(&site, &before, DeploymentStatus::Succeeded).await?;
    set(&app, &owner, &site, "VITE_API_URL").await;
    let next = Release::factory().for_(Release::site, &site).create().await?;
    let mut cut = support::deployed(&site, &next, DeploymentStatus::Failed).await?;
    update!(cut {
        previous_release_id: Some(before.id)
    })
    .await?;
    let mut site = Site::find_or_fail(site.id).await?;
    update!(site {
        status: SiteStatus::Down,
        current_release_id: None
    })
    .await?;
    assert!(site.release_unknown());
    assert_eq!(waiting(&app, &owner, &site).await?, json!(["VITE_API_URL"]));

    // Another try was cut off too, and it did not know what was live before.
    let last = Release::factory().for_(Release::site, &site).create().await?;
    support::deployed(&site, &last, DeploymentStatus::Failed).await?;
    assert_eq!(waiting(&app, &owner, &site).await?, json!(["VITE_API_URL"]));

    // The server said that the new one is live.
    let site = support::is_live(&site, &last).await?;
    assert_eq!(waiting(&app, &owner, &site).await?, json!([]));
    Ok(())
}

#[laravel::test]
async fn many_changes_of_one_key_do_not_push_out_another(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team).await?;
    set(&app, &owner, &site, "VITE_STRIPE_SECRET").await;
    for _ in 0..301 {
        let meta = json!({"site_id": site.id, "key": "VITE_API_URL", "kinds": {"VITE_API_URL": "changed"}});
        AuditLog::for_team(&owner, team.id, "env.update", &site.domain, "queued", Some(meta)).await?;
    }
    assert_eq!(
        waiting(&app, &owner, &site).await?,
        json!(["VITE_API_URL", "VITE_STRIPE_SECRET"])
    );
    Ok(())
}

#[laravel::test]
async fn a_change_of_another_site_with_a_former_domain_is_not_ours(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (mut shop, mut other) = (live(&team).await?, live(&team).await?);
    let former = shop.domain.clone();
    update!(shop {
        domain: "store.example.com"
    })
    .await?;
    let mut moved = create!(SiteDomainChange {
        site: &shop,
        from_domain: &former,
        to_domain: "store.example.com",
        old_role: DomainRole::Redirect,
        new_role: DomainRole::Serve,
    })
    .await?;
    update!(moved {
        state: DomainChangeState::Done
    })
    .await?;
    update!(other { domain: &former }).await?;

    set(&app, &owner, &other, "VITE_CHECKOUT_URL").await;
    assert_eq!(waiting(&app, &owner, &other).await?, json!(["VITE_CHECKOUT_URL"]));
    assert_eq!(waiting(&app, &owner, &shop).await?, json!([]));

    // An entry from before Sokmo wrote the site into it still counts by the name.
    AuditLog::for_team(
        &owner,
        team.id,
        "env.update",
        &former,
        "queued",
        Some(json!({"key": "VITE_API_URL", "kinds": {"VITE_API_URL": "changed"}})),
    )
    .await?;
    assert_eq!(waiting(&app, &owner, &shop).await?, json!(["VITE_API_URL"]));
    Ok(())
}

#[laravel::test]
async fn many_other_entries_do_not_hide_a_change(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team).await?;
    set(&app, &owner, &site, "VITE_API_URL").await;
    // Each time a person changes another key or restarts, and the worker writes its result.
    for at in 0..310 {
        let (actor_type, meta) = match at % 3 {
            0 => (
                ActorType::Sokmo,
                json!({"keys": ["APP_NAME"], "key": "APP_NAME", "restarted": true}),
            ),
            1 => (
                ActorType::User,
                json!({"keys": ["VITE_API_URL"], "key": "VITE_API_URL", "restart": true}),
            ),
            _ => (
                ActorType::User,
                json!({"key": "APP_NAME", "kinds": {"APP_NAME": "changed"}}),
            ),
        };
        create!(AuditLog {
            team_id: team.id,
            actor_type,
            actor_name: "Somebody",
            action: "env.update",
            target: &site.domain,
            result: "succeeded",
            meta,
        })
        .await?;
    }
    assert_eq!(waiting(&app, &owner, &site).await?, json!(["VITE_API_URL"]));
    Ok(())
}

#[laravel::test]
async fn the_page_can_ask_for_the_notice_alone(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team).await?;
    set(&app, &owner, &site, "VITE_API_URL").await;
    let response = app
        .get(format!("/sites/{}/environment", site.public_id))
        .acting_as(&owner)
        .await;
    let page = response.assert_ok().assert_inertia();
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = asked.clone();
    db::listen(move |query| {
        if ["audit_logs", "releases", "site_domain_changes"]
            .iter()
            .any(|table| query.sql.contains(table))
        {
            counted.fetch_add(1, Ordering::SeqCst);
        }
    });
    page.reload_only(&["env_next_build"])
        .await
        .has("env_next_build")
        .missing("env_keys")
        .missing("site");
    assert_eq!(asked.swap(0, Ordering::SeqCst), 3);
    // What the page asks every three seconds while something runs has nothing of it.
    page.reload_only(&["env_keys"]).await.missing("env_next_build");
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    Ok(())
}

/// The release that Sokmo makes now of a run on GitHub that began at this time.
async fn fetched(
    app: &Application,
    site: &Site,
    began: Option<Timestamp>,
    uploaded: Option<Timestamp>,
) -> laravel::Result<Release> {
    // The changed values arrived on the server. A deploy waits for that.
    let mut site = Site::find_or_fail(site.id).await?;
    update!(site {
        environment_pending_at: None::<Timestamp>
    })
    .await?;
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let http = Arc::new(FakeHttpClient::new());
    support::github_branch(&http, "main", sha);
    support::github_runs(&http, &[], &[]);
    support::github_build(&http, 555, sha);
    let mut files: Value = serde_json::from_str(&support::artifacts_json(sha))?;
    files["artifacts"][0]["created_at"] = json!(uploaded.map(|at| at.to_string()));
    http.always("/runs/555/artifacts", 200, files.to_string());
    app.swap(GitHub::fake(http));
    let run = DeployWorkflowRun {
        site: site.clone(),
        sha: sha.to_owned(),
        run_id: 555,
        run_attempt: Some(1),
        started_at: began,
        received_at: None,
        installation_id: 77,
        message: "Build on main".to_owned(),
        branch: Some("main".to_owned()),
        found: None,
    };
    app.job(run).await.assert_succeeded();
    update!(Deployment::query().filter(Deployment::site_id.eq(site.id)) {
        status: DeploymentStatus::Succeeded,
        finished_at: laravel::now(),
    })
    .await?;
    site.releases()
        .filter(Release::github_run_id.eq(555_u64))
        .first_or_fail()
        .await
}

#[laravel::test]
async fn a_build_from_before_the_change_does_not_end_the_notice(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    support::github_app(&team).await?;
    let site = live(&team).await?;
    set(&app, &owner, &site, "VITE_API_URL").await;
    let changed = Timestamp::now();

    // GitHub had it ready, and its message came late.
    let began = changed.minus(10.minutes());
    let mut release = fetched(&app, &site, Some(began), Some(changed.plus(1.minutes()))).await?;
    assert_eq!(release.built_at.map(Timestamp::as_second), Some(began.as_second()));
    assert!(release.created_at >= changed, "the order of rollbacks stays as it was");
    let site = support::is_live(&site, &release).await?;
    assert_eq!(waiting(&app, &owner, &site).await?, json!(["VITE_API_URL"]));

    update!(release {
        built_at: Some(changed.plus(1.minutes()))
    })
    .await?;
    assert_eq!(waiting(&app, &owner, &site).await?, json!([]));
    Ok(())
}

#[laravel::test]
async fn a_release_without_the_time_of_its_build_counts_from_when_sokmo_made_it(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    support::github_app(&team).await?;
    let site = live(&team).await?;
    set(&app, &owner, &site, "VITE_API_URL").await;
    assert_eq!(waiting(&app, &owner, &site).await?, json!(["VITE_API_URL"]));

    let release = fetched(&app, &site, None, None).await?;
    assert_eq!(release.built_at, None);
    let site = support::is_live(&site, &release).await?;
    assert_eq!(waiting(&app, &owner, &site).await?, json!([]));

    // A change after it waits again.
    set(&app, &owner, &site, "VITE_MAPS_ID").await;
    assert_eq!(waiting(&app, &owner, &site).await?, json!(["VITE_MAPS_ID"]));
    Ok(())
}

#[laravel::test]
async fn the_time_of_the_artifact_counts_when_the_start_of_the_run_is_missing(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    support::github_app(&team).await?;
    let site = live(&team).await?;
    set(&app, &owner, &site, "VITE_API_URL").await;
    let uploaded = Timestamp::now().minus(5.minutes());

    let release = fetched(&app, &site, None, Some(uploaded)).await?;
    assert_eq!(release.built_at.map(Timestamp::as_second), Some(uploaded.as_second()));
    let site = support::is_live(&site, &release).await?;
    assert_eq!(waiting(&app, &owner, &site).await?, json!(["VITE_API_URL"]));
    Ok(())
}
