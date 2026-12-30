//! One quiet site beside busy ones: what is asked about it reads its own rows, not those of the others.

use crate::large_history::{Poll, VISITS, Watch, add_history, built_for_long};
use crate::support::backups::World;
use crate::support::{self, deployed};

use app::actions::deploy_changes::{self, GoingBack};
use app::actions::{backup_plans, backups, build_memory, php_settings, restore_tests, server_builds};
use app::models::{
    Backup, BackupEvery, BackupPlan, Deployment, DeploymentStatus, Release, Server, ServerMetric, Site, newest_of,
    oldest_of,
};
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::prelude::*;

/// What the history is made from: a good backup of each site and a reading of each server.
async fn begin() -> laravel::Result<()> {
    db::query!(
        "INSERT INTO backups(team_id, site_id, server_id, storage_connection_id, kind, site_name, domain,
             database_name, actor, status, trigger, public_key, object_key, bytes, started_at, finished_at,
             created_at, updated_at)
         SELECT team_id, id, server_id,
             (SELECT max(id) FROM storage_connections WHERE team_id = sites.team_id),
             'database', name, domain, 'x', 'x', 'succeeded', 'schedule', 'x', 'x', 1, now(), now(), now(), now()
         FROM sites"
    )
    .insert()
    .await?;
    for server in Server::query().get().await? {
        create!(ServerMetric {
            server_id: server.id,
            captured_at: laravel::now(),
            mem_total_bytes: Some(2_048 * 1_024 * 1_024),
        })
        .await?;
    }
    Ok(())
}

async fn run(sql: String) -> laravel::Result<()> {
    db::transaction(async |tx| tx.query(db::AssertSqlSafe(sql)).statement().await).await?;
    Ok(())
}

/// Takes away what the site had in the last 300 days. The others went on.
async fn quiet_down(site: &Site) -> laravel::Result<()> {
    let id = i64::try_from(site.id)?;
    for table in ["site_builds", "backup_restores", "backups", "deployments"] {
        let sql = format!("DELETE FROM {table} WHERE site_id = {id} AND created_at > now() - interval '300 days'");
        run(sql).await?;
    }
    let team = i64::try_from(site.team_id)?;
    db::query!("DELETE FROM audit_logs WHERE team_id = {team} AND created_at > now() - interval '300 days'")
        .delete()
        .await?;
    // An old failure, so that there is a reason to look for.
    db::query!(
        "UPDATE backup_restores SET status = 'failed', error = 'It did not open' WHERE id =
        (SELECT min(id) FROM backup_restores WHERE site_id = {id})"
    )
    .update()
    .await?;
    db::query!("ANALYZE audit_logs, backups, backup_restores, deployments, releases, site_builds, server_metrics")
        .statement()
        .await?;
    Ok(())
}

#[laravel::test]
async fn a_quiet_site_does_not_read_the_history_of_busy_ones(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (_, busy) = support::owner().await?;
    for _ in 0..3 {
        support::site_with_releases(&busy, 0).await?;
    }
    support::s3::connection(&busy, &world.s3.endpoint).await?;
    let (app, owner) = (&world.app, &world.owner);
    db::query!("UPDATE sites SET runtime = 'php'").update().await?;
    begin().await?;
    add_history(10_000).await?;
    let server = Server::find_or_fail(world.site.server_id).await?;
    built_for_long(&server).await?;
    quiet_down(&world.site).await?;
    let mut site = Site::find_or_fail(world.site.id).await?;
    let last = Deployment::query()
        .filter(Deployment::site_id.eq(site.id) & Deployment::status.eq(DeploymentStatus::Succeeded))
        .order_by(Deployment::id.desc())
        .with(Deployment::release)
        .first_or_fail()
        .await?;
    update!(site {
        current_release_id: Some(last.release_id)
    })
    .await?;
    let since = laravel::now().minus(1.days());
    let plan = create!(BackupPlan {
        team_id: site.team_id,
        site_id: site.id,
        storage_connection_id: Some(world.connection.id),
        every: BackupEvery::Daily,
        time_zone: "UTC",
        keep_days: 14,
        failing_since: Some(since.timestamp()),
        test_failing_since: Some(since.timestamp()),
        test_failed_told_at: Some(laravel::now().timestamp()),
    })
    .await?;

    let pages = [
        format!("/sites/{}/backups", site.public_id),
        format!("/sites/{}/build", site.public_id),
        format!("/sites/{}/rollback", site.public_id),
        format!("/deployments/{}", last.public_id),
        "/backups".to_owned(),
        "/backups?view=history".to_owned(),
    ];
    let polls = [
        Poll::open(app, owner, pages[1].clone(), "deploy_news").await,
        Poll::open(app, owner, pages[3].clone(), "release_news").await,
    ];
    let mut watch = Watch::start();
    for visit in 1..=VISITS {
        watch.quiet = visit != 1 && visit != VISITS;
        for page in &pages {
            // It adds up what all backups take.
            let whole = (page == "/backups").then_some("backups");
            let answer = watch
                .check(page, whole, async { Ok(app.get(page).acting_as(owner).await) })
                .await?;
            assert_eq!(answer.status(), 200, "{page}");
        }
        for poll in &polls {
            let name = format!("{} again", poll.path);
            let answer = watch
                .check(&name, None, async { Ok(poll.ask(app, owner).await) })
                .await?;
            assert_eq!(answer.status(), 200, "{name}");
        }
        let because = backup_plans::failing_because(&site, &plan);
        assert_eq!(watch.check("why backups fail", None, because).await?, None);
        let peak = watch.check("memory", None, build_memory::highest_peak(site.id)).await?;
        assert_eq!(peak, Some(88));
        let total = watch
            .check("server memory", None, php_settings::total_memory(&server))
            .await?;
        assert_eq!(total, Some(2_048));
        let going = GoingBack::to(&site, last.release_id);
        assert_eq!(watch.check("going back", None, going).await?.deploys, 0);
        let live = deploy_changes::something_was_live(&last);
        assert!(watch.check("was something live", None, live).await?);
        watch.check("restore tests", None, restore_tests::tell()).await?;
        watch.check("next copy", None, backups::go_on(server.id)).await?;
        let line = async {
            server_builds::next_on(server.id).await;
            Ok(())
        };
        watch.check("builds in line", None, line).await?;
    }
    assert!(watch.problems.is_empty(), "{:#?}", watch.problems);
    Ok(())
}

