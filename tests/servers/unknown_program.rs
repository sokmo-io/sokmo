use crate::support::{FakeRemote, owner};
use app::actions::{after_restore, database_answers};
use app::jobs::{InstallDatabase, SetUpSite};
use app::models::{DatabaseMonitor, ProgramState, Server, ServerDatabase, ServerRole, SetupStatus, Site};
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use sokmo_engine::database::DatabaseKind;

#[test]
fn newer_program_state() {
    let state: ProgramState = serde_json::from_value(json!("upgrading")).unwrap();
    assert_eq!(json!(state), "unknown");
}

#[laravel::test]
async fn only_the_unfamiliar_program_waits(app: Application) -> laravel::Result<()> {
    let runner = FakeRemote::new().install(&app);
    let (user, team) = owner().await?;
    let mut server = Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::AppDatabase)
        .await?;
    update!(server {
        host_key: "ssh-ed25519 known",
    })
    .await?;
    let program = create!(ServerDatabase {
        server_id: server.id,
        kind: "mysql",
        version: "9.7",
        actor: &user.name,
    })
    .await?;
    let id = program.id.cast_signed();
    db::query!("ALTER TABLE server_databases DROP CONSTRAINT server_databases_state_known")
        .statement()
        .await?;
    db::query!("UPDATE server_databases SET state = 'upgrading' WHERE id = {id}")
        .update()
        .await?;
    let mut site = Site::factory().recycle(&team).recycle(&server).create().await?;
    update!(site {
        database: "local",
        database_kind: "mysql",
        setup_status: SetupStatus::Pending,
    })
    .await?;
    for kind in ["mysql", "postgresql"] {
        create!(DatabaseMonitor {
            server_id: server.id,
            kind,
            consecutive_failures: 3,
            failing_since: laravel::now(),
            checked_at: laravel::now(),
            down_since: laravel::now(),
        })
        .await?;
    }
    let stopped = database_answers::stopped_kinds(std::slice::from_ref(&server)).await?;
    assert_eq!(stopped[&server.id], [DatabaseKind::Postgresql]);
    let path = format!("/servers/{}/databases", server.public_id);
    app.get(&path)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("database_programs.programs.0.state", "ready")
        .equals("database_programs.programs.1.state", "unknown")
        .equals("database_programs.programs.1.running", json!(null))
        .equals("database_programs.installation.state", "unknown")
        .equals("database_programs.offers", json!([]));
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("setup_database.state", "unknown");
    assert!(server.keeps(DatabaseKind::Postgresql).await?);
    assert!(!server.keeps(DatabaseKind::Mysql).await?);
    app.post(format!("{path}/mysql/start"))
        .acting_as(&user)
        .await
        .assert_status(404);
    app.post(&path)
        .acting_as(&user)
        .json(json!({"kind":"mysql","version":"9.7"}))
        .await
        .assert_status(422);
    app.job(InstallDatabase {
        server_database_id: program.id,
    })
    .await
    .assert_succeeded();
    app.job(SetUpSite { site_id: site.id }).await.assert_succeeded();
    assert!(runner.keys().is_empty());
    assert_eq!(Site::find_or_fail(site.id).await?.setup_status, SetupStatus::Pending);
    update!(site {
        setup_status: SetupStatus::Ok
    })
    .await?;
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("setup_database.state", "unknown");
    after_restore::close_unfinished().await?;
    app.assert_database_has("server_databases", json!({"id":id,"state":"upgrading"}))
        .await;
    Ok(())
}
