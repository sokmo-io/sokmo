//! Who sees the last pushes of a site, how many there are, and what a failure, a strange name or the
//! same message again does.

use app::actions::push_history::{self, KEPT_PER_SITE, PushState};
use app::actions::server_builds::Decided;
use app::models::{GitHubApp, Membership, PushDecision, Server, ServerRole, SitePush, TeamRole};
use laravel::model::{joined, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::{db, queue};

use crate::push_history::{at, beside, last, seen};
use crate::server_builds::{FIRST, SECOND, build_of, deliver, push, shop, team};
use crate::support;

#[laravel::test]
async fn a_team_sees_only_pushes_that_its_own_app_was_told_about(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, first) = team().await?;
    let site = shop(&first).await?;
    // The same repository in another team, whose app has another secret.
    let (stranger, second) = support::owner().await?;
    let mut app_of_second = support::github_app(&second).await?;
    update!(app_of_second {
        webhook_secret: "another-secret"
    })
    .await?;
    let theirs = beside(&site, &second).await?;
    assert_eq!(GitHubApp::query().count().await?, 2);

    deliver(&app, "p-1", &push(&site, "main", FIRST, at(0)))
        .await
        .assert_status(202);
    deliver(&app, "p-2", &push(&site, "other", FIRST, at(1)))
        .await
        .assert_ok();
    let gone = push(&site, "other", FIRST, at(2)).replace("\"deleted\":false", "\"deleted\":true");
    deliver(&app, "p-3", &gone).await.assert_ok();

    assert_eq!(seen(&user, &site).await?.len(), 3);
    assert!(seen(&stranger, &theirs).await?.is_empty());
    assert!(seen(&stranger, &site).await.is_err());
    assert!(seen(&user, &theirs).await.is_err());

    // Who may see the site may see its pushes.
    let (mut viewer, _) = support::member(TeamRole::Viewer).await?;
    assert!(seen(&viewer, &site).await.is_err());
    viewer
        .teams()
        .attach((first.id, joined!(Membership { role: TeamRole::Viewer })))
        .await?;
    update!(viewer {
        current_team_id: first.id
    })
    .await?;
    assert_eq!(seen(&viewer, &site).await?.len(), 3);
    Ok(())
}

