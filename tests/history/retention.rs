use crate::support;

use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use app::actions::deployments::{deploy_target, rollback_target};
use app::actions::retention::delete_old_history;
use app::http::resources::AuditTarget;
use app::models::{
    ActorType, AuditLog, Backup, BackupStatus, Deployment, DeploymentStatus, DeploymentStep, GitHubDelivery,
    PushDecision, Release, Site, SiteIncident, SitePush, StepStatus, Team,
};
use app::seeders;
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use tracing::instrument::WithSubscriber as _;
use tracing::span;

/// The oldest moment a year of history still covers.
fn year_ago() -> Timestamp {
    laravel::now().minus(1.year()).timestamp()
}

/// `count` finished deployments of the release, a minute apart; the last one was made at `newest`.
async fn deployments(site: &Site, release: &Release, count: i64, newest: Timestamp) -> laravel::Result<Vec<u64>> {
    let (team_id, site_id) = (i64::try_from(site.team_id)?, i64::try_from(site.id)?);
    let release_id = i64::try_from(release.id)?;
    let ids: Vec<(i64,)> = db::query!(
        "INSERT INTO deployments (team_id, site_id, release_id, trigger, actor, status, created_at, updated_at)
         SELECT {team_id}, {site_id}, {release_id}, 'manual', 'Test', 'succeeded', made_at, made_at
         FROM (SELECT {newest}::timestamptz - n * interval '1 minute' AS made_at
               FROM generate_series({count} - 1, 0, -1) AS n) AS times
         RETURNING id"
    )
    .select_as()
    .await?;
    Ok(ids.into_iter().map(|(id,)| id.unsigned_abs()).collect())
}

async fn mark(id: u64, status: DeploymentStatus) -> laravel::Result<()> {
    update!(Deployment::query().filter(Deployment::id.eq(id)) { status }).await?;
    Ok(())
}

async fn left(site: &Site) -> laravel::Result<Vec<u64>> {
    site.deployments().order_by(Deployment::id).pluck(Deployment::id).await
}

async fn targets(site: &Site) -> laravel::Result<(Option<u64>, Option<u64>)> {
    let (deploy, rollback) = (deploy_target(site).await?, rollback_target(site).await?);
    Ok((deploy.map(|release| release.id), rollback.map(|release| release.id)))
}

async fn log(team: &Team, target: &str, at: Timestamp) -> laravel::Result<AuditLog> {
    create!(AuditLog {
        team_id: team.id,
        actor_type: ActorType::Sokmo,
        actor_name: "Sokmo",
        action: "server.update",
        target,
        result: "succeeded",
        created_at: at,
    })
    .await
}

#[laravel::test]
async fn diary_entries_of_every_team_are_kept_for_a_year(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (_, first) = support::owner().await?;
    let (_, second) = support::owner().await?;
    for team in [&first, &second] {
        log(team, "outside", year_ago().minus(1.second())).await?;
        log(team, "inside", year_ago()).await?;
        log(team, "today", laravel::now().timestamp()).await?;
    }

    for _ in 0..2 {
        delete_old_history().await?;
        for team in [&first, &second] {
            let targets: Vec<String> = AuditLog::query()
                .filter(AuditLog::team_id.eq(team.id))
                .order_by(AuditLog::id)
                .pluck(AuditLog::target)
                .await?;
            assert_eq!(targets, ["inside", "today"]);
        }
    }
    Ok(())
}

#[laravel::test]
async fn github_deliveries_are_kept_for_thirty_days(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let cutoff = laravel::now().minus(30.days()).timestamp();
    for (delivery_id, at) in [("outside", cutoff.minus(1.second())), ("inside", cutoff)] {
        create!(GitHubDelivery {
            delivery_id,
            event: "push",
            created_at: at,
        })
        .await?;
    }

    for _ in 0..2 {
        delete_old_history().await?;
        let kept: Vec<String> = GitHubDelivery::query().pluck(GitHubDelivery::delivery_id).await?;
        assert_eq!(kept, ["inside"]);
    }
    Ok(())
}

