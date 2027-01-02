//! What the page of a deploy says was new in it, and what the rollback dialog says goes away and stays.

use crate::support;

use std::sync::Arc;

use app::actions::deployments::{self, Actor};
use app::actions::environments::{self, UpdateEnvironment};
use app::jobs::NoteDeployChanges;
use app::models::{
    ActorType, AuditLog, CommitSource, Deployment, DeploymentChange, DeploymentStatus, DeploymentStep, GitHubApp,
    Membership, PhpChangeState, Release, SetupStatus, Site, SitePhpChange, StepStatus, Team, TeamRole, Trigger, User,
};
use app::services::github::GitHub;
use laravel::model::{create, joined, update};
use laravel::testing::prelude::*;
use laravel::time::{Dates, Timestamp, ToSpan};
use laravel::{db, queue};
use serde_json::{Value, json};
use sokmo_github::FakeHttpClient;

const TOKEN: &str = r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#;

struct Shop {
    owner: User,
    team: Team,
    site: Site,
    releases: Vec<Release>,
    http: Arc<FakeHttpClient>,
}

impl Shop {
    async fn new(app: &Application) -> laravel::Result<Self> {
        let (owner, team) = support::owner().await?;
        support::github_app(&team).await?;
        let (mut site, releases) = support::site_with_releases(&team, 3).await?;
        update!(site {
            repository: "acme/shop"
        })
        .await?;
        let http = Arc::new(FakeHttpClient::new());
        app.swap(GitHub::fake(http.clone()));
        Ok(Self {
            owner,
            team,
            site,
            releases,
            http,
        })
    }

    /// A deploy that ended so many minutes ago. `before` and `release` count from the oldest release.
    async fn deployed(
        &self,
        before: Option<usize>,
        release: usize,
        minutes: i64,
        first_step: &str,
        migrated: &str,
    ) -> laravel::Result<Deployment> {
        let ended = ago(minutes);
        let deployment = create!(Deployment {
            team_id: self.team.id,
            site_id: self.site.id,
            release_id: self.releases[release].id,
            previous_release_id: before.map(|at| self.releases[at].id),
            trigger: Trigger::Push,
            actor: "Sam",
            status: DeploymentStatus::Succeeded,
            started_at: ended.minus(7.seconds()),
            finished_at: ended,
        })
        .await?;
        for (position, key, output) in [(1, first_step, ""), (2, "migrate", migrated)] {
            create!(DeploymentStep {
                deployment_id: deployment.id,
                position,
                key,
                label: key,
                command: "",
                status: StepStatus::Ok,
                output,
                duration_ms: 900,
            })
            .await?;
        }
        Ok(deployment)
    }

    async fn note(&self, app: &Application, deployment: &Deployment) {
        app.job(NoteDeployChanges {
            deployment_id: deployment.id,
        })
        .await
        .assert_succeeded();
    }

    async fn changes(&self, app: &Application, deployment: &Deployment) -> Value {
        let page = app
            .get(format!("/deployments/{}", deployment.public_id))
            .acting_as(&self.owner)
            .await;
        page.assert_ok().assert_inertia().page().props["changes"].clone()
    }

    async fn wrote(
        &self,
        (actor_type, actor_name): (ActorType, &str),
        (action, result): (&str, &str),
        minutes: i64,
        meta: Value,
    ) -> laravel::Result<()> {
        create!(AuditLog {
            team_id: self.team.id,
            actor_type,
            actor_name,
            action,
            target: self.site.domain.clone(),
            result,
            meta,
            created_at: ago(minutes),
        })
        .await?;
        Ok(())
    }

    /// A person sets keys, and the job of Sokmo says how it went.
    async fn set(&self, who: &str, minutes: i64, kinds: Value, result: &str) -> laravel::Result<()> {
        let names: Vec<String> = kinds
            .as_object()
            .map(|kinds| kinds.keys().cloned().collect())
            .unwrap_or_default();
        let meta = json!({ "key": names.join(", "), "kinds": kinds });
        self.wrote((ActorType::User, who), ("env.update", "queued"), minutes, meta)
            .await?;
        let meta = json!({ "keys": names, "restarted": result == "succeeded" });
        self.wrote((ActorType::Sokmo, "Sokmo"), ("env.update", result), minutes, meta)
            .await
    }
}

