//! After an update of the panel went back, a deploy can have names that only the newer panel knows. See "New names in
//! the database" in `docs/architecture.md`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use app::actions::deployments::{self, Actor, SiteBusy};
use app::actions::{recovery, retention, server_builds};
use app::jobs::{BuildSite, RunDeployment};
use app::models::{
    AccessToken, AuditLog, BuildState, Deployment, DeploymentStatus, Project, Server, Site, SiteBuild, Team,
    TokenScope, Trigger,
};
use app::notifications::Delivery;
use app::services::jobs::Next;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use laravel::{db, queue};
use serde_json::Value;
use sokmo_engine::FakeResponse;

use crate::build_settings::call;
use crate::server_builds::{
    FIRST, SECOND, answer, build_of, code, count, deliver, deploy_of, github, now, props, push, queued,
    server_that_builds, shop, team,
};
use crate::support::{self, SignsIn as _};

/// A deploy of the older release, with names that no version has, and its first step too.
async fn from_a_newer_panel(team: &Team) -> laravel::Result<(Site, Deployment)> {
    let (site, releases) = support::site_with_releases(team, 2).await?;
    let deployment = {
        let _queue = queue::fake();
        deployments::deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?
    };
    rename(&deployment).await?;
    let id = deployment.id.cast_signed();
    db::query!("UPDATE deployments SET trigger = 'by_a_star' WHERE id = {id}")
        .update()
        .await?;
    db::query!("UPDATE deployment_steps SET status = 'dreaming' WHERE deployment_id = {id} AND position = 1")
        .update()
        .await?;
    Ok((site, deployment))
}

async fn rename(deployment: &Deployment) -> laravel::Result<()> {
    let id = deployment.id.cast_signed();
    db::query!("UPDATE deployments SET status = 'dreaming' WHERE id = {id}")
        .update()
        .await?;
    Ok(())
}

async fn set_finished(deployment: &Deployment, at: Timestamp) -> laravel::Result<()> {
    let id = deployment.id.cast_signed();
    db::query!("UPDATE deployments SET started_at = {at}, finished_at = {at} WHERE id = {id}")
        .update()
        .await?;
    Ok(())
}

/// What the database has, without the names of this version.
async fn saved(deployment: &Deployment) -> laravel::Result<(String, bool, Vec<String>)> {
    let id = deployment.id.cast_signed();
    let (status, over): (String, bool) =
        db::query!("SELECT status, finished_at IS NOT NULL FROM deployments WHERE id = {id}")
            .select_one_as()
            .await?
            .or_abort(404)?;
    let steps = db::query!("SELECT status FROM deployment_steps WHERE deployment_id = {id} ORDER BY position")
        .select_as::<String>()
        .await?;
    Ok((status, over, steps))
}

fn is_busy<T>(answer: laravel::Result<T>) -> bool {
    answer.is_err_and(|error| error.is::<SiteBusy>())
}

#[laravel::test]
async fn nothing_starts_beside_it_until_it_has_ended(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, deployment) = from_a_newer_panel(&team).await?;
    let release = deployment.release().first_or_fail().await?;
    let remove = async || {
        app.delete(format!("/sites/{}", site.public_id))
            .signed_in_as(&user)
            .form([("confirmation", site.name.as_str()), ("forget", "false")])
            .await
    };

    let push = deployments::deploy(&site, &release, Trigger::Push, Actor::GitHub).await;
    assert!(is_busy(push));
    assert!(is_busy(
        deployments::rollback(&site, &release, Actor::User(&user)).await
    ));
    remove().await.assert_invalid(&["confirmation"]);
    assert_eq!(Deployment::query().count().await?, 1);

    set_finished(&deployment, laravel::now().timestamp()).await?;
    deployments::deploy(&site, &release, Trigger::Push, Actor::GitHub).await?;
    assert_eq!(saved(&deployment).await?.0, "dreaming");
    Ok(())
}

#[laravel::test]
async fn the_panel_never_ends_repeats_or_reports_it(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (_, deployment) = from_a_newer_panel(&team).await?;
    let before = saved(&deployment).await?;
    let queue = queue::fake();
    app.travel_to(laravel::now().plus(48.hours()));
    assert_eq!(recovery::recover_lost_runs().await?.deployments, 0);
    app.job(RunDeployment {
        deployment: Deployment::find_or_fail(deployment.id).await?,
    })
    .await
    .assert_succeeded();
    assert_eq!(saved(&deployment).await?, before);

    // It ended. Only the newer panel knows how, so nobody hears that it failed.
    let told = AuditLog::query().count().await?;
    set_finished(&deployment, laravel::now().minus(1.hours()).timestamp()).await?;
    let locks = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&locks);
    db::listen(move |query| {
        let sql = query.sql.to_lowercase();
        if sql.contains("for update") && sql.contains("deployments") {
            seen.fetch_add(1, Ordering::SeqCst);
        }
    });
    recovery::recover_lost_runs().await?;
    assert_eq!(locks.load(Ordering::SeqCst), 0, "each minute would lock it for nothing");
    assert_eq!(AuditLog::query().count().await?, told);
    assert_eq!(Delivery::query().count().await?, 0);
    let again = Deployment::find_or_fail(deployment.id).await?;
    assert!(again.told_at.is_none());
    queue.assert_not_pushed::<RunDeployment>();
    Ok(())
}