#[laravel::test]
async fn pushes_are_kept_for_thirty_days(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let cutoff = laravel::now().minus(30.days()).timestamp();
    for (delivery_id, at) in [("outside", cutoff.minus(1.second())), ("inside", cutoff)] {
        create!(SitePush {
            site_id: site.id,
            delivery_id,
            ref_name: "main",
            decision: PushDecision::OtherBranch,
            received_at: at,
        })
        .await?;
    }

    for _ in 0..2 {
        delete_old_history().await?;
        let kept: Vec<String> = SitePush::query().pluck(SitePush::delivery_id).await?;
        assert_eq!(kept, ["inside"]);
    }
    Ok(())
}

#[laravel::test]
async fn each_site_keeps_its_last_fifty_deployments_whatever_their_age(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (_, other_team) = support::owner().await?;
    let (busy, releases) = support::site_with_releases(&team, 1).await?;
    let (neighbor, neighbor_releases) = support::site_with_releases(&team, 1).await?;
    let (quiet, quiet_releases) = support::site_with_releases(&other_team, 1).await?;
    let old = laravel::now().minus(3.years()).timestamp();
    let ids = deployments(&busy, &releases[0], 51, old).await?;
    let neighbor_ids = deployments(&neighbor, &neighbor_releases[0], 50, old).await?;
    let quiet_ids = deployments(&quiet, &quiet_releases[0], 49, old).await?;
    for id in [ids[0], ids[1]] {
        let id = i64::try_from(id)?;
        db::query!(
            "INSERT INTO deployment_steps (deployment_id, position, key, label, command) VALUES ({id}, 1, 'switch', '', '')"
        )
        .insert()
        .await?;
    }
    let entry = create!(AuditLog {
        team_id: team.id,
        actor_type: ActorType::Sokmo,
        actor_name: "Sokmo",
        action: "deploy",
        target: &busy.domain,
        result: "succeeded",
        meta: json!({ "deployment_id": ids[0] }),
    })
    .await?;
    assert!(
        AuditTarget::resolve(team.id, std::slice::from_ref(&entry)).await?[0]
            .target_url
            .is_some()
    );

    for _ in 0..2 {
        delete_old_history().await?;
        assert_eq!(left(&busy).await?, ids[1..]);
        assert_eq!(left(&neighbor).await?, neighbor_ids);
        assert_eq!(left(&quiet).await?, quiet_ids);
        app.assert_database_count("deployment_steps", 1).await;
        app.assert_database_count("releases", 3).await;
    }
    // The Diary entry stays. Its deploy page is gone, so it leads to the site.
    app.assert_model_exists(&entry).await;
    let target = &AuditTarget::resolve(team.id, &[entry]).await?[0];
    assert_eq!(target.target_type, Some("deployment"));
    assert_eq!(target.target_url, Some(format!("/sites/{}", busy.public_id)));
    Ok(())
}

#[laravel::test]
async fn deployments_beyond_the_last_fifty_are_kept_for_a_year(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (_, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    // Two made at the cutoff and a minute before it, then 50 newer ones.
    let ids = deployments(&site, &releases[0], 2, year_ago()).await?;
    deployments(&site, &releases[0], 50, laravel::now().timestamp()).await?;

    delete_old_history().await?;

    let kept = left(&site).await?;
    assert_eq!(kept.len(), 51);
    assert_eq!(kept[0], ids[1]);
    Ok(())
}

#[laravel::test]
async fn an_unfinished_deployment_is_never_deleted(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    let old = laravel::now().minus(3.years()).timestamp();
    let ids = deployments(&site, &releases[0], 54, old).await?;
    mark(ids[0], DeploymentStatus::Running).await?;
    mark(ids[2], DeploymentStatus::Queued).await?;

    delete_old_history().await?;

    let mut expected = vec![ids[0], ids[2]];
    expected.extend(&ids[4..]);
    assert_eq!(left(&site).await?, expected);

    mark(ids[0], DeploymentStatus::Failed).await?;
    delete_old_history().await?;
    assert_eq!(left(&site).await?, expected[1..]);
    Ok(())
}

#[laravel::test]
async fn deploy_and_rollback_targets_survive(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 3).await?;
    let [healthy, current, failed] = &releases[..] else {
        unreachable!()
    };
    update!(site {
        current_release: current
    })
    .await?;
    let old = laravel::now().minus(3.years()).timestamp();
    let healthy_ids = deployments(&site, healthy, 2, old).await?;
    let failed_ids = deployments(&site, failed, 2, old).await?;
    mark(failed_ids[1], DeploymentStatus::Failed).await?;
    let recent = deployments(&site, current, 50, laravel::now().timestamp()).await?;
    assert_eq!(targets(&site).await?, (Some(current.id), Some(healthy.id)));

    delete_old_history().await?;

    assert_eq!(left(&site).await?.len(), 2 + recent.len());
    assert_eq!(left(&site).await?[..2], [healthy_ids[1], failed_ids[1]]);
    assert_eq!(targets(&site).await?, (Some(current.id), Some(healthy.id)));
    Ok(())
}

