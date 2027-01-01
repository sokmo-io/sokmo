use app::actions::{after_restore, php_versions, server_builds, site_changes};
use app::jobs::{BuildSite, ChangeSitePhp};
use app::models::{PhpChangeState, PhpLeftover, Site, SitePhpChange};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::{db, queue};

use crate::php_sites::{ask, live, look, remove, step};
use crate::site_redis::job;
use crate::support;
use crate::unknown_redis::{build, waiting_work};

#[test]
fn saved_state() {
    let state: PhpChangeState = serde_json::from_value(json!("future")).unwrap();
    assert_eq!(json!(state), "unknown");
}

#[test]
fn saved_leftover() {
    let leftover: PhpLeftover = serde_json::from_value(json!("future")).unwrap();
    assert_eq!(json!(leftover), "unknown");
}

async fn change(site: &Site, version: &str) -> laravel::Result<SitePhpChange> {
    create!(SitePhpChange {
        site_id: site.id,
        actor: "Ada",
        from_version: "8.4",
        to_version: version,
    })
    .await
}

async fn saved(id: i64) -> laravel::Result<(String,)> {
    db::query!("SELECT row_to_json(c)::text FROM site_php_changes c WHERE id = {id}")
        .select_one_as()
        .await?
        .or_abort(404)
}

async fn unfamiliar(site: &Site) -> laravel::Result<i64> {
    let id = change(site, "8.5").await?.id.cast_signed();
    db::query!("UPDATE site_php_changes SET state = 'future' WHERE id = {id}")
        .update()
        .await?;
    Ok(id)
}

#[laravel::test]
async fn only_the_other_team_gets_a_worker(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let first = live(&team, "0.14.0").await?;
    let state = unfamiliar(&first).await?;
    db::query!("UPDATE site_php_changes SET leftover = 'queued' WHERE id = {state}")
        .update()
        .await?;
    let second = live(&team, "0.14.0").await?;
    let left = change(&second, "8.5").await?.id.cast_signed();
    db::query!("UPDATE site_php_changes SET leftover = 'future' WHERE id = {left}")
        .update()
        .await?;
    let before = [saved(state).await?, saved(left).await?];
    for (site, id) in [(&first, state), (&second, left)] {
        assert!(site_changes::running(site.id).await?);
        app.get(format!("/sites/{}/php", site.public_id))
            .acting_as(&owner)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("php.change.state", "unknown")
            .missing("php.change.leftover");
        ask(&app, &owner, site, "8.6").await.assert_status(422);
        app.job(ChangeSitePhp {
            change_id: id.cast_unsigned(),
        })
        .await
        .assert_succeeded();
    }
    let (_, team) = support::owner().await?;
    let other = live(&team, "0.14.0").await?;
    let next = change(&other, "8.5").await?;
    php_versions::move_along().await?;
    queue.assert_pushed_times::<ChangeSitePhp>(1);
    queue.assert_pushed_where::<ChangeSitePhp>(|job| job.change_id == next.id);
    assert!(runner.keys().is_empty());
    let runner = support::backups::server("0.14.0");
    runner.on_key("job.start", job("change_php", "running", json!({})));
    let (next, _) = Box::pin(step(&next, &runner)).await?;
    runner.on_key("job.status", job("change_php", "succeeded", json!({})));
    assert_eq!(Box::pin(step(&next, &runner)).await?.0.state, PhpChangeState::Done);
    assert_eq!([saved(state).await?, saved(left).await?], before);

    after_restore::close_unfinished().await?;
    for id in [state, left] {
        let ended = SitePhpChange::find_or_fail(id.cast_unsigned()).await?;
        assert!(ended.finished_at.is_some());
        assert_eq!(ended.state, PhpChangeState::Failed);
    }
    Ok(())
}

#[laravel::test]
async fn the_pages_show_only_the_unfinished_change(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.14.0").await?;
    let id = unfamiliar(&site).await?;
    for finished in [false, true] {
        if finished {
            db::query!("UPDATE site_php_changes SET finished_at = now() WHERE id = {id}")
                .update()
                .await?;
        }
        let before = saved(id).await?;
        for tab in ["", "/php"] {
            let response = app
                .get(format!("/sites/{}{tab}", site.public_id))
                .acting_as(&owner)
                .await;
            let page = response.assert_ok().assert_inertia();
            page.equals("php.version", "8.4");
            if finished {
                page.missing("php.change");
            } else {
                page.equals("php.change.state", "unknown");
            }
        }
        assert_eq!(site_changes::running(site.id).await?, !finished);
        assert_eq!(saved(id).await?, before);
    }
    Ok(())
}