fn ago(minutes: i64) -> Timestamp {
    laravel::now().timestamp().minus(minutes.minutes())
}

fn commit(sha: &str, message: &str, author: &str) -> Value {
    json!({
        "sha": format!("{sha}{}", "0".repeat(40 - sha.len())),
        "commit": { "message": message, "author": { "name": author, "email": "someone@example.com" } },
        "author": { "login": "someone" },
    })
}

fn compared(status: &str, commits: &[Value], total: usize) -> String {
    json!({
        "status": status,
        "total_commits": total,
        "commits": commits,
        "files": [{ "filename": "app/Card.php", "patch": "secret line" }, { "filename": "tests/CardTest.php" }],
    })
    .to_string()
}

#[laravel::test]
async fn a_deploy_says_what_came_with_it(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(&app).await?;
    shop.deployed(None, 0, 4000, "download", "").await?;
    let output = "Migrating `2026_12_20_101500_create_gift_cards`...\n1 migration ran.\n";
    let deploy = shop.deployed(Some(0), 2, 47, "download", output).await?;
    shop.set("Sam", 60, json!({ "GIFT_CARD_KEY": "new" }), "succeeded")
        .await?;
    shop.set("Jo", 50, json!({ "MAIL_FROM_NAME": "changed" }), "succeeded")
        .await?;
    // It never reached the app, it was before the last release, and it is after this deploy.
    shop.set("Jo", 49, json!({ "LOST_KEY": "new" }), "failed").await?;
    shop.set("Jo", 4100, json!({ "OLD_KEY": "new" }), "succeeded").await?;
    shop.set("Jo", 5, json!({ "LATER_KEY": "new" }), "succeeded").await?;
    create!(SitePhpChange {
        site_id: shop.site.id,
        actor: "Jo",
        from_version: "8.4",
        to_version: "8.5",
        state: PhpChangeState::Done,
        finished_at: ago(55),
    })
    .await?;
    let long = format!("Ship gift cards {}\n\nMore about it.", "x".repeat(400));
    let commits = [
        commit("91d4e05", "Check the <b>balance</b>\u{202E}", "Jo"),
        commit("8c1f2ab", &long, "Sam"),
    ];
    shop.http
        .respond(201, TOKEN)
        .respond(200, compared("ahead", &commits, 2));

    shop.note(&app, &deploy).await;
    let sent = shop.http.requests();
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[1].url,
        format!(
            "https://api.github.com/repos/acme/shop/compare/{}...{}",
            shop.releases[0].sha, shop.releases[2].sha
        )
    );
    let asked = String::from_utf8(sent[0].body.clone().unwrap_or_default()).unwrap();
    assert!(
        asked.contains(r#""contents":"read""#) && asked.contains(r#""shop""#),
        "{asked}"
    );

    let said = shop.changes(&app, &deploy).await;
    assert_eq!(said["source"], "listed");
    assert_eq!(said["total"], 2);
    // The newest is first. A name of an address or a line of code is never kept.
    assert_eq!(said["commits"][0]["sha"], "8c1f2ab");
    assert_eq!(said["commits"][0]["title"].as_str().unwrap().chars().count(), 160);
    assert_eq!(
        said["commits"][1],
        json!({"sha": "91d4e05", "title": "Check the <b>balance</b>", "author": "Jo"})
    );
    assert!(!said.to_string().contains("secret line") && !said.to_string().contains("someone@"));
    assert_eq!(said["files"]["total"], 2);
    assert_eq!(
        said["migrations"]["names"],
        json!(["2026_12_20_101500_create_gift_cards"])
    );
    let keys: Vec<_> = said["keys"].as_array().unwrap().iter().collect();
    assert_eq!(keys.len(), 2, "{keys:?}");
    assert_eq!(
        (&keys[0]["name"], &keys[0]["what"], &keys[0]["by"]),
        (&json!("MAIL_FROM_NAME"), &json!("changed"), &json!("Jo"))
    );
    assert_eq!(
        (&keys[1]["name"], &keys[1]["what"], &keys[1]["by"]),
        (&json!("GIFT_CARD_KEY"), &json!("new"), &json!("Sam"))
    );
    assert_eq!(said["php"][0]["what"], "PHP 8.4 to 8.5");
    assert_eq!(said["before"]["sha"], shop.releases[0].short_sha());
    assert_eq!(said["before"]["live_ms"].as_i64().unwrap() / 60_000, 4000 - 47);
    assert_eq!(said["live"], true);

    // GitHub is asked once, by the job and never by the page.
    shop.note(&app, &deploy).await;
    assert_eq!(shop.http.requests().len(), 2);
    Ok(())
}

