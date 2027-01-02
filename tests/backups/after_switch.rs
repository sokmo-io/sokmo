use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::support::{backups::site, owner};
use app::actions::restores::site_misses_deploy;
use app::models::{
    BackupRestore, Deployment, DeploymentStatus, DeploymentStep, Release, RestorePurpose, RestoreStatus, Server,
    ServerRole, Site, SiteRedis, StepStatus, Trigger, User,
};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

async fn switched(site: &Site) -> laravel::Result<BackupRestore> {
    create!(BackupRestore {
        team_id: site.team_id,
        site_id: Some(site.id),
        server_id: Some(site.server_id),
        site_name: &site.name,
        domain: &site.domain,
        database_name: site.database_name(),
        restored_name: "shop_restored",
        kept_name: Some("shop_before"),
        actor: "Ada",
        status: RestoreStatus::Live,
        backup_at: laravel::now().minus(4.hours()).timestamp(),
        backup_bytes: 4096_i64,
        ready_at: Some(laravel::now().minus(2.hours()).timestamp()),
        opens_to_people: true,
        switched_at: Some(laravel::now().minus(1.hour()).timestamp()),
    })
    .await
}

async fn deploy(
    site: &Site,
    release: &Release,
    start: Option<Timestamp>,
    end: Timestamp,
) -> laravel::Result<Deployment> {
    let deploy = create!(Deployment {
        team_id: site.team_id,
        site,
        release,
        status: DeploymentStatus::Succeeded,
        trigger: Trigger::Manual,
        actor: "Ada",
        started_at: start,
        finished_at: Some(end),
    })
    .await?;
    for (position, key) in [(1_i16, "download"), (2, "migrate")] {
        create!(deploy.steps() {
            position,
            key,
            label: "A step",
            command: "",
            status: StepStatus::Ok,
            output: if key == "migrate" { "1 migration ran." } else { "" },
        })
        .await?;
    }
    Ok(deploy)
}

async fn backups(app: &Application, user: &User, site: &Site) -> serde_json::Value {
    let page = app.get(format!("/sites/{}/backups", site.public_id)).acting_as(user);
    let page = Box::pin(page.into_future()).await;
    page.assert_ok().assert_inertia().page().props["backups"].clone()
}

async fn missed_migration() -> laravel::Result<(User, Site, Release, BackupRestore, Deployment)> {
    let (user, team) = owner().await?;
    let mut shop = site(&team).await?;
    let release = Release::factory().for_(Release::site, &shop).create().await?;
    update!(shop {
        current_release: &release
    })
    .await?;
    let restore = switched(&shop).await?;
    let start = laravel::now().minus(3.hours()).timestamp();
    let ran = deploy(&shop, &release, Some(start), restore.ready_at.unwrap()).await?;
    Ok((user, shop, release, restore, ran))
}

async fn no_changes(site: &Site, release: &Release, after: &Deployment) -> laravel::Result<()> {
    let start = after.finished_at.unwrap();
    let later = deploy(site, release, Some(start), start.plus(1.minute())).await?;
    let migration = later.steps().filter(DeploymentStep::key.eq("migrate"));
    update!(migration {
        output: "Nothing to migrate."
    })
    .await?;
    Ok(())
}

#[laravel::test]
async fn a_rebuild_keeps_the_migrations_of_the_same_commit(app: Application) -> laravel::Result<()> {
    let (user, mut shop, release, _, ran) = missed_migration().await?;
    let rebuilt = create!(Release {
        site: &shop,
        sha: &release.sha,
        build_id: Some(2_u64),
        built_here: true,
        message: "Built again",
        path: format!("{}/releases/again", shop.base_dir()),
    })
    .await?;
    no_changes(&shop, &rebuilt, &ran).await?;
    update!(shop {
        current_release: &rebuilt
    })
    .await?;
    assert_eq!(backups(&app, &user, &shop).await["deploy_again"], true);
    Ok(())
}

