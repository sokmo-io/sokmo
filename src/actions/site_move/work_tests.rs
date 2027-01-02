use laravel::db;
use laravel::model::{create, update};
use laravel::testing::prelude::*;

use super::loader_tests::{live, refused};
use super::{Eligibility, load};
use crate::models::{Backup, BackupKind, BackupRestore, BackupStatus, RestoreStatus, SetupStatus, SiteStatus, Team};

#[laravel::test(app = crate::testing::create)]
async fn switches_and_unfinished_restores_hold_the_site(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let site = live(&team).await?;
    let mut restore = create!(BackupRestore {
        team_id: team.id,
        site_id: site.id,
        server_id: site.server_id,
        site_name: &site.name,
        domain: &site.domain,
        database_name: site.database_name(),
        restored_name: "shop_restored",
        actor: "Owner",
        status: RestoreStatus::Switching,
        backup_at: laravel::now(),
        backup_bytes: 100_i64,
    })
    .await?;
    refused(&site, "switch").await?;
    update!(restore {
        finished_at: laravel::now(),
        unsure_since: laravel::now()
    })
    .await?;
    refused(&site, "Check PostgreSQL").await?;
    update!(restore {
        finished_at: None::<laravel::time::Timestamp>,
        unsure_since: None::<laravel::time::Timestamp>,
        status: RestoreStatus::Restoring
    })
    .await?;
    refused(&site, "restore").await?;
    update!(restore {
        status: RestoreStatus::Removed,
        finished_at: laravel::now()
    })
    .await?;
    assert!(matches!(load(&site).await?.site, Eligibility::AskOwner { .. }));
    let id = i64::try_from(restore.id)?;
    db::query!("UPDATE backup_restores SET status = 'new_status', finished_at = NULL WHERE id = {id}")
        .update()
        .await?;
    refused(&site, "restore").await
}

#[laravel::test(app = crate::testing::create)]
async fn running_and_unknown_backups_hold_the_site(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let site = live(&team).await?;
    let mut backup = create!(Backup {
        team_id: team.id,
        site_id: site.id,
        server_id: site.server_id,
        kind: BackupKind::Database,
        site_name: &site.name,
        domain: &site.domain,
        database_name: site.database_name(),
        actor: "Owner",
        status: BackupStatus::Running,
        public_key: "age1",
    })
    .await?;
    refused(&site, "backup").await?;
    update!(backup {
        status: BackupStatus::Unknown
    })
    .await?;
    refused(&site, "backup").await?;
    update!(backup {
        status: BackupStatus::Succeeded,
        finished_at: laravel::now()
    })
    .await?;
    assert!(matches!(load(&site).await?.site, Eligibility::AskOwner { .. }));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_parked_address_rollback_still_holds_the_site(_app: Application) -> laravel::Result<()> {
    use crate::models::{ServerTuning, ServerTuningSite, TunedState, TuningDirection};

    let team = Team::factory().create().await?;
    let site = live(&team).await?;
    let run = create!(ServerTuning {
        server_id: site.server_id,
        direction: TuningDirection::Use,
        actor: "Owner",
    })
    .await?;
    let mut change = create!(ServerTuningSite {
        tuning_id: run.id,
        site_id: Some(site.id),
        name: &site.name,
        state: TunedState::Undoing,
        holds_site: false,
    })
    .await?;
    refused(&site, "put the database address of this site back").await?;
    update!(change {
        state: TunedState::Kept,
        finished_at: laravel::now()
    })
    .await?;
    assert!(matches!(load(&site).await?.site, Eligibility::AskOwner { .. }));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn unfamiliar_site_or_setup_state_needs_a_newer_panel(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    update!(site {
        status: SiteStatus::Unknown
    })
    .await?;
    refused(&site, "Update the panel").await?;
    update!(site {
        status: SiteStatus::Up,
        setup_status: SetupStatus::Unknown
    })
    .await?;
    refused(&site, "Update the panel").await
}