#[laravel::test]
async fn a_rollback_that_never_began_keeps_the_deploy_before_it(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 2).await?;
    let [healthy, current] = &releases[..] else {
        unreachable!()
    };
    update!(site {
        current_release: current
    })
    .await?;
    let old = laravel::now().minus(3.years()).timestamp();
    let ids = deployments(&site, healthy, 3, old).await?;
    let never_began = async |id: u64| {
        mark(id, DeploymentStatus::Failed).await?;
        create!(DeploymentStep {
            deployment_id: id,
            position: 1,
            key: "switch",
            label: "Switch",
            command: "",
            status: StepStatus::Failed,
            duration_ms: 0
        })
        .await
    };
    never_began(ids[2]).await?;
    deployments(&site, current, 50, laravel::now().timestamp()).await?;
    assert_eq!(targets(&site).await?, (Some(current.id), Some(healthy.id)));

    delete_old_history().await?;

    assert_eq!(left(&site).await?[..2], ids[1..]);
    assert_eq!(targets(&site).await?, (Some(current.id), Some(healthy.id)));

    // Without any run that began, the last one stays, and what is old still goes.
    never_began(ids[1]).await?;
    delete_old_history().await?;
    assert_eq!(left(&site).await?[..1], ids[2..]);
    assert_eq!(left(&site).await?.len(), 51);
    Ok(())
}

/// Keeps what the clean-up logs as an error, because it goes on with the next table.
#[derive(Clone, Default)]
struct CleanupErrors(Arc<Mutex<String>>);

impl tracing::Subscriber for CleanupErrors {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.target() == "app::actions::retention" && metadata.level() == &tracing::Level::ERROR
    }
    fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }
    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
    fn enter(&self, _: &span::Id) {}
    fn exit(&self, _: &span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut errors = self.0.lock().unwrap();
        event.record(&mut |field: &tracing::field::Field, value: &dyn std::fmt::Debug| {
            write!(errors, "{field}={value:?} ").unwrap();
        });
        errors.push('\n');
    }
}

/// Cleans up, and returns the tables that failed with their reasons.
async fn cleanup_errors() -> laravel::Result<String> {
    let errors = CleanupErrors::default();
    // With only one listener, a parallel test can disable a log line for both tests on its first use.
    let _second = tracing::Dispatch::new(CleanupErrors::default());
    delete_old_history().with_subscriber(errors.clone()).await?;
    Ok(errors.0.lock().unwrap().clone())
}

async fn deliveries(old: Timestamp) -> laravel::Result<()> {
    db::query!(
        "INSERT INTO github_deliveries (delivery_id, event, created_at, updated_at)
         SELECT n::text, 'push', {old}, {old} FROM generate_series(1, 10001) AS n"
    )
    .insert()
    .await?;
    Ok(())
}

/// PostgreSQL counted no deployments in a table that still has the pages of removed ones, and then many came. Other
/// tests leave such pages too. A plan for one row must not search all of them again for each row.
#[laravel::test]
async fn a_large_first_run_deletes_everything_in_batches(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    let old = laravel::now().minus(3.years()).timestamp();
    deployments(&site, &releases[0], 2_050, old).await?;
    site.deployments().delete().await?;
    deliveries(old).await?;
    GitHubDelivery::query().delete().await?;
    db::query!(
        "ANALYZE sites, releases, deployments, deployment_steps, deployment_changes, site_builds, github_deliveries"
    )
    .statement()
    .await?;
    let ids = deployments(&site, &releases[0], 2_050, old).await?;
    let team_id = i64::try_from(team.id)?;
    db::query!(
        "INSERT INTO audit_logs (team_id, actor_type, actor_name, action, target, result, created_at, updated_at)
         SELECT {team_id}, 'sokmo', 'Sokmo', 'server.update', 'web', 'succeeded', {old}, {old}
         FROM generate_series(1, 2001)"
    )
    .insert()
    .await?;
    deliveries(old).await?;

    db::query!("SET LOCAL statement_timeout = '1s'").statement().await?;
    assert_eq!(cleanup_errors().await?, "");

    assert_eq!(left(&site).await?, ids[2_000..]);
    app.assert_database_count("audit_logs", 0).await;
    app.assert_database_count("github_deliveries", 0).await;
    Ok(())
}

