//! The database of a new site: its kind, a program that is installed first, and what a file is.

use crate::support;

use app::actions::database_programs;
use app::jobs::{InstallDatabase, SetUpSite};
use app::models::{
    AuditLog, ProgramState, Server, ServerDatabase, ServerMetric, ServerRole, SetupStatus, Site, Team, TeamRole, User,
};
use app::services::jobs::Next;
use app::services::ssh_keys;
use laravel::db;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::{FakeResponse, FakeRunner};

const GIB: i64 = 1024 * 1024 * 1024;

async fn server(team: &Team, name: &str, role: ServerRole, memory: i64) -> laravel::Result<Server> {
    let mut server = Server::factory().recycle(team).create().name(name).role(role).await?;
    update!(server {
        host_key: "ssh-ed25519 AAAAexample",
        host_key_fingerprint: "SHA256:example",
        ssh_user: "sokmo",
        agent_private_key: ssh_keys::generate("sokmo@test")?.private_key,
        agent_version: "0.15.0",
    })
    .await?;
    create!(ServerMetric {
        server_id: server.id,
        captured_at: laravel::now(),
        mem_total_bytes: Some(memory),
        mem_used_bytes: Some(GIB / 2),
    })
    .await?;
    Ok(server)
}

fn form(server: &Server, more: Value) -> Value {
    let mut form = json!({
        "server_id": server.public_id, "name": "shop", "domain": "shop.example.com", "repository": "acme/shop",
        "branch": "main", "runtime": "php", "php_version": "8.4", "database": "local"
    });
    for (key, value) in more.as_object().into_iter().flatten() {
        form[key] = value.clone();
    }
    form
}

async fn post(app: &Application, user: &User, input: Value) -> TestResponse {
    app.post("/sites")
        .acting_as(user)
        .from("/sites/create")
        .json(input)
        .await
}

async fn error(app: &Application, user: &User, input: Value, field: &str) -> String {
    let response = post(app, user, input).await;
    response.assert_status(422);
    response.json()["errors"][field][0]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[laravel::test]
async fn a_new_site_checks_its_health_path_like_the_page_that_changes_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let server = server(&team, "web", ServerRole::AppDatabase, 4 * GIB).await?;
    for path in ["/api/../up", "/.."] {
        let input = form(&server, json!({ "health_path": path }));
        let said = error(&app, &owner, input, "health_path").await;
        assert_eq!(said, "Leave out the “..” and enter the whole path, like /up.");
    }
    assert_eq!(Site::query().count().await?, 0);
    post(&app, &owner, form(&server, json!({ "health_path": "/a..b" })))
        .await
        .assert_redirect();
    assert_eq!(the_site().await?.health_path, "/a..b");
    Ok(())
}

async fn the_site() -> laravel::Result<Site> {
    Site::query().first_or_fail().await
}

async fn the_program() -> laravel::Result<ServerDatabase> {
    ServerDatabase::query().first_or_fail().await
}

async fn mysql_on(server: &Server, version: &str, state: ProgramState) -> laravel::Result<ServerDatabase> {
    create!(ServerDatabase {
        server_id: server.id,
        kind: "mysql",
        version,
        state,
        actor: "Alex",
    })
    .await
}

fn job(state: &str, more: Value) -> FakeResponse {
    let mut status = json!({
        "answer": "job", "id": "x", "kind": "install_database", "state": state, "step": "installing", "started_at": 1,
        "updated_at": 9, "finished_at": (state != "running").then_some(9), "bytes": 0, "problem": null
    });
    for (key, value) in more.as_object().into_iter().flatten() {
        status[key] = value.clone();
    }
    FakeResponse::ok().stdout(status.to_string())
}

/// Sends the installation, and lets the server say how it ended.
async fn install(added: &ServerDatabase, end: FakeResponse) -> laravel::Result<()> {
    let runner = support::backups::server("0.15.0");
    runner.on_key("job.start", job("running", json!({})));
    let next = Box::pin(database_programs::advance(&support::backups::remote(&runner), added.id)).await?;
    assert_eq!(next, Next::Ask);
    let runner = FakeRunner::new();
    runner.on_key("job.status", end);
    Box::pin(database_programs::advance(&support::backups::remote(&runner), added.id)).await?;
    Ok(())
}