#[laravel::test]
async fn a_deploy_with_a_new_trigger_runs_beside_an_unfamiliar_deploy(app: Application) -> laravel::Result<()> {
    let (site, releases, deployment, _) = support::queued_deploy(&app).await?;
    let team = Team::find_or_fail(site.team_id).await?;
    let (_, busy) = from_a_newer_panel(&team).await?;
    let id = deployment.id.cast_signed();
    db::query!("UPDATE deployments SET trigger = 'by_a_star' WHERE id = {id}")
        .update()
        .await?;
    let runner = support::FakeRemote::new().install(&app);
    support::switch_from(&runner, &releases[0].sha);
    let _queue = queue::fake();
    app.job(RunDeployment {
        deployment: Deployment::find_or_fail(deployment.id).await?,
    })
    .await
    .assert_succeeded();
    app.assert_database_has(
        "deployments",
        json!({"id":id, "trigger":"by_a_star", "status":"succeeded"}),
    )
    .await;
    assert_eq!(saved(&busy).await?.0, "dreaming");
    Ok(())
}

#[laravel::test]
async fn the_history_keeps_it(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (site, deployment) = from_a_newer_panel(&team).await?;
    let (id, site_id) = (deployment.id.cast_signed(), site.id.cast_signed());
    db::query!("UPDATE deployments SET created_at = now() - interval '3 years' WHERE id = {id}")
        .update()
        .await?;
    // More of them than the history keeps in any case.
    db::query!(
        "INSERT INTO deployments (team_id, site_id, release_id, trigger, actor, status, finished_at, created_at, updated_at)
         SELECT team_id, {site_id}, release_id, 'push', 'GitHub', 'failed', now(), now() - interval '2 years', now()
         FROM deployments, generate_series(1, 60) WHERE id = {id}"
    )
    .insert()
    .await?;
    retention::delete_old_history().await?;
    assert!(Deployment::query().count().await? < 61);
    assert_eq!(saved(&deployment).await?.0, "dreaming");
    Ok(())
}

#[laravel::test]
async fn the_pages_open_and_say_what_is_certain(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, deployment) = from_a_newer_panel(&team).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    laravel::model::update!(server {
        host_key: Some("ssh-ed25519 AAAA")
    })
    .await?;
    let open = async |url: String| props(&app, &user, &url).await;
    let id = json!(deployment.public_id);

    let list = open("/deployments".into()).await;
    assert_eq!(list["active"][0]["id"], id, "{list}");
    assert_eq!(list["active"][0]["status"], "unknown");
    assert_eq!(list["active"][0]["trigger"], "unknown");
    assert_eq!(list["deployments"], json!([]));

    let page = open(format!("/deployments/{}", deployment.public_id)).await;
    assert_eq!(page["deployment"]["status"], "unknown");
    assert_eq!(page["steps"][0]["status"], "unknown");
    assert_eq!(page["steps"][0]["finished_at"], json!(null));
    assert_eq!(page["cause"], json!(null));

    let shown = open(format!("/sites/{}", site.public_id)).await;
    assert_eq!(shown["deployments"][0]["status"], "unknown");
    assert_eq!(shown["deployments"][0]["finished_at"], json!(null));
    let history = open(format!("/sites/{}/deployments", site.public_id)).await;
    assert_eq!(history["deployments"][0]["id"], id);
    let project = Project::find_or_fail(site.project_id).await?;
    let overview = open(format!("/projects/{}", project.public_id)).await;
    assert_eq!(overview["deployments"][0]["id"], id);
    assert_eq!(overview["deployments"][0]["status"], "unknown");
    assert_eq!(open("/sites".into()).await["sites"][0]["status"], "deploying");
    let shown = open(format!("/servers/{}", server.public_id)).await;
    assert_eq!(shown["contents"]["latest_deploy"]["status"], "unknown");
    open(format!("/servers/{}/sites", server.public_id)).await;
    for url in ["/", "/projects", "/servers"] {
        open(url.into()).await;
    }
    let found = app.get("/search").acting_as(&user).await.assert_ok().json();
    assert_eq!(found["sites"][0]["status"], "deploying", "{found}");

    set_finished(&deployment, laravel::now().timestamp()).await?;
    let list = open("/deployments".into()).await;
    assert_eq!(list["active"], json!([]));
    assert_eq!(list["deployments"][0]["status"], "unknown");
    let shown = open(format!("/sites/{}", site.public_id)).await;
    assert!(shown["deployments"][0]["finished_at"].is_string());
    let page = open(format!("/deployments/{}", deployment.public_id)).await;
    assert_eq!(page["deployment"]["status"], "unknown");
    assert_ne!(open("/sites".into()).await["sites"][0]["status"], "deploying");
    Ok(())
}