#[laravel::test]
async fn ended_incidents_go_when_no_status_page_shows_them(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let days_ago = |days: i64| laravel::now().minus(days.days()).timestamp();
    for (title, ended_at) in [
        ("old", Some(days_ago(91))),
        ("recent", Some(days_ago(89))),
        ("open", None),
    ] {
        create!(SiteIncident {
            site_id: site.id,
            title,
            started_at: days_ago(200),
            ended_at,
        })
        .await?;
    }

    delete_old_history().await?;

    let kept = SiteIncident::query()
        .order_by(SiteIncident::id)
        .pluck(SiteIncident::title)
        .await?;
    assert_eq!(kept, [Some("recent".to_owned()), Some("open".to_owned())]);
    Ok(())
}

#[laravel::test]
async fn a_table_that_fails_does_not_stop_the_others(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    let old = laravel::now().minus(3.years()).timestamp();
    deployments(&site, &releases[0], 51, old).await?;
    create!(GitHubDelivery {
        delivery_id: "old",
        event: "push",
        created_at: old,
    })
    .await?;
    db::query!("ALTER TABLE audit_logs RENAME TO unavailable_audit_logs")
        .statement()
        .await?;

    let errors = cleanup_errors().await?;
    assert!(errors.contains("audit_logs"), "{errors:?}");

    assert_eq!(left(&site).await?.len(), 50);
    app.assert_database_count("github_deliveries", 0).await;
    Ok(())
}

#[laravel::test]
async fn history_keeps_the_last_result_for_old_folders_and_active_targets(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (site, mut releases) = support::site_with_releases(&team, 8).await?;
    let old = laravel::now().minus(3.years()).timestamp();
    let mut restored = releases.remove(0);
    update!(restored { kept_position: 2i32 }).await?;
    let kept = deployments(&site, &restored, 1, old).await?[0];
    let pending = deployments(&site, &releases[0], 1, old).await?[0];
    let previous = deployments(&site, &releases[1], 1, old).await?[0];
    let mut pruned = releases.remove(2);
    update!(pruned {
        kept_position: None::<i32>
    })
    .await?;
    let gone = deployments(&site, &pruned, 1, old).await?[0];
    let active = deployments(&site, &releases[0], 1, old).await?[0];
    update!(Deployment::query().filter(Deployment::id.eq(active)) {
        status: DeploymentStatus::Running,
        previous_release_id: Some(releases[1].id),
    })
    .await?;
    deployments(&site, &releases[5], 50, laravel::now().timestamp()).await?;
    delete_old_history().await?;
    let ids = left(&site).await?;
    assert!(!ids.contains(&gone));
    for id in [kept, pending, previous, active] {
        assert!(ids.contains(&id));
    }
    assert_eq!(rollback_target(&site).await?.unwrap().id, restored.id);
    Ok(())
}

#[allow(dead_code)]
#[path = "../../database/migrations/2026_12_22_000132_identify_release_builds.rs"]
mod release_builds;