#[laravel::test]
async fn deploys_without_a_migration_are_not_read(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (_, shop, release, restore, ran) = missed_migration().await?;
    for _ in 0..70 {
        no_changes(&shop, &release, &ran).await?;
    }
    let count = Arc::new(AtomicUsize::new(0));
    let heard = Arc::clone(&count);
    laravel::db::listen(move |_| {
        heard.fetch_add(1, Ordering::SeqCst);
    });
    assert!(site_misses_deploy(std::slice::from_ref(&restore)).await?);
    // One read for a deploy after the switch, and one for the migrations before it.
    assert_eq!(count.load(Ordering::SeqCst), 2);
    Ok(())
}

#[laravel::test]
async fn switching_twice_needs_a_successful_deploy_during_the_first_use(app: Application) -> laravel::Result<()> {
    let (user, shop, release, mut restore, _) = missed_migration().await?;
    let first = laravel::now().minus(110.minutes()).timestamp();
    let back = laravel::now().minus(80.minutes()).timestamp();
    update!(restore {
        away_from: Some(first),
        away_until: Some(back)
    })
    .await?;
    let asks = async || backups(&app, &user, &shop).await["deploy_again"].clone();
    assert_eq!(asks().await, true);

    let start = laravel::now().minus(100.minutes()).timestamp();
    let end = laravel::now().minus(90.minutes()).timestamp();
    let mut earlier = deploy(&shop, &release, Some(start), end).await?;
    update!(earlier {
        status: DeploymentStatus::Failed
    })
    .await?;
    assert_eq!(asks().await, true);
    update!(earlier {
        status: DeploymentStatus::Succeeded
    })
    .await?;
    assert_eq!(asks().await, false);

    let start = laravel::now().minus(75.minutes()).timestamp();
    let end = laravel::now().minus(65.minutes()).timestamp();
    deploy(&shop, &release, Some(start), end).await?;
    assert_eq!(asks().await, true);
    Ok(())
}

#[laravel::test]
async fn a_build_can_start_before_the_backup_and_migrate_after_it(app: Application) -> laravel::Result<()> {
    let (user, shop, _, restore, mut ran) = missed_migration().await?;
    let asks = async || backups(&app, &user, &shop).await["deploy_again"].clone();
    update!(ran {
        started_at: Some(laravel::now().minus(5.hours()).timestamp())
    })
    .await?;
    assert_eq!(asks().await, false);
    let migration = || ran.steps().filter(DeploymentStep::key.eq("migrate"));
    update!(migration() { started_at: Some(restore.backup_at) }).await?;
    assert_eq!(asks().await, false);
    update!(migration() { started_at: Some(laravel::now().minus(3.hours()).timestamp()) }).await?;
    assert_eq!(asks().await, true);
    Ok(())
}

#[laravel::test]
async fn an_automatic_rollback_leaves_finished_migrations_behind(app: Application) -> laravel::Result<()> {
    let (user, shop, _, _, mut ran) = missed_migration().await?;
    update!(ran {
        status: DeploymentStatus::RolledBack
    })
    .await?;
    assert_eq!(backups(&app, &user, &shop).await["deploy_again"], true);
    Ok(())
}

#[laravel::test]
async fn a_failed_step_counts_only_finished_migrations(app: Application) -> laravel::Result<()> {
    let (user, shop, _, _, mut ran) = missed_migration().await?;
    update!(ran {
        status: DeploymentStatus::Failed
    })
    .await?;
    let migration = || ran.steps().filter(DeploymentStep::key.eq("migrate"));
    update!(migration() {
        status: StepStatus::Failed,
        output: "2026_12_20_101500_create_cards_table ... 3ms DONE\nartisan optimize failed",
    })
    .await?;
    assert_eq!(backups(&app, &user, &shop).await["deploy_again"], true);
    update!(migration() { output: "Migrating `create_cards`..." }).await?;
    assert_eq!(backups(&app, &user, &shop).await["deploy_again"], false);
    Ok(())
}

