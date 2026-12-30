use super::*;

/// Two workers read the same try. One hears that the job runs, and then the other loses the server.
async fn one_hears_it_and_one_does_not(id: u64) -> laravel::Result<ServerDatabase> {
    let mut slow = support::FakeRemote::new();
    slow.runner
        .on_key("job.status", FakeResponse::exit(255).stderr("Connection timed out"));
    let pause = slow.pause("job.status");
    let other = async {
        pause.started.notified().await;
        let remote = support::FakeRemote::new();
        remote.runner.on_key("job.status", job("running", json!({})));
        let result = Box::pin(database_programs::advance(&remote, id)).await;
        pause.resume.notify_one();
        result
    };
    let (slow, other) = tokio::join!(Box::pin(database_programs::advance(&slow, id)), other);
    slow?;
    assert_eq!(other?, Next::Ask);
    ServerDatabase::find_or_fail(id).await
}

#[laravel::test]
async fn a_slow_worker_leaves_a_confirmed_job_running(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, before) = lost(&app, &owner, &team, "app-1").await?;
    choose(&app, &owner, &server, "mariadb", "11.8").await.assert_redirect();
    let after = one_hears_it_and_one_does_not(before.id).await?;
    assert!(after.sent_at.is_some());
    assert_eq!(
        (after.state, after.job_id, after.error),
        (ProgramState::Installing, before.job_id, None)
    );

    // The same after two hours of silence, when the next silent answer would end it.
    let silent = support::FakeRemote::new().refusing("Connection timed out");
    Box::pin(database_programs::advance(&silent, before.id)).await?;
    app.travel(3.hours());
    let after = one_hears_it_and_one_does_not(before.id).await?;
    assert_eq!((after.state, after.error), (ProgramState::Installing, None));
    Ok(())
}

async fn outcomes() -> laravel::Result<Vec<AuditLog>> {
    let entries = AuditLog::query()
        .filter(AuditLog::action.eq("server.database_install") & AuditLog::result.ne("started"))
        .order_by(AuditLog::id)
        .get()
        .await?;
    Ok(entries.into_iter().collect())
}

#[laravel::test]
async fn care_reports_the_other_program_once_after_a_timeout(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, _) = lost(&app, &owner, &team, "app-1").await?;
    for _ in 0..2 {
        care(
            &app,
            &server,
            support::backups::unknown(),
            json!([there("mysql", "9.7.4")]),
        )
        .await;
    }

    let entries = outcomes().await?;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].result, "failed");
    let detail = app::http::resources::AuditDetail::of(&entries[1], true).unwrap();
    assert_eq!(detail.program.as_deref(), Some("MariaDB"));
    assert_eq!(detail.version.as_deref(), Some("11.8"));
    assert_eq!(
        detail.words.as_deref(),
        Some("couldn’t install MariaDB 11.8 on app-1. MySQL 9.7 is already there. Use MySQL or choose another server.")
    );
    Ok(())
}

#[laravel::test]
async fn a_refused_version_is_not_an_installation(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, before) = lost(&app, &owner, &team, "app-1").await?;
    choose(&app, &owner, &server, "mariadb", "11.8").await.assert_redirect();
    let remote = support::FakeRemote::new();
    remote
        .runner
        .on_key("job.status", job("failed", json!({"problem":"other_database_version"})));
    let programs = json!([there("mariadb", "12.3.1")]);
    remote
        .runner
        .on_key("database.status", FakeResponse::ok().stdout(programs.to_string()));
    Box::pin(database_programs::advance(&remote, before.id)).await?;
    care(&app, &server, support::backups::unknown(), programs).await;

    let added = ServerDatabase::find_or_fail(before.id).await?;
    assert_eq!(
        (added.state, added.version.as_str(), added.error),
        (ProgramState::Ready, "12.3", None)
    );
    let entries = outcomes().await?;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].result, "failed");
    let detail = app::http::resources::AuditDetail::of(&entries[1], true).unwrap();
    assert_eq!(detail.version.as_deref(), Some("11.8"));
    assert!(detail.words.unwrap().contains("refused MariaDB 11.8"));
    Ok(())
}