/// The id decides, whatever the times say. Rows without a site belong to none.
#[laravel::test]
async fn the_newest_rows_of_a_site_are_the_same_as_by_id_alone(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (other, releases) = support::site_with_releases(&world.team, 1).await?;
    let (empty, _) = support::site_with_releases(&world.team, 0).await?;
    let release = Release::factory().for_(Release::site, &world.site).create().await?;
    for _ in 0..4 {
        deployed(&world.site, &release, DeploymentStatus::Succeeded).await?;
        deployed(&other, &releases[0], DeploymentStatus::Succeeded).await?;
    }
    for _ in 0..4 {
        begin().await?;
    }
    // Two equal times, then one that goes back, then none.
    for table in ["deployments", "backups"] {
        let sql = format!(
            "UPDATE {table} SET created_at = CASE place WHEN 3 THEN timestamp '2020-01-01' WHEN 4 THEN NULL
                 ELSE timestamp '2026-01-01' END
             FROM (SELECT id, row_number() OVER (PARTITION BY site_id ORDER BY id) AS place FROM {table}) AS rows
             WHERE rows.id = {table}.id"
        );
        run(sql).await?;
    }
    db::query!("UPDATE backups SET site_id = NULL WHERE id = (SELECT max(id) FROM backups)")
        .update()
        .await?;
    for site in [&world.site, &other, &empty] {
        let plain = || Deployment::query().filter(Deployment::site_id.eq(site.id));
        let newest = plain().order_by(Deployment::id.desc()).pluck(Deployment::id).await?;
        assert_eq!(newest.len(), if site.id == empty.id { 0 } else { 4 });
        let of = || newest_of(Deployment::query(), Deployment::site_id, site.id);
        assert_eq!(of().pluck(Deployment::id).await?, newest);
        assert_eq!(of().value(Deployment::id).await?, newest.first().copied());
        let oldest = oldest_of(Deployment::query(), Deployment::site_id, site.id);
        let mut turned = newest.clone();
        turned.reverse();
        assert_eq!(oldest.pluck(Deployment::id).await?, turned);

        let plain = Backup::query().filter(Backup::site_id.eq(site.id));
        let plain = plain.order_by(Backup::id.desc()).limit(3).pluck(Backup::id).await?;
        let of = newest_of(Backup::query(), Backup::site_id, site.id).limit(3);
        assert_eq!(of.pluck(Backup::id).await?, plain);
    }
    Ok(())
}

/// Two readings can have the same time, and one that Sokmo writes late is not the newest.
#[laravel::test]
async fn the_memory_of_a_server_is_from_the_newest_reading(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 0).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    assert_eq!(php_settings::total_memory(&server).await?, None);
    let now = laravel::now().timestamp();
    for (captured_at, mib) in [(now, 1_024), (now, 2_048), (now.minus(1.hours()), 512)] {
        create!(ServerMetric {
            server_id: server.id,
            captured_at,
            mem_total_bytes: Some(mib * 1_024 * 1_024),
        })
        .await?;
    }
    assert_eq!(php_settings::total_memory(&server).await?, Some(2_048));
    Ok(())
}
