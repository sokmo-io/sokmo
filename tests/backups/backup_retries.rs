use crate::support::backups::{World, job};
use crate::support::s3::local_storage;
use app::models::{Backup, BackupStatus, Server, ServerRole};
use laravel::model::update;
use laravel::testing::prelude::*;

async fn first_try(world: &World) -> laravel::Result<Backup> {
    world
        .app
        .put("/backup-plans")
        .acting_as(&world.owner)
        .json(json!({
            "sites": [world.site.public_id], "every": "daily", "keep_days": 14, "storage": world.connection.public_id,
        }))
        .await
        .assert_redirect();
    let first = world.latest().await?;
    assert!(world.start(&first).await?.1);
    Backup::find_or_fail(first.id).await
}

async fn check_retry(world: &World, first: &Backup, server: u64) -> laravel::Result<()> {
    let (failed, _) = world.follow(first, job(first, "failed", 1, "\"interrupted\"")).await?;
    assert_eq!(failed.status, BackupStatus::Failed);
    assert_eq!(failed.server_id, first.server_id);
    let retry = world.latest().await?;
    assert_eq!((retry.attempt, retry.server_id), (2, Some(server)));
    world.app.travel(11.minutes());
    assert!(world.start(&retry).await?.1);
    Ok(())
}

async fn host(world: &World, role: ServerRole) -> laravel::Result<u64> {
    let server = Server::factory()
        .recycle(&world.team)
        .create()
        .role(role)
        .ssh_user("sokmo")
        .agent_private_key("the fake never reads it")
        .await?;
    Ok(server.id)
}

#[laravel::test(app = local_storage)]
async fn the_second_try_follows_a_local_database(app: Application) -> laravel::Result<()> {
    let mut world = World::ready(app).await?;
    let first = first_try(&world).await?;
    let server = host(&world, ServerRole::AppDatabase).await?;
    let site = &mut world.site;
    update!(site { server_id: server }).await?;
    check_retry(&world, &first, server).await
}

async fn separate_database(world: &mut World) -> laravel::Result<u64> {
    let database = host(world, ServerRole::Database).await?;
    let site = &mut world.site;
    update!(site {
        database: "server",
        database_server_id: database,
        database_network: "public"
    })
    .await?;
    Ok(database)
}

#[laravel::test(app = local_storage)]
async fn the_second_try_follows_a_separate_database(app: Application) -> laravel::Result<()> {
    let mut world = World::ready(app).await?;
    separate_database(&mut world).await?;
    let first = first_try(&world).await?;
    let server = host(&world, ServerRole::App).await?;
    let database = host(&world, ServerRole::Database).await?;
    let site = &mut world.site;
    update!(site {
        server_id: server,
        database_server_id: database
    })
    .await?;
    check_retry(&world, &first, database).await
}

#[laravel::test(app = local_storage)]
async fn the_second_try_stays_with_the_database_when_only_the_app_moves(app: Application) -> laravel::Result<()> {
    let mut world = World::ready(app).await?;
    let database = separate_database(&mut world).await?;
    let first = first_try(&world).await?;
    assert_eq!(first.server_id, Some(database));
    let server = host(&world, ServerRole::App).await?;
    let site = &mut world.site;
    update!(site { server_id: server }).await?;
    check_retry(&world, &first, database).await
}

#[laravel::test(app = local_storage)]
async fn the_second_try_stays_on_the_same_server(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let first = first_try(&world).await?;
    check_retry(&world, &first, world.site.server_id).await
}

#[laravel::test(app = local_storage)]
async fn a_site_that_gave_up_its_database_gets_no_second_try(app: Application) -> laravel::Result<()> {
    let mut world = World::ready(app).await?;
    separate_database(&mut world).await?;
    let first = first_try(&world).await?;
    let site = &mut world.site;
    update!(site {
        database: "none",
        database_server_id: None::<u64>
    })
    .await?;
    world.site.databases().delete().await?;
    let (failed, _) = world
        .follow(&first, job(&first, "failed", 1, "\"interrupted\""))
        .await?;
    assert_eq!(failed.status, BackupStatus::Failed);
    assert_eq!(world.latest().await?.id, first.id);
    Ok(())
}