#[laravel::test]
async fn a_refusal_already_in_the_diary_is_not_told_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, before) = lost(&app, &owner, &team, "app-1").await?;
    choose(&app, &owner, &server, "mariadb", "11.8").await.assert_redirect();
    let refused = || job("failed", json!({ "problem": "other_database_version" }));
    let remote = support::FakeRemote::new();
    remote.runner.on_key("job.status", refused());
    remote.runner.on_key("database.status", FakeResponse::exit(255));
    Box::pin(database_programs::advance(&remote, before.id)).await?;
    let entries = outcomes().await?;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].result, "failed");
    care(&app, &server, refused(), json!([there("mariadb", "12.3.1")])).await;
    assert_eq!(outcomes().await?.len(), entries.len());
    assert_eq!(
        ServerDatabase::find_or_fail(before.id).await?.state,
        ProgramState::Ready
    );
    Ok(())
}

#[laravel::test]
async fn a_missing_job_is_no_proof_of_a_refusal_or_an_installation(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, _) = lost(&app, &owner, &team, "app-1").await?;
    care(
        &app,
        &server,
        support::backups::unknown(),
        json!([there("mariadb", "12.3.1")]),
    )
    .await;
    let entries = outcomes().await?;
    assert_eq!(entries.len(), 2);
    let detail = app::http::resources::AuditDetail::of(&entries[1], true).unwrap();
    assert_eq!(
        detail.words.as_deref(),
        Some("found MariaDB 12.3 on app-1 instead of the requested version 11.8.")
    );
    let site = Site::factory().recycle(&team).recycle(&server).create().await?;
    let changed = app::actions::what_changed::WhatChanged::before(&site, laravel::now().timestamp()).await?;
    let said: Vec<_> = changed.changes.iter().map(|change| change.what.as_str()).collect();
    assert_eq!(said, ["MariaDB 12.3 was found on app-1"]);
    // The overview prints what is in `meta` below the sentence, which has said it.
    let overview = app.get("/").acting_as(&owner).await;
    let overview = overview.assert_inertia();
    overview.missing("diary.0.meta").equals(
        "diary.0.text",
        "found MariaDB 12.3 on app-1 instead of the requested version 11.8.",
    );
    Ok(())
}

#[laravel::test]
async fn the_reason_outlives_the_job_record(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, before) = lost(&app, &owner, &team, "app-1").await?;
    let failed = job(
        "failed",
        json!({ "problem": "foreign_database", "in_the_way": "/var/lib/mysql/shop.sql" }),
    );
    care_with(&app, &server, failed, FakeResponse::exit(255)).await;
    let known = ServerDatabase::find_or_fail(before.id).await?;
    assert!(known.error.as_deref().unwrap().contains("/var/lib/mysql/shop.sql"));

    app.travel(8.days());
    care(
        &app,
        &server,
        support::backups::unknown(),
        json!([there("postgresql", "18.1")]),
    )
    .await;
    let after = ServerDatabase::find_or_fail(before.id).await?;
    assert_eq!(after.state, ProgramState::Failed);
    assert!(after.finished_at.is_some());
    assert_eq!(after.error, known.error);
    assert_eq!(after.log.last(), known.log.last());
    Ok(())
}

#[laravel::test]
async fn care_reports_a_refusal_even_when_the_program_list_arrives_later(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, _) = lost(&app, &owner, &team, "app-1").await?;
    let refused = || job("failed", json!({ "problem": "other_database_program" }));
    care_with(&app, &server, refused(), FakeResponse::exit(255)).await;
    care(&app, &server, refused(), json!([there("mysql", "9.7.4")])).await;
    let entries = outcomes().await?;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].result, "failed");
    let detail = app::http::resources::AuditDetail::of(&entries[1], true).unwrap();
    assert!(detail.reason.unwrap().contains("MySQL and MariaDB"));
    Ok(())
}

#[laravel::test]
async fn confirming_a_failure_does_not_repeat_the_same_refusal(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, _) = lost(&app, &owner, &team, "app-1").await?;
    let refused = || job("failed", json!({ "problem": "other_database_program" }));
    care_with(&app, &server, refused(), FakeResponse::exit(255)).await;
    care(&app, &server, refused(), json!([there("postgresql", "18.1")])).await;
    assert_eq!(outcomes().await?.len(), 2);
    Ok(())
}

