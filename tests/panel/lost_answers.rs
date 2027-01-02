//! The connection to PostgreSQL ends right after a write was saved, before the panel hears so
//! (docs/decisions/0030). What was asked for still happens, once.

use crate::support;

use crate::support::FakeRemote;
use crate::support::backups::{World, sent_request};
use crate::support::lost_answers::{app_that_loses_answers, app_without_a_queue, ready};
use app::actions::{backup_plans, database_people, database_programs, php_versions, recovery};
use app::jobs::RunDeployment;
use app::models::{
    AuditLog, BackupDefault, BackupEvery, BackupPlan, BackupRestore, BackupStatus, Deployment, DeploymentStatus,
    LoginAccess, OpenDatabaseLogin, PhpChangeState, PhpLeftover, Server, ServerDatabase, Site, SitePhpChange, Team,
};
use app::notifications::{
    self, Channel, ChannelKind, ChannelSecrets, DeliverNotification, Delivery, EventType, SiteMonitor,
};
use app::services::jobs::Next;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use sokmo_engine::FakeRunner;

const TAKEN_BACK: &str = "\"tries\" = $5";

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
    assert_ne!(Box::pin(php_versions::advance(&remote, change.id)).await?, Next::Over);
    proxy.assert_lost();

    assert_eq!(times(&runner, "job.start"), 1);
    let change = SitePhpChange::find_or_fail(change.id).await?;
    assert_eq!(sent_request(&runner).id, change.removal_job_id.unwrap().to_string());
    Ok(())
}

#[laravel::test(app = app_without_a_queue)]
async fn a_try_that_was_not_sent_is_taken_back_once(app: Application) -> laravel::Result<()> {
    let proxy = ready(&app).await;
    let (_, team) = support::owner().await?;
    let site = support::backups::site(&team).await?;
    let login = create!(OpenDatabaseLogin {
        team_id: team.id,
        server_id: site.server_id,
        domain: &site.domain,
        database: laravel::db::Json(site.database_identity()),
        next_try_at: laravel::now(),
    })
    .await?;

    proxy.lose_answer_of("update \"open_database_logins\"", TAKEN_BACK);
    // The rest of the check needs the queue too.
    let _ = Box::pin(recovery::recover_lost_runs()).await;
    proxy.assert_lost();

    let login = OpenDatabaseLogin::find_or_fail(login.id).await?;
    assert_eq!(login.tries, 0);
    assert!(login.next_try_at <= laravel::now().timestamp());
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
    assert_ne!(
        Box::pin(database_programs::advance(&remote, added.id)).await?,
        Next::Over
    );
    proxy.assert_lost();

    assert_eq!(times(&runner, "job.start"), 1);
    let added = ServerDatabase::find_or_fail(added.id).await?;
    assert_eq!(sent_request(&runner).id, added.job_id.unwrap().to_string());
    Ok(())
}

/// PostgreSQL refuses to give this lock back.
async fn keep_lock(name: &str) -> laravel::Result<()> {
    let refuse = format!(
        "CREATE TRIGGER \"keep {name}\" BEFORE DELETE ON cache_locks FOR EACH ROW
             WHEN (OLD.key LIKE '%{name}') EXECUTE FUNCTION \"keep {name}\"()"
    );
    for sql in [
        format!(
            "CREATE FUNCTION \"keep {name}\"() RETURNS trigger LANGUAGE plpgsql AS $$
                 BEGIN RAISE EXCEPTION 'the lock stays'; END $$"
        ),
        refuse,
    ] {
        laravel::db::default_connection()?
            .query(laravel::db::AssertSqlSafe(sql))
            .statement()
            .await?;
    }
    Ok(())
}