#[laravel::test]
async fn mysql_is_installed_before_the_setup_of_the_site(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let server = server(&team, "app-1", ServerRole::AppDatabase, 4 * GIB).await?;
    let input = form(&server, json!({ "database_kind": "mysql", "database_version": "8.4" }));
    post(&app, &owner, input).await.assert_redirect();

    let (site, added) = (the_site().await?, the_program().await?);
    assert_eq!(
        (site.database.as_str(), site.database_kind.as_str()),
        ("local", "mysql")
    );
    assert_eq!(
        (added.server_id, added.version.as_str(), added.state),
        (server.id, "8.4", ProgramState::Installing)
    );
    queue.assert_pushed_times::<InstallDatabase>(1);
    queue.assert_not_pushed::<SetUpSite>();

    // A setup that starts too early leaves the site as it is.
    let runner = support::FakeRemote::new().install(&app);
    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
        .await
        .assert_succeeded();
    assert!(runner.history().is_empty());
    assert_eq!(the_site().await?.setup_status, SetupStatus::Pending);
    let address = format!("/sites/{}", site.public_id);
    app.get(address.as_str())
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("site.database_kind", "mysql")
        .equals("setup_database.kind", "mysql")
        .equals("setup_database.version", "8.4")
        .equals("setup_database.state", "installing")
        .equals("setup_database.server_name", "app-1");
    // Nor does a press on Retry begin a second one.
    let retry = app
        .post(format!("{address}/setup"))
        .acting_as(&owner)
        .json(json!({}))
        .await;
    retry.assert_invalid(&["setup"]);
    queue.assert_pushed_times::<InstallDatabase>(1);

    install(&added, job("succeeded", json!({}))).await?;
    assert_eq!(the_program().await?.state, ProgramState::Ready);
    queue.assert_pushed_times::<SetUpSite>(1);
    app.get(address.as_str())
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("setup_database", json!(null));
    Ok(())
}

#[laravel::test]
async fn a_failed_installation_fails_the_site_and_retry_does_both(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let web = server(&team, "app-1", ServerRole::App, 2 * GIB).await?;
    let keeper = server(&team, "db-1", ServerRole::Database, 4 * GIB).await?;
    let more = json!({
        "database": "server", "database_server_id": keeper.public_id, "database_kind": "mysql",
        "database_version": "9.7"
    });
    post(&app, &owner, form(&web, more)).await.assert_redirect();
    // It comes on the server of the database, and not on the one of the site.
    let added = the_program().await?;
    assert_eq!(added.server_id, keeper.id);

    install(&added, job("failed", json!({ "problem": "package_source" }))).await?;
    let site = the_site().await?;
    assert_eq!(site.setup_status, SetupStatus::Failed);
    let reason = site.setup_error.clone().unwrap_or_default();
    assert!(
        reason.starts_with("MySQL 9.7 could not be installed on db-1. The server could not read"),
        "{reason}"
    );
    assert!(
        AuditLog::query()
            .filter(AuditLog::action.eq("site.setup") & AuditLog::result.eq("failed"))
            .exists()
            .await?
    );
    let address = format!("/sites/{}", site.public_id);
    app.get(address.as_str())
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("setup_database.state", "failed")
        .equals("setup_database.server_name", "db-1");

    // The first job ended, and nothing runs jobs here that would let go of its lock.
    app.travel(1.hour());
    let tab = format!("{address}/settings");
    app.post(format!("{address}/setup"))
        .acting_as(&owner)
        .from(&tab)
        .json(json!({}))
        .await
        .assert_redirect_to(&tab);
    let (site, again) = (the_site().await?, the_program().await?);
    assert_eq!((site.setup_status, site.setup_error), (SetupStatus::Pending, None));
    assert_eq!((again.id, again.state), (added.id, ProgramState::Installing));
    queue.assert_pushed_times::<InstallDatabase>(2);
    queue.assert_not_pushed::<SetUpSite>();
    install(&again, job("succeeded", json!({}))).await?;
    queue.assert_pushed_times::<SetUpSite>(1);
    Ok(())
}

