//! The connection to PostgreSQL ends right after a write was saved, before the panel hears so
//! (docs/decisions/0030). What was asked for still happens, once.

use crate::support;

use crate::support::FakeRemote;
use crate::support::backups::{World, sent_request};
use crate::support::lost_answers::{app_that_loses_answers, ready};
use app::actions::{database_programs, php_versions, recovery};
use app::jobs::RunDeployment;
use app::models::{
    AuditLog, BackupStatus, Deployment, DeploymentStatus, PhpChangeState, PhpLeftover, ServerDatabase, SitePhpChange,
    Team,
};
use app::notifications::{
    self, Channel, ChannelKind, ChannelSecrets, DeliverNotification, Delivery, EventType, SiteMonitor,
};
use app::services::jobs::Next;
use laravel::model::create;
use laravel::queue;
use laravel::testing::prelude::*;
use sokmo_engine::FakeRunner;

fn times(runner: &FakeRunner, key: &str) -> usize {
    runner.keys().iter().filter(|ran| *ran == key).count()
}

async fn slack(team: &Team) -> laravel::Result<Channel> {
    let url = "https://hooks.slack.com/services/T0/B0/alerts".to_owned();
    create!(Channel {
        team_id: team.id,
        kind: ChannelKind::Slack,
        name: "Alerts",
        target: "hooks.slack.com/…",
        secrets: (ChannelSecrets::Slack { url }),
        events: vec![EventType::SiteDown],
    })
    .await
}

#[laravel::test(app = app_that_loses_answers)]
async fn a_deploy_starts_and_runs_once(app: Application) -> laravel::Result<()> {
    let proxy = ready(&app).await;
    let (_, releases, deployment, _) = support::queued_deploy(&app).await?;
    let runner = FakeRemote::new().install(&app);
    support::switch_from(&runner, &releases[0].folder());

    proxy.lose_answer_of("update \"deployments\"", "\"started_at\"");
    let job = || RunDeployment {
        deployment: deployment.clone(),
    };
    app.job(job()).await.assert_succeeded();
    proxy.assert_lost();
    // The queue may bring the same job again.
    app.job(job()).await.assert_succeeded();

    assert_eq!(times(&runner, "deploy.switch"), 1);
    let deployment = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(deployment.status, DeploymentStatus::Succeeded);
    Ok(())
}

#[laravel::test(app = app_that_loses_answers)]
async fn two_workers_still_have_one_winner(app: Application) -> laravel::Result<()> {
    let proxy = ready(&app).await;
    let (_, releases, deployment, _) = support::queued_deploy(&app).await?;
    let runner = FakeRemote::new().install(&app);
    support::switch_from(&runner, &releases[0].folder());

    proxy.lose_answer_of("update \"deployments\"", "\"started_at\"");
    let job = || RunDeployment {
        deployment: deployment.clone(),
    };
    let (first, second) = tokio::join!(app.job(job()), app.job(job()));
    first.assert_succeeded();
    second.assert_succeeded();
    proxy.assert_lost();

    assert_eq!(times(&runner, "deploy.switch"), 1);
    Ok(())
}

#[laravel::test(app = app_that_loses_answers)]
async fn a_backup_goes_on(app: Application) -> laravel::Result<()> {
    let proxy = ready(&app).await;
    let world = World::ready(app).await?;
    let backup = world.request().await?;

    proxy.lose_answer_of("update \"backups\"", "\"job_id\"");
    let (runner, started) = world.start(&backup).await?;
    proxy.assert_lost();

    assert!(started);
    let backup = world.latest().await?;
    assert_eq!(backup.status, BackupStatus::Running);
    assert_eq!(times(&runner, "job.start"), 1);
    assert_eq!(sent_request(&runner).id, backup.job_id.unwrap().to_string());
    Ok(())
}