#[laravel::test]
async fn a_list_that_is_not_there_says_why(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(&app).await?;
    let first = shop.deployed(None, 0, 4000, "download", "").await?;
    shop.note(&app, &first).await;
    assert_eq!(shop.changes(&app, &first).await["source"], "first");

    let rollback = shop.deployed(Some(1), 0, 3000, "switch", "").await?;
    shop.note(&app, &rollback).await;
    assert_eq!(shop.changes(&app, &rollback).await["source"], "rollback");

    let again = shop.deployed(Some(0), 0, 2900, "download", "").await?;
    shop.note(&app, &again).await;
    assert_eq!(shop.changes(&app, &again).await["source"], "same");
    assert!(shop.http.requests().is_empty());

    for (status, said) in [("diverged", "rewritten"), ("behind", "older"), ("identical", "same")] {
        let deploy = shop.deployed(Some(0), 1, 2000, "download", "").await?;
        shop.http
            .respond(201, TOKEN)
            .respond(200, compared(status, &[commit("91d4e05", "Old", "Jo")], 1));
        shop.note(&app, &deploy).await;
        let changes = shop.changes(&app, &deploy).await;
        assert_eq!(changes["source"], said);
        assert_eq!(changes["commits"], json!([]), "a list that would mislead");
    }

    let gone = shop.deployed(Some(0), 1, 1000, "download", "").await?;
    shop.http.respond(201, TOKEN).respond(404, r#"{"message":"Not Found"}"#);
    shop.note(&app, &gone).await;
    assert_eq!(shop.changes(&app, &gone).await["source"], "not_found");

    for _ in 0..2 {
        let deploy = shop.deployed(Some(0), 1, 900, "download", "").await?;
        shop.http.fail("connection refused");
        shop.note(&app, &deploy).await;
        assert_eq!(shop.changes(&app, &deploy).await["source"], "missing");
    }

    GitHubApp::query()
        .filter(GitHubApp::team_id.eq(shop.team.id))
        .delete()
        .await?;
    let asked = shop.http.requests().len();
    let other = shop.deployed(Some(0), 1, 800, "download", "").await?;
    shop.note(&app, &other).await;
    let changes = shop.changes(&app, &other).await;
    assert_eq!(changes["source"], "not_github");
    assert!(changes["compare_url"].is_null());
    assert_eq!(shop.http.requests().len(), asked);

    // The job has not run yet, and for an old deploy it never did.
    let fresh = shop.deployed(Some(0), 1, 0, "download", "").await?;
    assert_eq!(shop.changes(&app, &fresh).await["source"], "pending");
    let old = shop.deployed(Some(0), 1, 700, "download", "").await?;
    assert_eq!(shop.changes(&app, &old).await["source"], "unknown");
    Ok(())
}

#[laravel::test]
async fn a_very_long_list_keeps_the_newest_250(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(&app).await?;
    let deploy = shop.deployed(Some(0), 2, 5, "download", "").await?;
    let commits: Vec<Value> = (0..250)
        .map(|n| commit(&format!("{n:07x}"), &format!("Change {n}"), "Sam"))
        .collect();
    shop.http
        .respond(201, TOKEN)
        .respond(200, compared("ahead", &commits, 2047));
    shop.note(&app, &deploy).await;
    let said = shop.changes(&app, &deploy).await;
    assert_eq!(said["total"], 2047);
    assert_eq!(said["commits"].as_array().map(Vec::len), Some(250));
    assert_eq!(said["commits"][0]["title"], "Change 249");
    assert!(
        said["compare_url"]
            .as_str()
            .unwrap()
            .starts_with("https://github.com/acme/shop/compare/")
    );
    Ok(())
}

#[laravel::test]
async fn deploy_wait_only_counts_work_on_its_server_while_queued(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let (user, team) = support::owner().await?;
    let (mut other, releases) = support::site_with_releases(&team, 1).await?;
    support::deployed(&other, &releases[0], DeploymentStatus::Running).await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    let mut deploy = support::deployed(&site, &releases[0], DeploymentStatus::Queued).await?;
    let url = format!("/deployments/{}", deploy.public_id);
    let page = || crate::server_builds::props(&app, &user, &url);
    assert!(page().await["deployment"]["wait"].is_null());
    app.travel(61.seconds());
    assert_eq!(page().await["deployment"]["wait"], "no_sign");
    app.tick("sokmo-worker").await?;
    assert_eq!(page().await["deployment"]["wait"], "queue");
    update!(other {
        server_id: site.server_id
    })
    .await?;
    assert_eq!(page().await["deployment"]["wait"], "server");
    // The worker leaves it for the panel that knows the setup, so it does not wait for its turn.
    let setup = async |state: &str| {
        let id = site.id.cast_signed();
        laravel::db::query!("UPDATE sites SET setup_status = {state} WHERE id = {id}")
            .update()
            .await
    };
    setup("dreaming").await?;
    assert_eq!(page().await["deployment"]["wait"], "unknown");
    setup("ok").await?;
    update!(deploy {
        status: DeploymentStatus::Running
    })
    .await?;
    assert!(page().await["deployment"]["wait"].is_null());
    Ok(())
}

#[laravel::test]
async fn deploy_wait_starts_after_the_server_build(app: Application) -> laravel::Result<()> {
    use crate::server_builds::{FIRST, queued, shop, team};
    use app::models::BuildState;

    app.freeze_time();
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut build = queued(&shop(&team).await?, FIRST).await?;
    let deploy = Deployment::find_or_fail(build.deployment_id).await?;
    let url = format!("/deployments/{}", deploy.public_id);
    let page = || crate::server_builds::props(&app, &user, &url);
    app.travel(10.minutes());
    assert!(page().await["deployment"]["wait"].is_null());
    update!(build {
        state: BuildState::Built,
        finished_at: Some(laravel::now().timestamp()),
    })
    .await?;
    assert!(page().await["deployment"]["wait"].is_null());
    app.travel(61.seconds());
    assert_eq!(page().await["deployment"]["wait"], "no_sign");
    Ok(())
}

#[laravel::test]
async fn only_a_deploy_that_went_live_has_changes(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(&app).await?;
    let mut deploy = shop.deployed(Some(0), 2, 5, "download", "").await?;
    for status in [
        DeploymentStatus::Queued,
        DeploymentStatus::Running,
        DeploymentStatus::Failed,
        DeploymentStatus::RolledBack,
    ] {
        update!(deploy { status }).await?;
        shop.note(&app, &deploy).await;
        assert!(shop.changes(&app, &deploy).await.is_null());
    }
    assert!(!DeploymentChange::query().exists().await?);
    assert!(shop.http.requests().is_empty());
    Ok(())
}

#[laravel::test]
async fn a_deploy_that_was_replaced_says_by_which(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(&app).await?;
    let old = shop.deployed(Some(0), 1, 500, "download", "").await?;
    let new = shop.deployed(Some(1), 2, 100, "download", "").await?;
    let said = shop.changes(&app, &old).await;
    assert_eq!(said["live"], false);
    assert_eq!(said["next"]["id"], json!(new.public_id));
    assert_eq!(said["next"]["sha"], shop.releases[2].short_sha());
    assert_eq!(said["live_until"], json!(new.finished_at));

    let switched = new.finished_at.unwrap().minus(5.seconds());
    create!(DeploymentStep {
        deployment_id: new.id,
        position: 3,
        key: "restart",
        label: "Restart",
        command: "",
        status: StepStatus::Ok,
        finished_at: switched,
    })
    .await?;
    let said = shop.changes(&app, &old).await;
    assert_eq!(said["live_until"], json!(switched));
    let next = shop.changes(&app, &new).await;
    assert_eq!(next["live_from"], said["live_until"]);
    assert_eq!(
        next["before"]["live_ms"],
        json!(switched.duration_since(old.finished_at.unwrap()).as_millis())
    );
    Ok(())
}

/// Its status is "failed", and still its commits are live and go away with it.
#[laravel::test]
async fn a_version_that_only_visitors_did_not_reach_went_live_too(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(&app).await?;
    let old = shop.deployed(None, 1, 500, "download", "").await?;
    let mut new = shop.deployed(Some(1), 2, 100, "download", "").await?;
    update!(new {
        status: DeploymentStatus::Failed,
        cause: Some("domain"),
    })
    .await?;
    shop.http.respond(201, TOKEN).respond(
        200,
        compared("ahead", &[commit("8c1f2ab", "Ship gift cards", "Sam")], 1),
    );
    shop.note(&app, &new).await;
    let said = shop.changes(&app, &new).await;
    assert_eq!((&said["live"], &said["next"]), (&json!(true), &Value::Null), "{said}");
    let replaced = shop.changes(&app, &old).await;
    assert_eq!(replaced["next"]["id"], json!(new.public_id));
    let url = format!("/sites/{}/rollback", shop.site.public_id);
    let back: Value = app.get(&url).acting_as(&shop.owner).await.assert_ok().json();
    assert_eq!(back["titles"], json!(["Ship gift cards"]), "{back}");
    Ok(())
}

#[laravel::test]
async fn the_rollback_dialog_says_what_goes_and_what_stays(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(&app).await?;
    let good = shop.deployed(None, 1, 500, "download", "Migrating `one`...\n1 migration ran.\n");
    good.await?;
    let deploy = shop
        .deployed(Some(1), 2, 100, "download", "Migrating `two`...\n1 migration ran.\n")
        .await?;
    // A failed try changed the database too.
    let mut failed = shop
        .deployed(
            Some(2),
            2,
            50,
            "download",
            "Migrating `three`...\nMigrating `four`...\nerror\n",
        )
        .await?;
    update!(failed {
        status: DeploymentStatus::Failed
    })
    .await?;
    update!(DeploymentStep::query()
        .filter(DeploymentStep::deployment_id.eq(failed.id) & DeploymentStep::key.eq("migrate")) {
        status: StepStatus::Failed,
    })
    .await?;
    shop.set("Sam", 20, json!({ "GIFT_CARD_KEY": "new" }), "succeeded")
        .await?;
    shop.http.respond(201, TOKEN).respond(
        200,
        compared("ahead", &[commit("8c1f2ab", "Ship gift cards", "Sam")], 1),
    );
    shop.note(&app, &deploy).await;

    let url = format!("/sites/{}/rollback", shop.site.public_id);
    let said: Value = app.get(&url).acting_as(&shop.owner).await.assert_ok().json();
    assert_eq!(said["commits"], 1);
    assert_eq!(said["titles"], json!(["Ship gift cards"]));
    assert_eq!(said["migrations"], json!({"names": ["three", "two"], "count": 2}));
    assert_eq!(said["keys"], json!(["GIFT_CARD_KEY"]));

    // Without the whole list it names no number.
    update!(DeploymentChange::query()
        .filter(DeploymentChange::deployment_id.eq(deploy.id)) {
        source: CommitSource::Missing,
    })
    .await?;
    let said: Value = app.get(&url).acting_as(&shop.owner).await.assert_ok().json();
    assert!(said["commits"].is_null());

    let (stranger, _) = support::owner().await?;
    app.get(&url).acting_as(&stranger).await.assert_not_found();
    let mut viewer = User::factory().create().await?;
    let role = TeamRole::Viewer;
    viewer
        .teams()
        .attach((&shop.team, joined!(Membership { role })))
        .await?;
    update!(viewer {
        current_team_id: shop.team.id
    })
    .await?;
    app.get(&url).acting_as(&viewer).await.assert_forbidden();
    Ok(())
}

#[laravel::test]
async fn the_diary_keeps_whether_a_key_was_new_and_no_value(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        environment: "MAIL_FROM_NAME=Shop",
        setup_status: SetupStatus::Ok,
    })
    .await?;
    let input = |key: &str| UpdateEnvironment {
        key: key.to_owned(),
        value: Some("value-of-nobody".to_owned()),
        kind: None,
        remove: false,
        restart: false,
        replace_app_key: None,
        written: None,
    };
    Box::pin(environments::save(
        &owner,
        &site,
        &[input("MAIL_FROM_NAME"), input("GIFT_CARD_KEY")],
    ))
    .await?;
    let entry = AuditLog::first_where(AuditLog::action.eq("env.update"))
        .await?
        .or_abort(404)?;
    let meta = entry.meta.unwrap_or_default();
    assert_eq!(
        meta["kinds"],
        json!({"GIFT_CARD_KEY": "new", "MAIL_FROM_NAME": "changed"})
    );
    assert!(!meta.to_string().contains("value-of-nobody"));
    Ok(())
}

