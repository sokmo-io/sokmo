use app::actions::{after_restore, recovery};
use app::jobs::ChangeDatabasePassword;
use app::models::{PasswordChangeState, SetupStatus, Site, SitePasswordChange};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::{db, queue};

use crate::support::{self, SignsIn as _};

#[test]
fn saved_name_of_a_password_change_can_be_new() {
    let state: PasswordChangeState = serde_json::from_value(json!("verifying")).unwrap();
    assert_eq!(json!(state), "unknown");
}

async fn new_state(change: &SitePasswordChange) -> laravel::Result<()> {
    let id = change.id.cast_signed();
    db::query!("UPDATE site_password_changes SET state = 'verifying' WHERE id = {id}")
        .update()
        .await?;
    Ok(())
}

async fn saved(change: &SitePasswordChange) -> laravel::Result<(String,)> {
    let id = change.id.cast_signed();
    db::query!("SELECT row_to_json(c)::text FROM site_password_changes c WHERE id = {id}")
        .select_one_as()
        .await?
        .or_abort(404)
}

#[laravel::test]
async fn a_new_state_keeps_only_its_own_password_change_waiting(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let change = create!(SitePasswordChange {
        site_id: site.id,
        holds_site: false,
        to_tell: true,
    })
    .await?;
    new_state(&change).await?;
    let before = saved(&change).await?;
    let (_, other) = support::owner().await?;
    let neighbour = Site::factory().recycle(&other).create().await?;
    let next = create!(SitePasswordChange { site_id: neighbour.id }).await?;
    let mut lost = Site::factory().recycle(&other).create().await?;
    update!(lost {
        setup_status: SetupStatus::Running,
        setup_started_at: laravel::now().minus(4.hours()),
    })
    .await?;

    assert_eq!(recovery::recover_lost_runs().await?.setups, 1);
    queue.assert_pushed_times::<ChangeDatabasePassword>(1);
    queue.assert_pushed_where::<ChangeDatabasePassword>(|job| job.change_id == next.id);
    app.job(ChangeDatabasePassword { change_id: change.id })
        .await
        .assert_succeeded();
    assert!(runner.keys().is_empty());
    let path = format!("/sites/{}/database", site.public_id);
    app.get(&path)
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("database_login_change.state", "unknown")
        .equals("database_login_change.unfinished", true);
    app.post(format!("{path}/password"))
        .signed_in_as(&owner)
        .json(json!({}))
        .await
        .assert_invalid_messages(&[("password", "Sokmo is already working on the password of this database.")]);
    assert_eq!(saved(&change).await?, before);

    // Work from before a copy of the panel may never run again, whatever its name.
    after_restore::close_unfinished().await?;
    let change = SitePasswordChange::find_or_fail(change.id).await?;
    assert!(change.finished_at.is_some() && !change.to_tell && change.state == PasswordChangeState::Kept);
    assert!(SitePasswordChange::find_or_fail(next.id).await?.finished_at.is_some());
    Ok(())
}

#[laravel::test]
async fn an_unfamiliar_change_keeps_the_environment_it_already_held(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        environment_pending_at: laravel::now().minus(4.hours()),
        environment_claimed: true,
    })
    .await?;
    let change = create!(SitePasswordChange { site_id: site.id }).await?;
    new_state(&change).await?;
    let before = saved(&change).await?;
    recovery::recover_lost_runs().await?;
    let site = Site::find_or_fail(site.id).await?;
    assert!(site.environment_pending_at.is_some() && site.environment_claimed);
    assert_eq!(saved(&change).await?, before);
    Ok(())
}