#[laravel::test]
async fn an_unfamiliar_restore_hides_the_earlier_reminder(app: Application) -> laravel::Result<()> {
    let (user, shop, _, mut restore, _) = missed_migration().await?;
    update!(restore {
        status: RestoreStatus::Removed,
        finished_at: Some(laravel::now().timestamp())
    })
    .await?;
    assert_eq!(backups(&app, &user, &shop).await["deploy_again"], true);
    super::restore_names::unfamiliar_restore(&shop).await?;
    let page = backups(&app, &user, &shop).await;
    assert_eq!(page["tests"]["unknown_restore"], true);
    assert_eq!(page["deploy_again"], false);
    Ok(())
}

#[laravel::test]
async fn the_reminder_survives_reload_and_removal_until_a_new_deploy_succeeds(app: Application) -> laravel::Result<()> {
    let (user, team) = owner().await?;
    let mut shop = site(&team).await?;
    let release = Release::factory().for_(Release::site, &shop).create().await?;
    update!(shop {
        current_release_id: Some(release.id)
    })
    .await?;
    let mut restore = switched(&shop).await?;
    let asks = async || backups(&app, &user, &shop).await["deploy_again"].clone();
    assert_eq!(asks().await, json!(false));

    let before = laravel::now().minus(3.hours()).timestamp();
    deploy(&shop, &release, Some(before), restore.ready_at.unwrap()).await?;
    assert_eq!(asks().await, json!(true));
    assert_eq!(asks().await, json!(true));
    let now = laravel::now().timestamp();
    update!(restore {
        status: RestoreStatus::Removed,
        finished_at: Some(now)
    })
    .await?;
    assert_eq!(asks().await, json!(true));

    let mut later = deploy(&shop, &release, Some(before), now).await?;
    assert_eq!(asks().await, json!(true));
    update!(later {
        started_at: None::<Timestamp>
    })
    .await?;
    assert_eq!(asks().await, json!(true));
    update!(later {
        started_at: Some(laravel::now().minus(1.minute()).timestamp()),
        status: DeploymentStatus::Failed
    })
    .await?;
    assert_eq!(asks().await, json!(true));
    let id = i64::try_from(later.id)?;
    laravel::db::query!("UPDATE deployments SET status = 'dreaming' WHERE id = {id}")
        .update()
        .await?;
    assert_eq!(asks().await, json!(true));
    update!(later {
        status: DeploymentStatus::Succeeded
    })
    .await?;
    let migration = || later.steps().filter(DeploymentStep::key.eq("migrate"));
    update!(migration() { status: StepStatus::Skipped, output: "" }).await?;
    assert_eq!(asks().await, json!(true));
    update!(migration() { status: StepStatus::Ok, output: "No pending migrations found." }).await?;
    assert_eq!(asks().await, json!(false));
    Ok(())
}

#[laravel::test]
async fn a_migration_of_an_earlier_release_counts_and_nothing_else(app: Application) -> laravel::Result<()> {
    let (user, mut shop, _, _, mut ran) = missed_migration().await?;
    let later = Release::factory().for_(Release::site, &shop).create().await?;
    no_changes(&shop, &later, &ran).await?;
    update!(shop {
        current_release: &later
    })
    .await?;
    let asks = async || backups(&app, &user, &shop).await["deploy_again"].clone();
    assert_eq!(asks().await, json!(true));
    update!(ran {
        status: DeploymentStatus::Failed
    })
    .await?;
    assert_eq!(asks().await, json!(true));
    let migration = || ran.steps().filter(DeploymentStep::key.eq("migrate"));
    update!(migration() { output: "Nothing to migrate." }).await?;
    assert_eq!(asks().await, json!(false));
    update!(migration() { output: "", status: StepStatus::Skipped }).await?;
    assert_eq!(asks().await, json!(false));
    Ok(())
}