/// The name of a repository can go to somebody else. Its number stays.
#[laravel::test]
async fn another_repository_with_the_old_name_leaves_no_trace(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    update!(site { repository_id: 41_u64 }).await?;
    let body = push(&site, "other", FIRST, at(0));
    deliver(&app, "p-1", &body).await.assert_ok();
    assert!(seen(&user, &site).await?.is_empty());
    let its_own = body
        .replace("1296269", "41")
        .replace(&site.repository.to_uppercase(), "acme/new-name");
    deliver(&app, "p-2", &its_own).await.assert_ok();
    assert_eq!(seen(&user, &site).await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn a_history_that_cannot_be_written_does_not_stop_the_build(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    db::query!("ALTER TABLE site_pushes RENAME TO unavailable_site_pushes")
        .statement()
        .await?;
    deliver(&app, "p-1", &push(&site, "main", FIRST, at(0)))
        .await
        .assert_status(202);
    build_of(&site).await?;
    deliver(&app, "p-2", &push(&site, "other", FIRST, at(1)))
        .await
        .assert_ok();
    Ok(())
}

#[laravel::test]
async fn a_busy_repository_keeps_the_last_ones_of_each_site(app: Application) -> laravel::Result<()> {
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let quiet = shop(&team).await?;
    for site_id in [site.id.cast_signed(), quiet.id.cast_signed()] {
        db::query!(
            "INSERT INTO site_pushes (site_id, delivery_id, ref_name, decision, received_at, created_at, updated_at)
             SELECT {site_id}, n::text, 'b' || n, 'other_branch', now() - n * interval '1 minute', now(), now()
             FROM generate_series(1, {KEPT_PER_SITE}) AS n"
        )
        .insert()
        .await?;
    }
    deliver(&app, "new", &push(&site, "newest", FIRST, at(0)))
        .await
        .assert_ok();
    let pushes = seen(&user, &site).await?;
    let kept = usize::try_from(KEPT_PER_SITE)?;
    assert_eq!(pushes.len(), kept);
    assert_eq!(pushes[0].ref_name, "newest");
    assert_eq!(pushes[kept - 1].ref_name, format!("b{}", kept - 1));
    assert_eq!(seen(&user, &quiet).await?.len(), kept);
    assert_eq!(SitePush::query().count().await?, KEPT_PER_SITE.unsigned_abs() * 2);
    Ok(())
}

/// An update that failed can leave names here that only the newer panel knows.
#[laravel::test]
async fn unknown_decisions_and_strange_names_are_shown(app: Application) -> laravel::Result<()> {
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let long = "ü".repeat(2_000);
    let strange = push(&site, &long, FIRST, at(0)).replace(FIRST, "é日本語語語語語語");
    deliver(&app, "p-1", &strange).await.assert_ok();
    let shown = last(&user, &site).await?;
    assert_eq!(shown.ref_name.chars().count(), 255);
    assert_eq!(shown.sha.as_deref(), Some("é日本語語語語"));

    db::query!("UPDATE site_pushes SET decision = 'of_a_newer_panel'")
        .update()
        .await?;
    let shown = last(&user, &site).await?;
    assert_eq!(shown.decision, PushDecision::Unknown);
    assert!(shown.text.contains("Update Sokmo"), "{}", shown.text);
    Ok(())
}

/// A person chooses the branch and lets GitHub send the message again.
#[laravel::test]
async fn the_same_message_after_a_change_of_the_branch_changes_its_row(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    let body = push(&site, "next", FIRST, at(0));
    deliver(&app, "p-1", &body).await.assert_ok();
    update!(site { branch: "next" }).await?;
    let push = last(&user, &site).await?;
    assert_eq!(push.decision, PushDecision::OtherBranch);
    assert!(push.text.contains("The site used another branch"), "{}", push.text);

    deliver(&app, "p-1", &body).await.assert_status(202);
    let pushes = seen(&user, &site).await?;
    assert_eq!(pushes.len(), 1);
    assert_eq!(pushes[0].state, PushState::Started);
    Ok(())
}

#[laravel::test]
async fn a_second_delivery_leaves_an_unknown_decision_alone(app: Application) -> laravel::Result<()> {
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let body = push(&site, "next", FIRST, at(0));
    deliver(&app, "p-1", &body).await.assert_ok();
    db::query!("UPDATE site_pushes SET decision = 'of_a_newer_panel'")
        .update()
        .await?;
    deliver(&app, "p-1", &body).await.assert_ok();
    app.assert_database_has(
        "site_pushes",
        json!({"site_id": site.id, "decision": "of_a_newer_panel"}),
    )
    .await;
    Ok(())
}

#[laravel::test(app = support::lost_answers::app_that_loses_answers)]
async fn trimming_keeps_a_push_accepted_while_the_delete_waits(app: Application) -> laravel::Result<()> {
    use app::actions::push_history::{Arrived, keep};
    use app::actions::server_builds::Decided;

    support::lost_answers::ready(&app).await;
    let (_, team) = support::owner().await?;
    let site = shop(&team).await?;
    let id = site.id.cast_signed();
    db::query!(
        "INSERT INTO site_pushes (site_id, delivery_id, ref_name, decision, received_at, created_at, updated_at)
         SELECT {id}, n::text, 'next', 'other_branch', now() - n * interval '1 minute', now(), now()
         FROM generate_series(1, {KEPT_PER_SITE}) AS n"
    )
    .insert()
    .await?;
    let oldest = KEPT_PER_SITE.to_string();
    let changed = tokio::sync::Notify::new();
    let accept = db::transaction(async |_| {
        db::query!(
            "UPDATE site_pushes SET decision = 'taken', received_at = now()
             WHERE site_id = {id} AND delivery_id = {oldest}"
        )
        .update()
        .await?;
        changed.notify_one();
        for _ in 0..100 {
            let waits = db::query!(
                "SELECT EXISTS (SELECT FROM pg_locks WHERE NOT granted AND pg_backend_pid() = ANY(pg_blocking_pids(pid)))"
            )
            .scalar::<bool>()
            .await?;
            if waits == Some(true) {
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("the delete did not wait for the old row");
    });
    let trim = async {
        changed.notified().await;
        let arrived = Arrived {
            delivery_id: "new".into(),
            ref_name: "other".into(),
            sha: Some(FIRST.into()),
            at: laravel::now().timestamp(),
        };
        let decision = Decided {
            site_id: site.id,
            decision: PushDecision::OtherBranch,
        };
        keep(&arrived, &[decision]).await;
        Ok(())
    };
    tokio::try_join!(accept, trim)?;
    app.assert_database_has(
        "site_pushes",
        json!({"site_id": site.id, "delivery_id": oldest, "decision": "taken"}),
    )
    .await;
    Ok(())
}

/// The newer panel, or a restore without the old key, can leave a deploy that this one cannot read.
#[laravel::test]
async fn an_unreadable_deploy_of_one_site_does_not_stop_another(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let neighbour = beside(&site, &team).await?;
    crate::server_builds::queued(&neighbour, SECOND).await?;
    let id = neighbour.id.cast_signed();
    let broken = db::query!("UPDATE deployments SET build_commands = 'not a payload' WHERE site_id = {id}")
        .update()
        .await?;
    assert_eq!(broken, 1);
    deliver(&app, "p-1", &push(&site, "main", FIRST, at(0)))
        .await
        .assert_status(202);
    build_of(&site).await?;
    assert_eq!(SitePush::query().count().await?, 2);
    Ok(())
}

/// The first delivery can wait for GitHub while somebody sends the message again.
#[laravel::test]
async fn a_delivery_that_ends_late_does_not_change_a_newer_decision(_app: Application) -> laravel::Result<()> {
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let late = |seconds: i64| push_history::Arrived {
        delivery_id: "p-1".to_owned(),
        ref_name: "main".to_owned(),
        sha: Some(FIRST.to_owned()),
        at: Timestamp::from_second(at(seconds)).unwrap(),
    };
    let decided = |decision| {
        [Decided {
            site_id: site.id,
            decision,
        }]
    };
    push_history::keep(&late(60), &decided(PushDecision::OtherBranch)).await;
    push_history::keep(&late(0), &decided(PushDecision::GithubBuilds)).await;
    assert_eq!(last(&user, &site).await?.decision, PushDecision::OtherBranch);
    push_history::keep(&late(0), &decided(PushDecision::Taken)).await;
    assert_eq!(last(&user, &site).await?.decision, PushDecision::Taken);
    Ok(())
}

#[laravel::test]
async fn a_push_on_an_unknown_database_server_asks_for_an_update(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    let host = Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::Database)
        .await?;
    update!(site {
        database: "server",
        database_server_id: Some(host.id),
        database_network: Some("private"),
    })
    .await?;
    let id = host.id.cast_signed();
    db::query!("UPDATE servers SET web_server = 'future_web' WHERE id = {id}")
        .update()
        .await?;
    deliver(&app, "p-1", &push(&site, "main", FIRST, at(0)))
        .await
        .assert_status(202);
    let push = last(&user, &site).await?;
    assert_eq!(push.state, PushState::Waiting);
    assert!(push.text.contains("Update the panel first"), "{}", push.text);
    Ok(())
}