#[laravel::test]
async fn what_cannot_work_is_refused_before_anything_begins(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mysql = |server: &Server| form(server, json!({ "database_kind": "mysql", "database_version": "9.7" }));

    let small = server(&team, "small", ServerRole::AppDatabase, GIB).await?;
    let text = error(&app, &owner, mysql(&small), "database_kind").await;
    assert_eq!(
        text,
        "MySQL beside PostgreSQL needs a server with 2 GB of memory, and small has less."
    );

    let mut old = server(&team, "old", ServerRole::AppDatabase, 4 * GIB).await?;
    update!(old {
        agent_version: "0.14.0"
    })
    .await?;
    let text = error(&app, &owner, mysql(&old), "database_kind").await;
    assert!(text.contains("0.15.0"), "{text}");

    let maria = server(&team, "maria", ServerRole::AppDatabase, 4 * GIB).await?;
    let mut other = mysql_on(&maria, "11.8", ProgramState::Ready).await?;
    update!(other { kind: "mariadb" }).await?;
    let text = error(&app, &owner, mysql(&maria), "database_kind").await;
    assert!(text.contains("MariaDB"), "{text}");
    // The page says the same at the card, before a person chooses.
    let page = app.get("/sites/create").acting_as(&owner).await;
    let page = page.assert_inertia();
    let refusals: Vec<_> = page
        .prop("servers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|one| (one["name"].as_str(), one["databases"]["refusal"].as_str().is_some()))
        .collect();
    assert_eq!(refusals.len(), 3);
    assert!(refusals.iter().all(|(_, refused)| *refused), "{refusals:?}");

    let taken = server(&team, "taken", ServerRole::AppDatabase, 4 * GIB).await?;
    mysql_on(&taken, "8.4", ProgramState::Ready).await?;
    let text = error(&app, &owner, mysql(&taken), "database_version").await;
    assert_eq!(text, "taken has MySQL 8.4, one for all its sites. Choose that one.");

    let good = server(&team, "good", ServerRole::AppDatabase, 4 * GIB).await?;
    for kind in ["mariadb", "oracle", "mysql; reboot"] {
        let text = error(
            &app,
            &owner,
            form(&good, json!({ "database_kind": kind })),
            "database_kind",
        )
        .await;
        assert!(!text.is_empty(), "{kind}");
    }
    let old_version = form(&good, json!({ "database_kind": "mysql", "database_version": "5.7" }));
    assert_eq!(
        error(&app, &owner, old_version, "database_version").await,
        "Choose MySQL 9.7 or 8.4."
    );
    let nothing = form(&good, json!({ "database": "none", "database_kind": "mysql" }));
    assert!(!error(&app, &owner, nothing, "database_kind").await.is_empty());

    assert!(!Site::query().exists().await?);
    assert_eq!(ServerDatabase::query().count().await?, 2);
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test]
async fn a_program_that_is_there_is_used_as_it_is(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let server = server(&team, "app-1", ServerRole::AppDatabase, 4 * GIB).await?;
    let mut added = mysql_on(&server, "8.4", ProgramState::Installing).await?;
    // Another person asked for it a moment ago: this site waits for the same one.
    post(&app, &owner, form(&server, json!({ "database_kind": "mysql" })))
        .await
        .assert_redirect();
    queue.assert_nothing_pushed();
    assert_eq!(the_site().await?.setup_status, SetupStatus::Pending);

    // The panel stopped between the end of the installation and the start of the setup.
    update!(added {
        state: ProgramState::Ready
    })
    .await?;
    Box::pin(database_programs::move_along()).await?;
    queue.assert_pushed_times::<SetUpSite>(1);

    let more = json!({ "name": "blog", "domain": "blog.example.com", "database_kind": "mysql" });
    post(&app, &owner, form(&server, more)).await.assert_redirect();
    queue.assert_pushed_times::<SetUpSite>(2);
    // PostgreSQL stays what a site gets when nobody says more.
    let more = json!({ "name": "docs", "domain": "docs.example.com" });
    post(&app, &owner, form(&server, more)).await.assert_redirect();
    let docs = Site::first_where(Site::name.eq("docs")).await?.or_abort(500)?;
    assert_eq!(docs.database_kind, "postgresql");
    queue.assert_not_pushed::<InstallDatabase>();
    app.get("/sites/create")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("new_program.suggested", "9.7")
        .equals("servers.0.databases.programs.0.used_by", 1)
        .equals("servers.0.databases.programs.1.version", "8.4")
        .equals("servers.0.databases.programs.1.sites", json!(["blog", "shop"]))
        .equals("servers.0.databases.memory.offered", json!(null))
        .equals("servers.0.databases.refusal", json!(null));
    Ok(())
}

#[laravel::test]
async fn an_installation_waits_for_another_job_only_for_a_new_site(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let server = server(&team, "app-1", ServerRole::AppDatabase, 4 * GIB).await?;
    post(&app, &owner, form(&server, json!({ "database_kind": "mysql" })))
        .await
        .assert_redirect();
    let busy = async || {
        let runner = support::backups::server("0.15.0");
        let answer = json!({ "answer": "busy", "running": "y" });
        runner.on_key("job.start", FakeResponse::ok().stdout(answer.to_string()));
        let remote = support::backups::remote(&runner);
        let id = the_program().await?.id;
        Box::pin(database_programs::advance(&remote, id)).await
    };
    assert_eq!(busy().await?, Next::Over);
    let added = the_program().await?;
    assert_eq!((added.state, added.job_id), (ProgramState::Installing, None));
    assert!(added.error.unwrap_or_default().contains("finishes another job first"));
    assert_eq!(the_site().await?.setup_status, SetupStatus::Pending);

    // Not for ever.
    app.travel(31.minutes());
    busy().await?;
    assert_eq!(the_program().await?.state, ProgramState::Failed);
    let site = the_site().await?;
    assert_eq!(site.setup_status, SetupStatus::Failed);
    assert!(site.setup_error.unwrap_or_default().contains("busy with another job"));
    Ok(())
}

#[laravel::test]
async fn sqlite_is_a_file_that_a_deploy_never_replaces(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    // No program is needed, so an app server can have it too.
    let server = server(&team, "app-1", ServerRole::App, 2 * GIB).await?;
    let php = form(&server, json!({ "database": "file", "database_kind": "sqlite" }));
    post(&app, &owner, php).await.assert_redirect();
    let shop = the_site().await?;
    assert_eq!(
        (shop.database.as_str(), shop.database_kind.as_str()),
        ("file", "sqlite")
    );
    let file = shop.database_file().or_abort(500)?;
    assert!(file.ends_with("/shop/shared/database.sqlite"), "{file}");

    let runner = support::FakeRemote::new().install(&app);
    let rust = form(
        &server,
        json!({
            "name": "api", "domain": "api.example.com", "runtime": "rust", "php_version": null, "binary_name": "api",
            "database": "file", "database_kind": "sqlite"
        }),
    );
    post(&app, &owner, rust).await.assert_redirect();
    let api = Site::first_where(Site::name.eq("api")).await?.or_abort(500)?;
    Box::pin(app.job(SetUpSite { site: api.clone() }).into_future())
        .await
        .assert_succeeded();
    let api = Site::find_or_fail(api.id).await?;
    assert_eq!(api.setup_status, SetupStatus::Ok, "{:?}", api.setup_error);
    assert!(!runner.keys().iter().any(|key| key.contains("database")));
    let environment = api.environment.as_deref().or_abort(500)?.clone();
    let line = format!(
        "DATABASE_URL=sqlite://{}?mode=rwc\n",
        api.database_file().or_abort(500)?
    );
    assert!(environment.contains(&line), "{environment}");

    // Its pages know that there is nothing to back up, and no login.
    app.get(format!("/sites/{}/backups", api.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("site.database_kind", "sqlite")
        .equals("database_choice", "file");

    let id = i64::try_from(api.id)?;
    let changed = async |database: &str, kind: &str| {
        db::transaction(async |_| {
            db::query!("UPDATE sites SET database = {database}, database_kind = {kind} WHERE id = {id}")
                .statement()
                .await
        })
        .await
    };
    assert!(changed("file", "mysql").await.is_err());
    assert!(changed("local", "sqlite").await.is_err());
    Ok(())
}

#[laravel::test]
async fn only_people_who_may_create_a_site_install_a_program_with_it(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    for role in [TeamRole::Viewer, TeamRole::Deployer] {
        let (member, team) = support::member(role).await?;
        let server = server(&team, "app-1", ServerRole::AppDatabase, 4 * GIB).await?;
        post(&app, &member, form(&server, json!({ "database_kind": "mysql" })))
            .await
            .assert_forbidden();
    }
    assert!(!ServerDatabase::query().exists().await?);
    queue.assert_nothing_pushed();
    Ok(())
}