#[laravel::test]
async fn restore_preview_needs_a_ready_copy_kept_for_a_person(app: Application) -> laravel::Result<()> {
    let (user, team) = owner().await?;
    let shop = site(&team).await?;
    let mut restore = switched(&shop).await?;
    let shown = async || backups(&app, &user, &shop).await["restore"].clone();
    assert_eq!(shown().await["can_preview"], false);
    update!(restore {
        status: RestoreStatus::Ready,
        switched_at: None::<Timestamp>,
        kept_name: None::<String>,
    })
    .await?;
    assert_eq!(shown().await["can_preview"], true);
    update!(restore {
        status: RestoreStatus::Recovered
    })
    .await?;
    assert_eq!(shown().await["can_preview"], false);
    update!(restore {
        status: RestoreStatus::Ready,
        ready_at: None::<Timestamp>,
    })
    .await?;
    assert_eq!(shown().await["can_preview"], false);
    for purpose in [RestorePurpose::WeeklyTest, RestorePurpose::TestNow] {
        update!(restore {
            purpose,
            ready_at: Some(laravel::now().timestamp())
        })
        .await?;
        assert!(shown().await.is_null());
    }
    Ok(())
}

#[laravel::test]
async fn restore_preview_needs_postgresql_and_a_recent_agent(app: Application) -> laravel::Result<()> {
    let (user, team) = owner().await?;
    let mut shop = site(&team).await?;
    let mut restore = switched(&shop).await?;
    update!(restore {
        status: RestoreStatus::Ready,
        switched_at: None::<Timestamp>,
        kept_name: None::<String>,
    })
    .await?;
    let shown = async |site: &Site| backups(&app, &user, site).await["restore"]["can_preview"].clone();
    // Made before its agent was updated, so it stayed closed.
    for opens_to_people in [false, true] {
        update!(restore { opens_to_people }).await?;
        assert_eq!(shown(&shop).await, opens_to_people);
    }
    for kind in ["mysql", "mariadb"] {
        update!(shop { database_kind: kind }).await?;
        assert_eq!(shown(&shop).await, false);
    }
    let mut host = Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::Database)
        .await?;
    update!(host { ssh_user: "sokmo" }).await?;
    update!(shop {
        database: "server",
        database_kind: "postgresql",
        database_server_id: Some(host.id),
        database_network: Some("private"),
    })
    .await?;
    update!(restore {
        server_id: Some(host.id)
    })
    .await?;
    for (version, open) in [(15, false), (16, true), (18, true)] {
        update!(host {
            postgres_version: version
        })
        .await?;
        assert_eq!(shown(&shop).await, open);
    }
    update!(shop {
        database_login_open: true
    })
    .await?;
    assert_eq!(shown(&shop).await, false);
    update!(shop {
        database_login_open: false
    })
    .await?;
    assert_eq!(shown(&shop).await, true);
    // The database server was told to close its way, and its answer was lost.
    update!(shop {
        database_login_unsure: true
    })
    .await?;
    assert_eq!(shown(&shop).await, false);
    update!(shop {
        database_login_unsure: false
    })
    .await?;
    // The site was being deleted, and the database server had closed its way already.
    update!(shop {
        database_network: None::<String>
    })
    .await?;
    assert_eq!(shown(&shop).await, false);
    Ok(())
}

#[laravel::test]
async fn the_switch_dialog_knows_only_about_confirmed_redis(app: Application) -> laravel::Result<()> {
    let (user, team) = owner().await?;
    let shop = site(&team).await?;
    let mut restore = switched(&shop).await?;
    update!(restore {
        status: RestoreStatus::Ready,
        switched_at: None::<Timestamp>,
        kept_name: None::<String>,
    })
    .await?;
    let warned = async || backups(&app, &user, &shop).await["restore"]["has_redis"].clone();
    assert_eq!(warned().await, json!(false));
    let mut redis = create!(SiteRedis {
        site_id: shop.id,
        limit_mb: 64
    })
    .await?;
    assert_eq!(warned().await, json!(false));
    update!(redis { version: Some("9.0.1") }).await?;
    assert_eq!(warned().await, json!(true));
    update!(redis { unsure: true }).await?;
    assert_eq!(warned().await, json!(false));
    Ok(())
}