#[laravel::test]
async fn the_checks_before_and_after_stand_beside_each_other(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(&app).await?;
    shop.deployed(None, 0, 60 * 24 * 9, "download", "").await?;
    let deploy = shop.deployed(Some(0), 2, 60 * 30, "download", "").await?;
    let site_id = i64::try_from(shop.site.id)?;
    let changed = deploy.finished_at.or_abort(404)?;
    db::query!(
        "INSERT INTO site_answer_hours (site_id, hour, checks, times)
         SELECT {site_id}, hour, 60, array_fill(CASE WHEN hour < {changed} THEN 100 ELSE 104 END::smallint, ARRAY[60])
         FROM generate_series(date_trunc('hour', now() - interval '4 days'), now(), interval '1 hour') hour"
    )
    .statement()
    .await?;
    let health = shop.changes(&app, &deploy).await["health"].clone();
    assert_eq!(health["verdict"], "same");
    assert_eq!(
        health["before"],
        json!({"minutes": 1440, "checks": 1440, "failed": 0, "ms": 100})
    );
    assert_eq!(
        health["now"],
        json!({"minutes": 1440, "checks": 1440, "failed": 0, "ms": 104})
    );
    Ok(())
}

#[allow(dead_code)]
#[path = "../../database/migrations/2026_12_27_000673_know_when_a_deploy_repeated_the_live_release.rs"]
mod repeated;