#[laravel::test]
async fn an_upgrade_keeps_old_paths_and_a_poll_corrects_the_initial_list(_app: Application) -> laravel::Result<()> {
    use app::actions::releases;
    use app::services::remote::Remote;
    use sokmo_engine::FakeResponse;

    let (_, team) = support::owner().await?;
    let (mut site, rows) = support::site_with_releases(&team, 7).await?;
    update!(site {
        current_release: &rows[0]
    })
    .await?;
    update!(Release::query().filter(Release::site_id.eq(site.id)) { kept_position: None::<i32> }).await?;
    deployments(&site, &rows[1], 1, laravel::now().timestamp()).await?;
    db::transaction(async |tx| release_builds::backfill(tx).await).await?;
    let kept = releases::kept(&site).await?;
    assert_eq!(kept[0].folder(), rows[0].sha);
    assert_eq!(kept[0].path, rows[0].path);
    assert_eq!(rollback_target(&site).await?.unwrap().id, rows[1].id);

    let server = app::models::Server::find_or_fail(site.server_id).await?;
    let remote = support::FakeRemote::new();
    remote.runner.on_key(
        "site.releases",
        FakeResponse::ok()
            .stdout(format!("site {}", site.id))
            .stdout(rows[0].folder()),
    );
    let connection = remote.connect(&server).await?;
    Box::pin(releases::poll(&connection, std::slice::from_ref(&site))).await?;
    assert_eq!(releases::kept(&site).await?.len(), 5);

    let remote = support::FakeRemote::new();
    remote.runner.on_key(
        "site.releases",
        FakeResponse::ok()
            .stdout(format!("site {}", site.id))
            .stdout(rows[0].folder())
            .stdout(rows[2].folder())
            .stdout("end"),
    );
    let connection = remote.connect(&server).await?;
    Box::pin(releases::poll(&connection, std::slice::from_ref(&site))).await?;
    let kept = releases::kept(&site).await?;
    assert_eq!(kept.iter().map(|r| r.id).collect::<Vec<_>>(), [rows[0].id, rows[2].id]);
    assert!(rollback_target(&site).await?.is_none());
    Ok(())
}

#[laravel::test]
async fn a_release_goes_when_nothing_needs_it_any_more(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (_, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 6).await?;
    let old = year_ago().minus(1.second());
    let ids: Vec<u64> = releases.iter().map(|release| release.id).collect();
    Deployment::query()
        .filter(Deployment::site_id.eq(site.id))
        .delete()
        .await?;
    update!(Release::query().filter(Release::site_id.eq(site.id)) { created_at: old, kept_position: None::<i32> })
        .await?;
    // The live one, one with files on the server, one with a deploy, one to go back to, and a new one.
    update!(site {
        current_release_id: Some(ids[0])
    })
    .await?;
    update!(Release::query().filter(Release::id.eq(ids[1])) { kept_position: Some(1) }).await?;
    let deployed = deployments(&site, &releases[2], 1, laravel::now().timestamp()).await?;
    update!(Deployment::query().filter(Deployment::id.is_in(deployed)) { previous_release_id: Some(ids[3]) }).await?;
    update!(Release::query().filter(Release::id.eq(ids[4])) { created_at: year_ago() }).await?;

    for _ in 0..2 {
        delete_old_history().await?;
        let left: Vec<u64> = site.releases().order_by(Release::id).pluck(Release::id).await?;
        assert_eq!(left, ids[..5]);
    }
    Ok(())
}

#[laravel::test]
async fn failed_backups_go_after_a_year_and_good_ones_stay(app: Application) -> laravel::Result<()> {
    support::owner().await?;
    seeders::fleet::load().await?;
    app.freeze_second();
    let old = year_ago().minus(1.second());
    let ids: Vec<u64> = Backup::query()
        .filter(Backup::status.eq(BackupStatus::Succeeded))
        .order_by(Backup::id)
        .limit(5)
        .pluck(Backup::id)
        .await?;
    Backup::query()
        .filter(Backup::id.is_not_in(ids.clone()))
        .delete()
        .await?;
    update!(Backup::query() { created_at: old }).await?;
    for (id, status, upload_open) in [
        (ids[1], BackupStatus::Failed, false),
        (ids[2], BackupStatus::Stopped, false),
        (ids[3], BackupStatus::Failed, true),
    ] {
        update!(Backup::query().filter(Backup::id.eq(id)) { status, upload_open }).await?;
    }
    update!(Backup::query().filter(Backup::id.eq(ids[4])) { status: BackupStatus::Failed, created_at: year_ago() })
        .await?;

    delete_old_history().await?;

    let left: Vec<u64> = Backup::query().order_by(Backup::id).pluck(Backup::id).await?;
    assert_eq!(left, [ids[0], ids[3], ids[4]]);
    Ok(())
}