#[laravel::test]
async fn recovery_ends_the_lost_deploys_and_keeps_the_new_names(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (_, busy) = from_a_newer_panel(&team).await?;
    let (_, lost) = from_a_newer_panel(&team).await?;
    // A trigger or a step can be unfamiliar even when the deploy itself is understood.
    let id = lost.id.cast_signed();
    db::query!("UPDATE deployments SET status = 'queued' WHERE id = {id}")
        .update()
        .await?;
    let (site, releases) = support::site_with_releases(&team, 2).await?;
    let _queue = queue::fake();
    let neighbour = deployments::deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?;

    app.travel((recovery::DEPLOY_LOST_AFTER_MINUTES + 1).minutes());
    assert_eq!(recovery::recover_lost_runs().await?.deployments, 2);
    assert_eq!(
        Deployment::find_or_fail(neighbour.id).await?.status,
        DeploymentStatus::Failed
    );
    assert!(saved(&neighbour).await?.2.iter().any(|step| step == "skipped"));
    for (run, expected) in [(&busy, "dreaming"), (&lost, "failed")] {
        app.assert_database_has(
            "deployments",
            json!({"id":run.id, "trigger":"by_a_star", "status":expected}),
        )
        .await;
        app.assert_database_has(
            "deployment_steps",
            json!({"deployment_id":run.id, "position":1, "status":"dreaming"}),
        )
        .await;
    }
    Ok(())
}

#[laravel::test]
async fn an_assistant_reads_that_the_names_are_unknown(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, _) = from_a_newer_panel(&team).await?;
    let token = AccessToken::issue(&user, "status", TokenScope::Deploy).await?;
    let ask = async |tool: &str| -> Value {
        let answer = call(&app, &token.plain_text, tool, json!({ "site_id": site.id })).await;
        assert_ne!(answer["isError"], true, "{answer}");
        answer["structuredContent"].clone()
    };
    let log = ask("deploy_log").await;
    assert_eq!(log["deployment"]["status"], "unknown", "{log}");
    assert_eq!(log["deployment"]["trigger"], "unknown");
    assert_eq!(log["deployment"]["finished_at"], json!(null));
    assert_eq!(log["steps"][0]["status"], "unknown");
    let status = ask("site_status").await;
    assert_eq!(status["last_deployment"]["status"], "unknown", "{status}");
    Ok(())
}

#[laravel::test]
async fn its_build_stays_until_a_person_stops_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    let deployment = deploy_of(&build).await?;
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    rename(&deployment).await?;

    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Later);
    assert_eq!(build_of(&site).await?.state, BuildState::Running);
    assert_eq!(saved(&deployment).await?.0, "dreaming");
    // The job of the removal ends a build, so this one keeps the site.
    app.delete(format!("/sites/{}", site.public_id))
        .signed_in_as(&user)
        .form([("confirmation", site.name.as_str()), ("forget", "false")])
        .await
        .assert_invalid(&["confirmation"]);

    now(&remote.runner, []);
    remote.install(&app);
    app.delete(format!("/deployments/{}/build", deployment.public_id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    assert_eq!(build_of(&site).await?.state, BuildState::Stopped);
    let (status, over, _) = saved(&deployment).await?;
    assert_eq!((status.as_str(), over), ("failed", true));
    Ok(())
}

#[laravel::test]
async fn a_push_does_not_take_the_place_of_its_build(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    let deployment = deploy_of(&build).await?;
    rename(&deployment).await?;

    deliver(&app, "p-1", &push(&site, &site.branch, SECOND, 100))
        .await
        .assert_status(202);
    let after = deploy_of(&build).await?;
    assert_eq!(after.release_id, deployment.release_id);
    assert_eq!(Site::find_or_fail(site.id).await?.next_push.unwrap().sha, SECOND);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Later);
    assert_eq!(count(&remote, "build.start"), 0);
    // Its first job is unique for so long.
    app.travel((BuildSite::TIMEOUT_MINUTES + 2).minutes());
    let sent = queue.pushed::<BuildSite>().len();
    server_builds::move_along().await?;
    assert_eq!(queue.pushed::<BuildSite>().len(), sent);

    // Another site of the server does not wait for it.
    let mut other = shop(&team).await?;
    laravel::model::update!(other {
        server_id: site.server_id
    })
    .await?;
    let next = queued(&other, FIRST).await?;
    code(&http);
    assert_eq!(server_builds::advance(&remote, &hub, next.id).await?, Next::Ask);
    assert_eq!(count(&remote, "build.start"), 1);
    Ok(())
}