async fn neighbour(team: &app::models::Team, site: &Site) -> laravel::Result<Site> {
    let mut other = live(team, "0.14.0").await?;
    update!(other {
        server_id: site.server_id
    })
    .await?;
    Ok(other)
}

async fn offer(site: &Site, version: &str) -> laravel::Result<SitePhpChange> {
    let mut failed = change(site, version).await?;
    update!(failed {
        state: PhpChangeState::Failed,
        finished_at: laravel::now(),
        leftover: Some(PhpLeftover::Offered),
    })
    .await?;
    Ok(failed)
}

#[laravel::test]
async fn the_target_stays_installed_even_after_the_server_is_free(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.14.0").await?;
    let id = unfamiliar(&site).await?;
    sent(id).await?;
    app.travel(2.hours());
    let before = saved(id).await?;
    let same = neighbour(&team, &site).await?;
    let mut queued = offer(&same, "8.5").await?;
    remove(&app, &owner, &same).await.assert_status(422);
    app.get(format!("/sites/{}/php", same.public_id))
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .missing("php.change.leftover");
    // A removal may already have been queued before the panel went back.
    update!(queued {
        leftover: Some(PhpLeftover::Queued)
    })
    .await?;
    let runner = support::backups::server("0.14.0");
    let (kept, _) = Box::pin(step(&queued, &runner)).await?;
    assert_eq!(kept.leftover, Some(PhpLeftover::Kept));
    assert!(!runner.keys().iter().any(|key| key == "job.start"));
    let other = neighbour(&team, &site).await?;
    offer(&other, "8.6").await?;
    remove(&app, &owner, &other).await.assert_redirect();
    assert_eq!(saved(id).await?, before);
    Ok(())
}

#[laravel::test]
async fn an_unfamiliar_leftover_is_never_offered_or_removed(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.14.0").await?;
    let failed = offer(&site, "8.5").await?;
    let id = failed.id.cast_signed();
    db::query!("UPDATE site_php_changes SET leftover = 'future' WHERE id = {id}")
        .update()
        .await?;
    let before = saved(id).await?;
    assert!(!site_changes::running(site.id).await?);
    assert!(!php_versions::removing(site.server_id).await?);
    app.get(format!("/sites/{}/php", site.public_id))
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("php.version", "8.4")
        .missing("php.change");
    remove(&app, &owner, &site).await.assert_status(422);
    let other = neighbour(&team, &site).await?;
    offer(&other, "8.5").await?;
    remove(&app, &owner, &other).await.assert_status(422);
    php_versions::move_along().await?;
    queue.assert_not_pushed::<ChangeSitePhp>();
    assert_eq!(saved(id).await?, before);
    let sent = laravel::now().timestamp();
    let job = laravel::str::uuid7();
    db::query!("UPDATE site_php_changes SET removal_sent_at = {sent}, removal_job_id = {job} WHERE id = {id}")
        .update()
        .await?;
    let before = saved(id).await?;
    app.travel(119.minutes());
    assert!(php_versions::removing(site.server_id).await?);
    ask(&app, &owner, &other, "8.6").await.assert_status(422);
    app.travel(1.minute());
    assert!(!php_versions::removing(site.server_id).await?);
    ask(&app, &owner, &other, "8.6").await.assert_redirect();
    assert_eq!(saved(id).await?, before);
    after_restore::close_unfinished().await?;
    let restored = SitePhpChange::find_or_fail(failed.id).await?;
    assert!(restored.removal_job_id.is_none() && restored.removal_sent_at.is_none());
    Ok(())
}

#[laravel::test]
async fn upkeep_leaves_an_unfamiliar_change_alone(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    let id = unfamiliar(&site).await?;
    let before = saved(id).await?;
    Box::pin(look(&app, &site, json!({"8.5": [site.id]}), json!([]))).await;
    assert_eq!(Site::find_or_fail(site.id).await?.php_version.as_deref(), Some("8.4"));
    assert_eq!(saved(id).await?, before);
    Ok(())
}

