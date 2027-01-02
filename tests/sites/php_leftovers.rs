use app::actions::php_versions;
use app::jobs::ChangeSitePhp;
use app::models::{AuditLog, PhpChangeState, PhpLeftover, Server, Site, SitePhpChange};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::{db, queue};

use crate::php_sites::{ask, live, remove};
use crate::site_redis::job;
use crate::support;

async fn offered(site: &Site) -> laravel::Result<SitePhpChange> {
    create!(SitePhpChange {
        site_id: site.id,
        server_id: site.server_id,
        actor: "Ada",
        from_version: "8.4",
        to_version: "8.5",
        state: PhpChangeState::Failed,
        finished_at: laravel::now(),
        leftover: Some(PhpLeftover::Offered),
    })
    .await
}

#[laravel::test]
async fn removal_follows_the_version_when_the_site_moves(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut site = live(&team, "0.14.0").await?;
    let original = site.server_id;
    let other = offered(&site).await?;
    ask(&app, &owner, &site, "8.5").await.assert_redirect();
    let mut change = SitePhpChange::latest(site.id).await?.or_abort(404)?;
    assert_eq!(change.server_id, Some(original));
    update!(change {
        state: PhpChangeState::Failed,
        finished_at: laravel::now(),
        leftover: Some(PhpLeftover::Offered),
    })
    .await?;
    let mut neighbour = live(&team, "0.14.0").await?;
    let separate = offered(&neighbour).await?;
    update!(neighbour { php_version: "8.5" }).await?;
    update!(site {
        server_id: neighbour.server_id
    })
    .await?;
    app.get(format!("/sites/{}/php", site.public_id))
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("php.change.leftover.server", Server::find_or_fail(original).await?.name);
    remove(&app, &owner, &site).await.assert_redirect();
    assert!(php_versions::removing(original).await?);
    assert!(!php_versions::removing(site.server_id).await?);

    let mut remote = support::FakeRemote::new();
    remote.away = Some(site.server_id);
    remote
        .runner
        .on_key("job.start", job("remove_php", "running", json!({})));
    Box::pin(php_versions::advance(&remote, change.id)).await?;
    remote
        .runner
        .on_key("job.status", job("remove_php", "succeeded", json!({})));
    Box::pin(php_versions::advance(&remote, change.id)).await?;
    for (id, expected) in [
        (change.id, Some(PhpLeftover::Removed)),
        (other.id, None),
        (separate.id, Some(PhpLeftover::Offered)),
    ] {
        assert_eq!(SitePhpChange::find_or_fail(id).await?.leftover, expected);
    }
    let entries = AuditLog::query()
        .filter(AuditLog::action.eq("server.php_remove"))
        .get()
        .await?;
    assert_eq!(entries.len(), 2);
    for entry in entries {
        assert_eq!(entry.meta.unwrap()["server_id"], original);
    }
    Ok(())
}

#[laravel::test]
async fn an_older_panels_offer_uses_the_site_server_and_keeps_it_when_queued(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.14.0").await?;
    let mut change = offered(&site).await?;
    update!(change { server_id: None::<u64> }).await?;
    remove(&app, &owner, &site).await.assert_redirect();
    assert_eq!(
        SitePhpChange::find_or_fail(change.id).await?.server_id,
        Some(site.server_id)
    );
    assert!(php_versions::removing(site.server_id).await?);
    Ok(())
}

#[laravel::test]
async fn a_removed_server_leaves_no_removal_for_the_new_one(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut site = live(&team, "0.14.0").await?;
    let original = Server::find_or_fail(site.server_id).await?;
    let change = offered(&site).await?;
    remove(&app, &owner, &site).await.assert_redirect();
    let next = live(&team, "0.14.0").await?;
    update!(site {
        server_id: next.server_id
    })
    .await?;
    original.delete().await?;

    let remote = support::FakeRemote::new();
    Box::pin(php_versions::advance(&remote, change.id)).await?;
    assert!(remote.asked.lock().unwrap().is_empty());
    assert!(!SitePhpChange::find_or_fail(change.id).await?.removing());
    app.get(format!("/sites/{}/php", site.public_id))
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .missing("php.change.leftover");
    remove(&app, &owner, &site).await.assert_status(422);
    Ok(())
}

#[laravel::test]
async fn a_removal_waits_for_the_panel_that_knows_its_server(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    let site = live(&team, "0.14.0").await?;
    let mut change = offered(&site).await?;
    update!(change {
        leftover: Some(PhpLeftover::Queued),
        server_id: Some(site.server_id),
    })
    .await?;
    let id = site.server_id.cast_signed();
    db::query!("UPDATE servers SET status = 'dreaming' WHERE id = {id}")
        .update()
        .await?;
    php_versions::move_along().await?;
    assert_eq!(queue.pushed::<ChangeSitePhp>().len(), 0);
    db::query!("UPDATE servers SET status = 'ready' WHERE id = {id}")
        .update()
        .await?;
    php_versions::move_along().await?;
    assert_eq!(queue.pushed::<ChangeSitePhp>().len(), 1);
    Ok(())
}

#[laravel::test]
async fn a_change_protects_the_version_only_on_its_original_server(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut site = live(&team, "0.14.0").await?;
    ask(&app, &owner, &site, "8.5").await.assert_redirect();
    let mut first = live(&team, "0.14.0").await?;
    update!(first {
        server_id: site.server_id
    })
    .await?;
    offered(&first).await?;
    let second = live(&team, "0.14.0").await?;
    offered(&second).await?;
    update!(site {
        server_id: second.server_id
    })
    .await?;
    remove(&app, &owner, &first).await.assert_status(422);
    remove(&app, &owner, &second).await.assert_redirect();
    Ok(())
}

#[path = "../../database/migrations/2027_01_02_000711_remember_where_php_changed.rs"]
mod remember_php;

#[laravel::test]
async fn an_upgrade_fills_old_changes_and_never_moves_them(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let mut site = live(&team, "0.14.0").await?;
    let original = site.server_id;
    let change = offered(&site).await?;
    let connection = db::default_connection()?;
    connection
        .query("ALTER TABLE site_php_changes DROP COLUMN server_id")
        .statement()
        .await?;
    remember_php::migrate(&connection).await?;
    let next = live(&team, "0.14.0").await?;
    update!(site {
        server_id: next.server_id
    })
    .await?;
    remember_php::migrate(&connection).await?;
    assert_eq!(SitePhpChange::find_or_fail(change.id).await?.server_id, Some(original));
    Ok(())
}