/// Site A builds with a deploy that only a newer panel knows, and B waits for the same server.
#[laravel::test]
async fn the_server_is_free_once_the_agent_says_that_its_build_ended(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let mut other = shop(&team).await?;
    laravel::model::update!(other {
        server_id: site.server_id
    })
    .await?;
    let ended = [
        (
            answer("failed", "preparing_app", json!({ "problem": "build_command_failed" })),
            BuildState::Failed,
        ),
        (
            answer(
                "succeeded",
                "packing",
                json!({ "build": { "release": { "sha256": "a".repeat(64), "bytes": 9 } } }),
            ),
            BuildState::Built,
        ),
        // The server never had it.
        (FakeResponse::ok().stdout(r#"{"answer":"unknown"}"#), BuildState::Failed),
    ];
    for (said, state) in ended {
        let (hub, http) = github(&app);
        let remote = server_that_builds();
        let first = queued(&site, FIRST).await?;
        code(&http);
        server_builds::advance(&remote, &hub, first.id).await?;
        let next = queued(&other, SECOND).await?;
        let deployment = deploy_of(&first).await?;
        rename(&deployment).await?;
        let before = saved(&deployment).await?;

        // It still runs, or nobody can say: B waits.
        for silent in [false, true] {
            if silent {
                now(&remote.runner, [("build.status", FakeResponse::exit(255))]);
            }
            assert_eq!(server_builds::advance(&remote, &hub, first.id).await?, Next::Later);
            assert_eq!(server_builds::advance(&remote, &hub, next.id).await?, Next::Later);
        }
        // The minute's check asks about it.
        app.travel((BuildSite::TIMEOUT_MINUTES + 2).minutes());
        let asked = || {
            queue
                .pushed::<BuildSite>()
                .iter()
                .filter(|job| job.build_id == first.id)
                .count()
        };
        let sent = asked();
        server_builds::move_along().await?;
        assert_eq!(asked(), sent + 1);

        now(&remote.runner, [("build.status", said)]);
        assert_eq!(server_builds::advance(&remote, &hub, first.id).await?, Next::Over);
        assert_eq!(SiteBuild::find_or_fail(first.id).await?.state, state);
        assert_eq!(saved(&deployment).await?, before);
        app.get(format!("/deployments/{}", deployment.public_id))
            .acting_as(&user)
            .await
            .assert_ok();
        queue.assert_not_pushed::<RunDeployment>();
        assert!(is_busy(
            deployments::deploy(
                &site,
                &deployment.release().first_or_fail().await?,
                Trigger::Push,
                Actor::GitHub
            )
            .await
        ));

        now(&remote.runner, []);
        code(&http);
        assert_eq!(server_builds::advance(&remote, &hub, next.id).await?, Next::Ask);
        assert_eq!(SiteBuild::find_or_fail(next.id).await?.state, BuildState::Running);

        // Both sites are free for the next round.
        set_finished(&deployment, laravel::now().timestamp()).await?;
        let failed = answer("failed", "preparing_app", json!({ "problem": "build_command_failed" }));
        now(&remote.runner, [("build.status", failed)]);
        assert_eq!(server_builds::advance(&remote, &hub, next.id).await?, Next::Over);
    }
    Ok(())
}

#[laravel::test]
async fn the_branch_stays_while_a_push_with_an_unknown_deploy_waits(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let build = queued(&site, FIRST).await?;
    let deployment = deploy_of(&build).await?;
    rename(&deployment).await?;
    let choose = async || {
        app.put(format!("/sites/{}/branch", site.public_id))
            .acting_as(&user)
            .json(json!({ "branch": "next" }))
            .await
    };
    choose().await.assert_invalid(&["branch"]);
    assert_eq!(Site::find_or_fail(site.id).await?.branch, site.branch);
    assert_eq!(build_of(&site).await?.state, BuildState::Waiting);
    assert_eq!(saved(&deployment).await?.0, "dreaming");

    server_that_builds().install(&app);
    app.delete(format!("/deployments/{}/build", deployment.public_id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    choose().await.assert_redirect();
    assert_eq!(Site::find_or_fail(site.id).await?.branch, "next");
    Ok(())
}