#[laravel::test(app = app_that_loses_answers)]
async fn a_restart_that_worked_says_so(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let runner = FakeRemote::new().install(&app);
    runner.on_key("site.restart", sokmo_engine::FakeResponse::ok().stdout("active"));
    keep_lock(&format!("site:restart:{}", site.id)).await?;

    let restart = async || {
        app.post(format!("/sites/{}/restart", site.public_id))
            .acting_as(&owner)
            .json(serde_json::json!({}))
            .await
    };
    restart().await.assert_redirect();
    assert_eq!(times(&runner, "site.restart"), 2, "web and workers");
    // The lock did stay.
    restart().await.assert_status(422);
    assert_eq!(times(&runner, "site.restart"), 2);
    let entry = serde_json::json!({ "action": "daemon.restart", "result": "succeeded" });
    app.assert_database_has("audit_logs", entry).await;
    Ok(())
}

#[laravel::test(app = app_that_loses_answers)]
async fn the_password_of_a_new_login_is_still_shown(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let (owner, team) = support::owner().await?;
    let site = support::backups::site(&team).await?;
    let remote = support::backups::remote(&support::backups::server("0.15.0"));

    // The lock goes back as the last thing, and the password is in no other place.
    keep_lock(&format!("site:logins:{}", site.id)).await?;
    let made = Box::pin(database_people::add(
        &owner,
        &remote,
        &site,
        "Report",
        LoginAccess::Read,
    ))
    .await;
    assert_eq!(made?.password.len(), 32);

    // The lock ends by itself.
    let second = || Box::pin(database_people::add(&owner, &remote, &site, "Jo", LoginAccess::Read));
    assert!(second().await.is_err());
    app.travel(16.minutes());
    assert_eq!(second().await?.password.len(), 32);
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
    // The recovery also finds messages that other tests left in this database.
    let pushed = queue.pushed::<DeliverNotification>();
    let own = pushed.iter().filter(|job| job.delivery.channel_id == channel.id);
    assert_eq!(own.count(), 1);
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

/// The scheduler gives a new site the plan of the team, while somebody turns that plan off and gives its bucket
/// to a site.
#[laravel::test(app = app_that_loses_answers)]
async fn a_plan_for_new_sites_and_a_site_never_share_a_bucket(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let world = World::ready(app).await?;
    let blog = support::backups::site(&world.team).await?;
    let mut default = create!(BackupDefault {
        team_id: world.team.id,
        storage_connection_id: Some(world.connection.id),
        every: BackupEvery::Daily,
        keep_days: 14_i16,
        time_zone: "UTC",
        chosen_by: "Ada",
    })
    .await?;
    update!(default {
        created_at: laravel::now().minus(1.hour())
    })
    .await?;
    // Nobody can save a plan before this ends, and everybody can read them.
    let (locked, wait) = (tokio::sync::Notify::new(), std::time::Duration::from_millis(1500));
    let hold = laravel::db::transaction(async |_| {
        laravel::db::query!("LOCK TABLE backup_plans IN SHARE MODE")
            .statement()
            .await?;
        locked.notify_one();
        tokio::time::sleep(wait).await;
        Ok(())
    });
    let both = async {
        locked.notified().await;
        let second = async {
            tokio::time::sleep(wait / 3).await;
            default.delete().await?;
            Ok::<_, laravel::Error>(
                world
                    .app
                    .post(format!("/sites/{}/storage", blog.public_id))
                    .acting_as(&world.owner)
                    .json(json!({ "connection": world.connection.public_id }))
                    .await,
            )
        };
        tokio::join!(Box::pin(backup_plans::start_due()), second)
    };
    let (held, (started, attached)) = tokio::join!(hold, both);
    held?;
    started?;
    let plans = BackupPlan::query()
        .filter(BackupPlan::team_id.eq(world.team.id))
        .count()
        .await?;
    assert!(plans > 0);
    attached?.assert_status(422).assert_invalid(&["connection"]);
    Ok(())
}

/// One person gives a bucket to a site while another one sends backups there. Whoever is second hears no,
/// also when both looked before either of them saved.
#[laravel::test(app = app_that_loses_answers)]
async fn a_bucket_is_for_a_site_or_for_backups_and_never_for_both(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let world = World::ready(app).await?;
    let blog = support::backups::site(&world.team).await?;
    let attach = async || {
        world
            .app
            .post(format!("/sites/{}/storage", blog.public_id))
            .acting_as(&world.owner)
            .json(json!({ "connection": world.connection.public_id }))
            .await
    };
    // Nobody can save a backup before this ends, and everybody can read them.
    let (locked, wait) = (tokio::sync::Notify::new(), std::time::Duration::from_millis(1500));
    let hold = laravel::db::transaction(async |_| {
        laravel::db::query!("LOCK TABLE backups IN SHARE MODE")
            .statement()
            .await?;
        locked.notify_one();
        tokio::time::sleep(wait).await;
        Ok(())
    });
    let both = async {
        locked.notified().await;
        let second = async {
            tokio::time::sleep(wait / 3).await;
            attach().await
        };
        tokio::join!(world.request(), second)
    };
    let (held, (backup, attached)) = tokio::join!(hold, both);
    held?;
    backup?;
    attached.assert_status(422).assert_invalid(&["connection"]);
    assert!(
        Site::find_or_fail(blog.id)
            .await?
            .environment
            .is_none_or(|env| !env.contains("AWS_BUCKET"))
    );
    Ok(())
}

/// A deploy takes the server and then the site. A restore that gets in line at that moment waits for it,
/// and neither of them waits for the other one.
#[laravel::test(app = app_that_loses_answers)]
async fn a_restore_and_a_deploy_never_wait_for_each_other(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let world = Box::pin(World::ready(app)).await?;
    let (backup, _) = Box::pin(world.finished()).await?;
    let server = tokio::sync::Notify::new();
    let deploy = laravel::db::transaction(async |_| {
        Server::query()
            .filter(Server::id.eq(world.site.server_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        server.notify_one();
        // Until the restore has taken what it can get, and waits for this.
        let blocked = async || {
            laravel::db::query!(
                "SELECT count(*) FROM pg_stat_activity WHERE pg_backend_pid() = ANY(pg_blocking_pids(pid))"
            )
            .select_as::<(i64,)>()
            .await
        };
        while blocked().await?[0].0 == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        Site::query()
            .filter(Site::id.eq(world.site.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        Ok(())
    });
    let restore = async {
        server.notified().await;
        world
            .app
            .post(format!("/backups/{}/restore", backup.public_id))
            .acting_as(&world.owner)
            .json(json!({}))
            .await
    };
    let both = async { tokio::join!(deploy, restore) };
    let (deployed, answer) = tokio::time::timeout(std::time::Duration::from_secs(20), both)
        .await
        .expect("both end");
    deployed?;
    answer.assert_redirect();
    assert_eq!(
        BackupRestore::query()
            .filter(BackupRestore::backup_id.eq(backup.id))
            .count()
            .await?,
        1
    );
    Ok(())
}

#[laravel::test(app = app_that_loses_answers)]
async fn two_certificate_checks_and_a_lost_commit_tell_once(app: Application) -> laravel::Result<()> {
    use super::certificate_alerts::{answer, certificate, sent, shop, subscribe};
    use app::jobs::LookAtSecurity;

    let proxy = ready(&app).await;
    let _queue = queue::fake();
    let (server, site) = shop(&app).await?;
    subscribe(&site).await?;
    let job = || LookAtSecurity { server_id: server.id };
    proxy.lose_answer_of("INSERT INTO certificate_alerts", "ON CONFLICT");
    for (days, total) in [(7, 1), (90, 2)] {
        answer(&app, json!([certificate(&site, &site.domain, days)]));
        let (first, second) = tokio::join!(app.job(job()), app.job(job()));
        first.assert_succeeded();
        second.assert_succeeded();
        proxy.assert_lost();
        assert_eq!(sent(&site).await?.len(), total);
    }
    Ok(())
}
