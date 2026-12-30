//! The panel plans each upload from the database on the server and checks what reached storage.

use crate::support::FakeRemote;
use crate::support::backups::*;
use crate::support::s3::{local_storage, send};
use app::models::BackupStatus;
use laravel::testing::prelude::*;
use sokmo_engine::FakeResponse;

pub(super) fn measure(world: &World, gib: u64) {
    let facts = json!({
        "version": 12, "bytes": gib * 1024 * 1024 * 1024, "connections": 1, "tables": 2, "largest": []
    });
    FakeRemote::new()
        .install(&world.app)
        .on_key("site.database.status", FakeResponse::ok().stdout(facts.to_string()));
}

async fn start(world: World, agent: &str, mib: u32, parts: usize) -> laravel::Result<()> {
    let backup = world.request().await?;
    measure(&world, 20);
    let runner = server(agent);
    runner.on_key("job.start", job(&backup, "running", 0, "null"));
    assert!(world.start_on(&runner, &backup).await?);
    let upload = upload(&runner);
    assert_eq!((upload.part_mib, upload.signatures.len()), (mib, parts));
    assert_eq!(world.latest().await?.part_mib, Some(mib as i32));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_measured_postgresql_database_gets_large_parts_even_on_an_older_agent(
    app: Application,
) -> laravel::Result<()> {
    start(World::ready(app).await?, "0.12.0", 64, 640).await
}

#[laravel::test(app = local_storage)]
async fn mysql_already_allows_a_slow_reader(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    in_mysql(&world, "9.7").await?;
    start(world, "0.21.0", 64, 640).await
}

#[laravel::test(app = local_storage)]
async fn mariadb_keeps_small_parts_on_an_older_agent(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    in_program(&world, "mariadb", "12.3").await?;
    start(world, "0.21.0", 16, 2560).await
}

#[laravel::test(app = local_storage)]
async fn mariadb_gets_large_parts_when_the_agent_allows_a_slow_reader(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    in_program(&world, "mariadb", "12.3").await?;
    start(world, "0.22.0", 64, 640).await
}

#[laravel::test(app = local_storage)]
async fn unequal_parts_and_a_wrong_total_are_refused_before_completion(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    measure(&world, 1);
    for (sizes, reported) in [
        (vec![16 * MIB, 8 * MIB, 1], 24 * MIB + 1),
        (vec![16 * MIB, 1], 16 * MIB + 2),
    ] {
        let backup = world.request().await?;
        let (runner, started) = world.start(&backup).await?;
        assert!(started);
        let upload = upload(&runner);
        for (number, size) in (1..).zip(sizes) {
            assert_eq!(send("PUT", &upload.part_url(number).unwrap(), &vec![0; size]).0, 200);
        }
        let running = world.latest().await?;
        let before = world.s3.seen().len();
        let (failed, _) = world
            .follow(&running, job(&running, "succeeded", reported, "null"))
            .await?;
        assert_eq!(failed.status, BackupStatus::Failed);
        assert!(failed.error.unwrap().contains("every part"));
        assert!(
            !world.s3.seen()[before..]
                .iter()
                .any(|request| request.starts_with("POST "))
        );
        assert!(world.s3.is_empty());
    }
    Ok(())
}
