//! A copy of the panel with a status that only a newer panel knows, after an update went back.

use crate::panel_copies::{Program, good, left, page, world_with};
use crate::support::backups::{World, confirmed};
use crate::support::s3::{self, local_storage};
use app::actions::{after_restore, panel_copies, retention};
use app::models::{BackupStatus, BackupTrigger, PanelCopy, PanelCopyPlan};
use app::services::public_http::Resolver;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

/// A copy that a newer panel works on.
async fn unfamiliar(world: &World) -> laravel::Result<i64> {
    let copy = create!(PanelCopy {
        storage_connection_id: Some(world.connection.id),
        trigger: BackupTrigger::Schedule,
        actor: "The schedule",
        status: BackupStatus::Queued,
        release: "v99.0.0",
        object_key: Some("shop/sokmo/panel/new.dump.age"),
        upload_open: true,
    })
    .await?;
    let id = i64::try_from(copy.id)?;
    db::query!(
        "UPDATE panel_copies SET status = 'new_status', seen_at = created_at, clean_up_at = created_at WHERE id = {id}"
    )
    .update()
    .await?;
    Ok(id)
}

async fn copy_now(world: &World) -> laravel::testing::TestResponse {
    let ask = world.app.post("/backups/panel").acting_as(&world.owner);
    ask.json(json!({})).await
}

async fn count() -> laravel::Result<u64> {
    PanelCopy::query().count().await
}

#[laravel::test(app = local_storage)]
async fn no_other_copy_starts_beside_an_unfamiliar_one(app: Application) -> laravel::Result<()> {
    let world = world_with(app, &[3]).await?;
    unfamiliar(&world).await?;
    assert_eq!(page(&world, &world.owner).await["active"], true);
    copy_now(&world).await.assert_invalid(&["copy"]);
    db::query!("UPDATE panel_copy_plans SET next_run_at = created_at")
        .update()
        .await?;
    panel_copies::move_along().await?;
    assert_eq!(count().await?, 2);

    // One that was in line already waits too.
    let waits = create!(PanelCopy {
        storage_connection_id: Some(world.connection.id),
        trigger: BackupTrigger::Schedule,
        actor: "The schedule",
        status: BackupStatus::Queued,
        release: "v0.1.0",
    })
    .await?;
    let program = Program::new("exit 1");
    panel_copies::run(&program.dumper(), &Resolver::default(), waits.id).await?;
    assert_eq!(PanelCopy::find_or_fail(waits.id).await?.status, BackupStatus::Queued);

    // Its worker went with the newer panel. The nights go on.
    world.app.travel(11.minutes());
    panel_copies::run(&program.dumper(), &Resolver::default(), waits.id).await?;
    assert_eq!(PanelCopy::find_or_fail(waits.id).await?.status, BackupStatus::Failed);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn an_unfamiliar_copy_stays_and_is_no_good_one(app: Application) -> laravel::Result<()> {
    let world = world_with(app, &[1, 20, 30, 40]).await?;
    let id = unfamiliar(&world).await?;
    let old = world
        .app
        .assert_database_has("panel_copies", json!({"id": id, "status": "new_status"}));
    old.await;
    // With an end and very old, it still counts for nothing.
    db::query!(
        "UPDATE panel_copies SET started_at = created_at - interval '60 days', finished_at = created_at WHERE id = {id}"
    )
    .update()
    .await?;
    panel_copies::tidy(&Resolver::default()).await?;
    after_restore::close_unfinished().await?;
    world.app.travel(1.minute());
    // Three good ones are always kept, and this one is none of them.
    assert_eq!(left(&world).await?, [1, 20, 30]);
    let plan = PanelCopyPlan::current().await?.unwrap();
    assert_ne!(panel_copies::last_good(&plan).await?.unwrap().id, u64::try_from(id)?);
    world.app.travel(2.years());
    retention::delete_old_history().await?;
    let row =
        json!({"id": id, "status": "new_status", "upload_open": true, "object_key": "shop/sokmo/panel/new.dump.age"});
    world.app.assert_database_has("panel_copies", row).await;

    // Its storage stays while it may hold the file.
    db::query!("DELETE FROM panel_copies WHERE id <> {id}").delete().await?;
    let path = format!("/storage/{}", world.connection.public_id);
    let remove = world
        .app
        .delete(&path)
        .acting_as(&world.owner)
        .with_session(confirmed());
    remove.await.assert_invalid(&["storage"]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_new_storage_gets_its_copy_once_the_unfamiliar_one_is_over(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-22T12:00:00Z".parse::<laravel::time::Timestamp>()?);
    let world = world_with(app, &[]).await?;
    let id = unfamiliar(&world).await?;
    let other = s3::connection(&world.team, &world.s3.endpoint).await?;
    let choose = world.app.put("/backups/panel").acting_as(&world.owner);
    let chosen = choose.json(json!({ "storage": other.public_id })).await;
    chosen.assert_redirect();
    panel_copies::move_along().await?;
    assert_eq!(count().await?, 1);
    world.app.travel(11.minutes());
    panel_copies::move_along().await?;
    let copy = PanelCopy::query()
        .order_by(PanelCopy::id.desc())
        .first_or_fail()
        .await?;
    assert_eq!(copy.storage_connection_id, Some(other.id));
    world
        .app
        .assert_database_has("panel_copies", json!({"id":id,"status":"new_status"}))
        .await;
    assert!(PanelCopyPlan::current().await?.unwrap().next_run_at > laravel::now().timestamp());
    let page = world
        .app
        .get("/backups")
        .acting_as(&world.owner)
        .with_cookies_from(&chosen);
    let said = page.await.assert_inertia().page().flash["success"].clone();
    assert!(
        said.as_str().unwrap().contains("once the one on its way has ended"),
        "{said}"
    );
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn the_card_and_the_night_say_unknown(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-22T12:00:00Z".parse::<laravel::time::Timestamp>()?);
    let world = world_with(app, &[]).await?;
    world.app.travel(3.days());
    let id = unfamiliar(&world).await?;
    assert_eq!(page(&world, &world.owner).await["unknown"], true);
    world.app.travel(1.day());
    db::query!("UPDATE panel_copies SET finished_at = created_at WHERE id = {id}")
        .update()
        .await?;
    let state = page(&world, &world.owner).await;
    assert_eq!(state["nights"][12], "unknown");
    assert_eq!(state["unknown"], true);

    good(&world, &world.connection, 0).await?;
    assert_eq!(page(&world, &world.owner).await["unknown"], false);
    Ok(())
}