#[laravel::test(app = app_that_loses_answers)]
async fn a_php_version_is_removed_once(app: Application) -> laravel::Result<()> {
    let proxy = ready(&app).await;
    let (_, team) = support::owner().await?;
    let site = support::backups::site(&team).await?;
    let change = create!(SitePhpChange {
        site_id: site.id,
        actor: "Alex",
        from_version: "8.4",
        to_version: "8.5",
        state: PhpChangeState::Failed,
        leftover: Some(PhpLeftover::Queued),
    })
    .await?;
    let runner = support::backups::server("0.14.0");
    let remote = support::backups::remote(&runner);

    proxy.lose_answer_of("update \"site_php_changes\"", "\"removal_job_id\"");
    assert_eq!(Box::pin(php_versions::advance(&remote, change.id)).await?, Next::Ask);
    proxy.assert_lost();

    assert_eq!(times(&runner, "job.start"), 1);
    let change = SitePhpChange::find_or_fail(change.id).await?;
    assert_eq!(sent_request(&runner).id, change.removal_job_id.unwrap().to_string());
    Ok(())
}

#[laravel::test(app = app_that_loses_answers)]
async fn a_database_program_is_installed_once(app: Application) -> laravel::Result<()> {
    let proxy = ready(&app).await;
    let (_, team) = support::owner().await?;
    let site = support::backups::site(&team).await?;
    let added = create!(ServerDatabase {
        server_id: site.server_id,
        kind: "mysql",
        version: "9.7",
        actor: "Alex",
    })
    .await?;
    let runner = support::backups::server("0.15.0");
    let remote = support::backups::remote(&runner);

    proxy.lose_answer_of("update \"server_databases\"", "\"job_id\"");
    assert_eq!(
        Box::pin(database_programs::advance(&remote, added.id)).await?,
        Next::Ask
    );
    proxy.assert_lost();

    assert_eq!(times(&runner, "job.start"), 1);
    let added = ServerDatabase::find_or_fail(added.id).await?;
    assert_eq!(sent_request(&runner).id, added.job_id.unwrap().to_string());
    Ok(())
}

#[laravel::test(app = app_that_loses_answers)]
async fn a_site_that_is_down_is_told_once(app: Application) -> laravel::Result<()> {
    let proxy = ready(&app).await;
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let channel = slack(&team).await?;

    proxy.lose_answer_of("update \"site_monitors\"", "\"down_since\"");
    for _ in 0..5 {
        app.travel(1.minute());
        notifications::observe(&site, 500).await;
    }
    proxy.assert_lost();
    let monitor = SiteMonitor::first_where(SiteMonitor::site_id.eq(site.id)).await?;
    assert!(monitor.unwrap().down_since.is_some());

    // The alert was saved with the state. Its job was not, so the recovery queues it, once.
    for _ in 0..2 {
        app.travel(11.minutes());
        recovery::recover_lost_runs().await?;
        app.travel(1.minute());
        recovery::recover_lost_runs().await?;
        let alerts = Delivery::query()
            .filter(Delivery::channel_id.eq(channel.id))
            .get()
            .await?;
        assert_eq!(alerts.len(), 1);
        let http = laravel::http::client::fake().with("*", "ok");
        for alert in alerts {
            app.job(DeliverNotification { delivery: alert })
                .await
                .assert_succeeded();
        }
        drop(http);
    }
    queue.assert_pushed_times::<DeliverNotification>(1);
    Ok(())
}

#[laravel::test(app = app_that_loses_answers)]
async fn a_new_channel_is_there_once(app: Application) -> laravel::Result<()> {
    let proxy = ready(&app).await;
    let (owner, team) = support::owner().await?;

    proxy.lose_answer_of("insert into \"notification_channels\"", "");
    app.post("/notifications/channels")
        .acting_as(&owner)
        .form([
            ("type", "slack"),
            ("name", "Ops room"),
            ("events[]", "site_down"),
            ("url", "https://hooks.slack.com/services/T0/B0/ops"),
        ])
        .await;
    proxy.assert_lost();

    assert_eq!(Channel::query().filter(Channel::team_id.eq(team.id)).count().await?, 1);
    let lines = AuditLog::query().filter(AuditLog::team_id.eq(team.id)).count().await?;
    assert_eq!(lines, 1);
    Ok(())
}