async fn sent(id: i64) -> laravel::Result<()> {
    let job = laravel::str::uuid7();
    let now = laravel::now().timestamp();
    db::query!("UPDATE site_php_changes SET job_id = {job}, sent_at = {now} WHERE id = {id}")
        .update()
        .await?;
    Ok(())
}

#[laravel::test]
async fn a_waiting_build_gives_way_when_the_server_is_free(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    let first = live(&team, "0.14.0").await?;
    let second = neighbour(&team, &first).await?;
    let older = build(&first).await?;
    let next = build(&second).await?;
    let id = unfamiliar(&first).await?;
    assert!(server_builds::waits_for(&next).await?.is_none());
    sent(id).await?;
    let before = saved(id).await?;
    app.travel(119.minutes());
    assert_eq!(server_builds::waits_for(&next).await?.unwrap().id, older.id);
    app.travel(1.minute());
    assert!(server_builds::waits_for(&next).await?.is_none());
    server_builds::next_on(first.server_id).await;
    queue.assert_pushed_where::<BuildSite>(|job| job.build_id == next.id);
    assert!(site_changes::running(first.id).await?);
    assert_eq!(saved(id).await?, before);
    Ok(())
}

#[laravel::test]
async fn other_sites_and_database_installation_wait_only_for_a_recently_sent_job(
    app: Application,
) -> laravel::Result<()> {
    use app::actions::database_programs;
    use app::models::Server;

    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    let other = neighbour(&team, &site).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let id = unfamiliar(&site).await?;
    sent(id).await?;
    let before = saved(id).await?;
    app.travel(119.minutes());
    ask(&app, &owner, &other, "8.6").await.assert_status(422);
    let install = || Box::pin(database_programs::install(&owner, &server, "mysql", "9.7"));
    assert!(install().await.is_err());
    app.travel(1.minute());
    install().await?;
    assert_eq!(saved(id).await?, before);
    Ok(())
}

#[laravel::test(app = support::s3::local_storage)]
async fn another_sites_weekly_test_waits_at_most_two_hours(app: Application) -> laravel::Result<()> {
    use app::actions::{restore_tests, restores};
    use app::models::{BackupEvery, BackupPlan, BackupRestore, RestoreStatus};
    use app::services::public_http::Resolver;
    use support::backups::{World, remote, server};

    let world = Box::pin(World::ready(app)).await?;
    Box::pin(world.finished()).await?;
    create!(BackupPlan {
        team_id: world.team.id,
        site_id: world.site.id,
        every: BackupEvery::Daily,
        keep_days: 14,
        time_zone: "UTC",
        next_test_at: Some(laravel::now().timestamp()),
    })
    .await?;
    Box::pin(restore_tests::start_due()).await?;
    let test = BackupRestore::query().first_or_fail().await?;
    let other = neighbour(&world.team, &world.site).await?;
    let id = unfamiliar(&other).await?;
    sent(id).await?;
    let before = saved(id).await?;
    let runner = server("0.19.0");
    runner.on_key(
        "job.start",
        crate::site_redis::job("restore_database", "running", json!({"step":"reading_backup"})),
    );
    remote(&runner).install(&world.app);
    world.app.travel(119.minutes());
    Box::pin(restores::advance(&remote(&runner), &Resolver::default(), test.id)).await?;
    assert_eq!(
        BackupRestore::find_or_fail(test.id).await?.status,
        RestoreStatus::Queued
    );
    let waiting = waiting_work(&other).await?;
    world.app.travel(1.minute());
    Box::pin(restores::advance(&remote(&runner), &Resolver::default(), test.id)).await?;
    assert_eq!(
        BackupRestore::find_or_fail(test.id).await?.status,
        RestoreStatus::Restoring
    );
    Box::pin(restores::advance(&remote(&runner), &Resolver::default(), waiting)).await?;
    assert!(BackupRestore::find_or_fail(test.id).await?.stopping.is_none());
    assert_eq!(saved(id).await?, before);
    Ok(())
}
