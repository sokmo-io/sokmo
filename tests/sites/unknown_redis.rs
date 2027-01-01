use app::actions::{after_restore, server_builds, site_changes, site_redis};
use app::jobs::{BuildSite, ChangeSiteRedis};
use app::models::{
    DeploymentStatus, RedisChangeKind, RedisChangeState, RedisStep, Release, Site, SiteBuild, SiteRedisChange,
};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::{db, queue};

use crate::site_redis::{left, live, live_in, willing, work};
use crate::support;

#[test]
fn saved_kind() {
    let kind: RedisChangeKind = serde_json::from_value(json!("future")).unwrap();
    assert_eq!(json!(kind), "unknown");
}

#[test]
fn saved_step() {
    let step: RedisStep = serde_json::from_value(json!("future")).unwrap();
    assert_eq!(json!(step), "unknown");
}

#[test]
fn saved_state() {
    let state: RedisChangeState = serde_json::from_value(json!("future")).unwrap();
    assert_eq!(json!(state), "unknown");
}

async fn saved(id: i64) -> laravel::Result<(String,)> {
    db::query!("SELECT row_to_json(c)::text FROM site_redis_changes c WHERE id = {id}")
        .select_one_as()
        .await?
        .or_abort(404)
}

#[laravel::test]
async fn the_tab_reads_each_name_but_only_the_other_team_gets_a_worker(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let mut waiting = Vec::new();
    for column in ["kind", "step", "state"] {
        let site = live_in(&team).await?;
        let change = left(&site, RedisChangeKind::Add, RedisStep::Server).await?;
        let id = change.id.cast_signed();
        match column {
            "kind" => {
                db::query!("UPDATE site_redis_changes SET kind = 'future' WHERE id = {id}")
                    .update()
                    .await?
            }
            "step" => {
                db::query!("UPDATE site_redis_changes SET step = 'future' WHERE id = {id}")
                    .update()
                    .await?
            }
            _ => {
                db::query!("UPDATE site_redis_changes SET state = 'future' WHERE id = {id}")
                    .update()
                    .await?
            }
        };
        let before = saved(id).await?;
        assert!(site_changes::running(site.id).await?);
        app.get(format!("/sites/{}/redis", site.public_id))
            .acting_as(&owner)
            .await
            .assert_ok()
            .assert_inertia()
            .equals(&format!("redis_change.{column}"), "unknown");
        Box::pin(work(&app, &site)).await?;
        waiting.push((id, before));
    }
    let (_, other) = live().await?;
    let next = left(&other, RedisChangeKind::Add, RedisStep::Server).await?;
    site_redis::move_along().await?;
    queue.assert_pushed_times::<ChangeSiteRedis>(1);
    queue.assert_pushed_where::<ChangeSiteRedis>(|job| job.change_id == next.id);
    assert!(runner.keys().is_empty());
    willing(&runner, 64);
    assert_eq!(Box::pin(work(&app, &other)).await?.state, RedisChangeState::Done);
    for (id, before) in &waiting {
        assert_eq!(&saved(*id).await?, before);
    }

    let known = left(&other, RedisChangeKind::Limit, RedisStep::Server).await?;
    after_restore::close_unfinished().await?;
    assert!(SiteRedisChange::find_or_fail(known.id).await?.finished_at.is_some());
    for (id, _) in waiting {
        let change = SiteRedisChange::find_or_fail(id.cast_unsigned()).await?;
        assert!(change.finished_at.is_some());
        assert_eq!(change.state, RedisChangeState::Failed);
    }
    assert!(!SiteRedisChange::open().exists().await?);
    Ok(())
}

#[laravel::test]
async fn setup_can_finish_without_starting_an_unfamiliar_change(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, site) = live().await?;
    let change = left(&site, RedisChangeKind::Add, RedisStep::Setup).await?;
    let id = change.id.cast_signed();
    db::query!("UPDATE site_redis_changes SET state = 'future' WHERE id = {id}")
        .update()
        .await?;
    let before = saved(id).await?;
    assert!(!site_changes::running(site.id).await?);
    site_redis::after_setup(site.id).await;
    queue.assert_not_pushed::<ChangeSiteRedis>();
    Box::pin(work(&app, &site)).await?;
    assert_eq!(saved(id).await?, before);
    Ok(())
}

pub(super) async fn build(site: &Site) -> laravel::Result<SiteBuild> {
    let release = Release::factory().for_(Release::site, site).create().await?;
    let deployment = support::deployed(site, &release, DeploymentStatus::Queued).await?;
    create!(SiteBuild {
        deployment: &deployment,
        site: site,
        server_id: site.server_id,
        memory_mib: 1024,
    })
    .await
}