#[laravel::test]
async fn a_sentence_that_nobody_knew_the_end_is_no_reason_to_keep(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    for name in ["renamed", "tried-again", "went-back"] {
        let (mut server, mut added) = lost(&app, &owner, &team, name).await?;
        match name {
            "renamed" => {
                update!(server { name: "web-1" }).await?;
            }
            "tried-again" => {
                choose(&app, &owner, &server, "mariadb", "11.8").await.assert_redirect();
                let silent = support::FakeRemote::new().refusing("Connection timed out");
                Box::pin(database_programs::advance(&silent, added.id)).await?;
            }
            _ => {
                update!(added {
                    error: Some(app::actions::after_restore::WENT_BACK)
                })
                .await?;
            }
        }
        let nothing = json!([there("postgresql", "18.1")]);
        care(&app, &server, support::backups::unknown(), nothing).await;
        let added = ServerDatabase::find_or_fail(added.id).await?;
        let expected = format!(
            "{} answers again, and MariaDB is not ready there. Try again.",
            server.name
        );
        assert_eq!((added.state, added.error), (ProgramState::Failed, Some(expected)));
    }
    Ok(())
}

/// The server refused 11.8 because 12.3 was half there. Now the page speaks of 12.3.
#[laravel::test]
async fn the_reason_for_one_version_is_not_kept_for_another(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, before) = lost(&app, &owner, &team, "app-1").await?;
    let refused = job("failed", json!({ "problem": "other_database_version" }));
    care_with(&app, &server, refused, FakeResponse::exit(255)).await;
    let half = json!([{ "kind": "mariadb", "version": "12.3", "unfinished": true }]);
    care(&app, &server, support::backups::unknown(), half).await;
    let after = ServerDatabase::find_or_fail(before.id).await?;
    assert_eq!((after.state, after.version.as_str()), (ProgramState::Failed, "12.3"));
    let error = after.error.unwrap();
    assert!(
        error.contains("MariaDB 12.3 is only partly installed there."),
        "{error}"
    );
    Ok(())
}

/// Somebody made room for it after the refusal.
#[laravel::test]
async fn a_program_that_is_there_after_a_refusal_is_told(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, _) = lost(&app, &owner, &team, "app-1").await?;
    let refused = || job("failed", json!({ "problem": "other_database_program" }));
    care_with(&app, &server, refused(), FakeResponse::exit(255)).await;
    care(&app, &server, refused(), json!([there("mariadb", "11.8.4")])).await;
    let results: Vec<_> = outcomes().await?.into_iter().map(|entry| entry.result).collect();
    assert_eq!(results, ["failed", "failed", "succeeded"]);
    Ok(())
}

#[laravel::test]
async fn a_failure_that_is_in_the_diary_gets_no_second_entry(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, before) = lost(&app, &owner, &team, "app-1").await?;
    // Nothing is there. Much later somebody else installs MySQL.
    for (programs, state) in [
        (json!([there("postgresql", "18.1")]), ProgramState::Failed),
        (json!([there("mysql", "9.7.4")]), ProgramState::Ready),
    ] {
        care(&app, &server, support::backups::unknown(), programs).await;
        assert_eq!(ServerDatabase::find_or_fail(before.id).await?.state, state);
        assert_eq!(outcomes().await?.len(), 1);
    }
    Ok(())
}

#[laravel::test]
async fn what_the_job_says_counts_more_than_an_earlier_reason(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, mut added) = lost(&app, &owner, &team, "app-1").await?;
    update!(added {
        error: Some("app-1 does not know this job. It never started there.")
    })
    .await?;
    let failed = job("failed", json!({ "problem": "packages_failed" }));
    care(&app, &server, failed, json!([there("postgresql", "18.1")])).await;
    let error = ServerDatabase::find_or_fail(added.id).await?.error.unwrap();
    assert!(error.starts_with("apt stopped with an error."), "{error}");
    Ok(())
}