async fn noted(deployment: &Deployment) -> laravel::Result<CommitSource> {
    let noted = DeploymentChange::first_where(DeploymentChange::deployment_id.eq(deployment.id)).await?;
    Ok(noted.unwrap().source)
}

#[laravel::test]
async fn the_live_release_deployed_again_is_not_a_first_deploy(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = Shop::new(&app).await?;
    let mut never_live = shop.deployed(None, 0, 5000, "download", "").await?;
    update!(never_live {
        status: DeploymentStatus::Failed
    })
    .await?;
    let first = shop.deployed(None, 0, 4000, "download", "").await?;
    shop.note(&app, &first).await;
    let changes = shop.changes(&app, &first).await;
    assert_eq!(
        (&changes["source"], &changes["before"]),
        (&json!("first"), &Value::Null)
    );
    assert_eq!(changes["nothing_before"], true);

    let site = &mut shop.site;
    update!(site {
        current_release: &shop.releases[0]
    })
    .await?;
    let owner = Actor::User(&shop.owner);
    let mut again = deployments::deploy(&shop.site, &shop.releases[0], Trigger::Manual, owner).await?;
    assert_eq!((again.was_live, again.previous_release_id), (true, None));
    let ended = ago(3000);
    update!(again {
        status: DeploymentStatus::Succeeded,
        started_at: ended,
        finished_at: ended
    })
    .await?;
    shop.note(&app, &again).await;
    assert_eq!(noted(&again).await?, CommitSource::Same);
    let changes = shop.changes(&app, &again).await;
    assert_eq!(changes["source"], "same");
    assert_eq!(changes["before"]["sha"], shop.releases[0].short_sha());
    assert_eq!(changes["before"]["deployment"], json!(first.public_id));
    assert_eq!(changes["before"]["live_ms"].as_i64().unwrap() / 60_000, 1000);
    assert!(changes["compare_url"].is_null());

    // Another one is new, and what was live before it is not known.
    let unsure = shop.deployed(None, 1, 2000, "download", "").await?;
    shop.note(&app, &unsure).await;
    let changes = shop.changes(&app, &unsure).await;
    assert_eq!(
        (&changes["source"], &changes["nothing_before"]),
        (&json!("unsure"), &json!(false))
    );
    assert!(shop.http.requests().is_empty());
    Ok(())
}