#[laravel::test]
async fn a_waiting_build_gives_way_only_when_the_redis_change_no_longer_holds_the_server(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    let first = live_in(&team).await?;
    let mut second = Site::factory().recycle(&team).create().await?;
    update!(second {
        server_id: first.server_id
    })
    .await?;
    let older = build(&first).await?;
    let next = build(&second).await?;
    let change = left(&first, RedisChangeKind::Add, RedisStep::Server).await?;
    assert_eq!(server_builds::waits_for(&next).await?.unwrap().id, older.id);
    let id = change.id.cast_signed();
    db::query!("UPDATE site_redis_changes SET kind = 'future' WHERE id = {id}")
        .update()
        .await?;
    assert!(server_builds::waits_for(&next).await?.is_none());
    let now = laravel::now().timestamp();
    let job = laravel::str::uuid7();
    db::query!("UPDATE site_redis_changes SET sent_at = {now}, job_id = {job} WHERE id = {id}")
        .update()
        .await?;
    let before = saved(id).await?;
    app.travel(119.minutes());
    assert_eq!(server_builds::waits_for(&next).await?.unwrap().id, older.id);
    app.travel(1.minute());
    assert!(server_builds::waits_for(&next).await?.is_none());
    server_builds::next_on(first.server_id).await;
    queue.assert_pushed_where::<BuildSite>(|job| job.build_id == next.id);
    assert!(site_changes::running(first.id).await?);
    assert_eq!(saved(id).await?, before);
    db::query!("UPDATE site_redis_changes SET finished_at = now() WHERE id = {id}")
        .update()
        .await?;
    assert!(!site_changes::running(first.id).await?);
    assert_eq!(server_builds::waits_for(&next).await?.unwrap().id, older.id);
    Ok(())
}

#[laravel::test]
async fn the_history_keeps_what_an_earlier_change_wrote(app: Application) -> laravel::Result<()> {
    let (owner, site) = live().await?;
    let site = crate::site_redis::with_redis(site, crate::site_redis::NOWHERE).await?;
    let added = left(&site, RedisChangeKind::Add, RedisStep::Environment).await?;
    let id = added.id.cast_signed();
    let wrote = json!([{"key":"CACHE_STORE", "was":"file", "hidden":false, "value":"database", "value_hidden":false}]);
    db::query!(
        "UPDATE site_redis_changes SET state = 'done', step = 'future', finished_at = now(), wrote = {wrote}
         WHERE id = {id}"
    )
    .update()
    .await?;
    let before = saved(id).await?;
    assert!(!site_changes::running(site.id).await?);
    let path = format!("/sites/{}/redis", site.public_id);
    app.get(&path)
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("redis_change.step", "unknown");
    let next = left(&site, RedisChangeKind::Limit, RedisStep::Server).await?;
    app.get(&path)
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("redis_change.id", next.id)
        .equals("redis.wrote.0.was", "file");
    assert_eq!(saved(id).await?, before);
    Ok(())
}

pub(super) async fn waiting_work(site: &Site) -> laravel::Result<u64> {
    use app::models::{Backup, BackupKind, BackupRestore, BackupStatus, RestoreStatus};

    build(site).await?;
    create!(Backup {
        team_id: site.team_id,
        site_id: Some(site.id),
        server_id: Some(site.server_id),
        kind: BackupKind::Database,
        site_name: &site.name,
        domain: &site.domain,
        database_name: "shop",
        actor: "Ada",
        status: BackupStatus::Queued,
        public_key: "age1",
    })
    .await?;
    let restore = create!(BackupRestore {
        team_id: site.team_id,
        site_id: Some(site.id),
        server_id: Some(site.server_id),
        site_name: &site.name,
        domain: &site.domain,
        database_name: "shop",
        restored_name: "shop_restored",
        actor: "Ada",
        status: RestoreStatus::Queued,
        backup_at: laravel::now().timestamp(),
        backup_bytes: 4_i64,
    })
    .await?;
    Ok(restore.id)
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
    let mut other = live_in(&world.team).await?;
    update!(other {
        server_id: world.site.server_id
    })
    .await?;
    let change = left(&other, RedisChangeKind::Add, RedisStep::Server).await?;
    let id = change.id.cast_signed();
    let job = laravel::str::uuid7();
    let now = laravel::now().timestamp();
    db::query!("UPDATE site_redis_changes SET state = 'future', job_id = {job}, sent_at = {now} WHERE id = {id}")
        .update()
        .await?;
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