#[laravel::test]
async fn repeated_deploys_from_before_are_corrected(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(&app).await?;
    let first = shop.deployed(None, 0, 4000, "download", "").await?;
    let again = shop.deployed(None, 0, 3000, "download", "").await?;
    let next = shop.deployed(Some(0), 1, 2000, "download", "").await?;
    let unknown = shop.deployed(None, 0, 1000, "download", "").await?;
    // The second one was cut off after its switch.
    let mut cut_off = shop.deployed(None, 1, 900, "switch", "").await?;
    update!(cut_off {
        status: DeploymentStatus::Failed
    })
    .await?;
    let after = shop.deployed(None, 0, 800, "download", "").await?;
    // The worker of this one was lost before it told about its switch.
    let mut lost = shop.deployed(None, 1, 700, "download", "").await?;
    update!(lost {
        status: DeploymentStatus::Failed
    })
    .await?;
    update!(lost.steps().filter(DeploymentStep::key.eq("migrate")) {
        status: StepStatus::Failed,
        duration_ms: None::<i32>,
    })
    .await?;
    let after_lost = shop.deployed(None, 0, 600, "download", "").await?;
    for one in [&first, &again, &next, &unknown, &after, &after_lost] {
        shop.note(&app, one).await;
        update!(DeploymentChange::query().filter(DeploymentChange::deployment_id.eq(one.id)) {
            source: CommitSource::First
        })
        .await?;
    }
    db::transaction(async |tx| repeated::backfill(tx).await).await?;
    for (one, was_live) in [
        (&first, false),
        (&again, true),
        (&next, false),
        (&unknown, false),
        (&after, false),
        (&after_lost, false),
    ] {
        assert_eq!(Deployment::find_or_fail(one.id).await?.was_live, was_live);
        assert_eq!(noted(one).await? == CommitSource::Same, was_live);
    }
    assert_eq!(shop.changes(&app, &first).await["source"], "first");
    assert_eq!(shop.changes(&app, &again).await["source"], "same");
    // A worker from before the update can still write down the old answer.
    update!(DeploymentChange::query().filter(DeploymentChange::deployment_id.eq(again.id)) {
        source: CommitSource::First
    })
    .await?;
    assert_eq!(shop.changes(&app, &again).await["source"], "same");
    assert_eq!(shop.changes(&app, &after).await["source"], "unsure");
    Ok(())
}
