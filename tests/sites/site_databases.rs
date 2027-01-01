//! The database of a new site: its kind, a program that is installed first, and what a file is.

mod interrupted;

use crate::support;

use app::actions::database_programs;
use app::jobs::{InstallDatabase, ServerUpkeep, SetUpSite};
use app::models::{
    ActorType, AuditLog, ProgramState, Server, ServerDatabase, ServerDatabaseReport, ServerMetric, ServerRole,
    SetupStatus, Site, Team, TeamRole, User,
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
    let agent = if added.kind == "mariadb" { "0.17.0" } else { "0.15.0" };
    let runner = support::backups::server(agent);
    runner.on_key("job.start", job("running", json!({})));
    let next = Box::pin(database_programs::advance(&support::backups::remote(&runner), added.id)).await?;
    assert_eq!(next, Next::Ask);
    let runner = FakeRunner::new();
    runner.on_key("job.status", end);
    let left = json!([there("postgresql", "18.1")]).to_string();
    runner.on_key("database.status", FakeResponse::ok().stdout(left));
    Box::pin(database_programs::advance(&support::backups::remote(&runner), added.id)).await?;
    Ok(())
}

#[laravel::test]
async fn the_new_site_form_marks_only_the_panel_server_and_its_postgresql(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let mut panel = server(&team, "alpha", ServerRole::AppDatabase, 2 * GIB).await?;
    update!(panel { runs_panel: true }).await?;
    server(&team, "beta", ServerRole::AppDatabase, 2 * GIB).await?;
    app.get("/sites/create")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("servers.0.runs_panel", true)
        .equals("servers.0.databases.programs.0.kind", "postgresql")
        .equals("servers.0.databases.programs.0.state", "ready")
        .missing("servers.1.runs_panel");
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
    Box::pin(app.job(SetUpSite { site_id: site.id }).into_future())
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
async fn mariadb_is_installed_before_the_setup_of_the_site_too(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut server = server(&team, "app-1", ServerRole::AppDatabase, 4 * GIB).await?;
    update!(server {
        agent_version: "0.17.0"
    })
    .await?;
    let input = json!({ "database_kind": "mariadb", "database_version": "11.8" });
    post(&app, &owner, form(&server, input)).await.assert_redirect();
    let (site, added) = (the_site().await?, the_program().await?);
    assert_eq!(site.database_kind, "mariadb");
    assert_eq!((added.kind.as_str(), added.version.as_str()), ("mariadb", "11.8"));
    queue.assert_pushed_times::<InstallDatabase>(1);
    queue.assert_not_pushed::<SetUpSite>();
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("setup_database.kind", "mariadb")
        .equals("setup_database.version", "11.8");
    install(&added, job("succeeded", json!({}))).await?;
    queue.assert_pushed_times::<SetUpSite>(1);

    // The next site finds it there, and one for MySQL hears why that is not possible.
    let more = json!({ "name": "blog", "domain": "blog.example.com", "database_kind": "mariadb" });
    post(&app, &owner, form(&server, more)).await.assert_redirect();
    queue.assert_pushed_times::<InstallDatabase>(1);
    queue.assert_pushed_times::<SetUpSite>(2);
    let more = json!({ "name": "docs", "domain": "docs.example.com", "database_kind": "mysql" });
    assert_eq!(
        error(&app, &owner, form(&server, more), "database_kind").await,
        "MariaDB is on this server already. A server has MySQL or MariaDB, not both."
    );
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
    assert_eq!(site.setup_error_code.as_deref(), Some("database_install"));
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
    assert_eq!(site.setup_error_code, None);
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
        .map(|one| {
            (
                one["name"].as_str(),
                one["databases"]["refusals"]["mysql"].as_str().is_some(),
            )
        })
        .collect();
    assert_eq!(refusals.len(), 3);
    assert!(refusals.iter().all(|(_, refused)| *refused), "{refusals:?}");

    let taken = server(&team, "taken", ServerRole::AppDatabase, 4 * GIB).await?;
    mysql_on(&taken, "8.4", ProgramState::Ready).await?;
    let text = error(&app, &owner, mysql(&taken), "database_version").await;
    assert_eq!(text, "taken has MySQL 8.4, one for all its sites. Choose that one.");

    let good = server(&team, "good", ServerRole::AppDatabase, 4 * GIB).await?;
    for kind in ["oracle", "mysql; reboot"] {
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
    // The agent of this server has no word for MariaDB yet.
    let maria = form(&good, json!({ "database_kind": "mariadb", "database_version": "12.3" }));
    let text = error(&app, &owner, maria, "database_kind").await;
    assert!(text.contains("MariaDB needs") && text.contains("0.17.0"), "{text}");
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
    // What a site gets when nobody says more, as in the form.
    let rust = json!({
        "name": "docs", "domain": "docs.example.com", "runtime": "rust", "php_version": null,
        "binary_name": "docs", "port": 3100
    });
    let php = json!({ "name": "news", "domain": "news.example.com" });
    for (more, name, kind) in [(rust, "docs", "postgresql"), (php, "news", "mysql")] {
        post(&app, &owner, form(&server, more)).await.assert_redirect();
        let site = Site::first_where(Site::name.eq(name)).await?.or_abort(500)?;
        assert_eq!(site.database_kind, kind, "{name}");
    }
    queue.assert_not_pushed::<InstallDatabase>();
    app.get("/sites/create")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("new_programs.0.suggested", "9.7")
        .equals("new_programs.1.suggested", "12.3")
        .equals("servers.0.databases.programs.0.used_by", 1)
        .equals("servers.0.databases.programs.1.version", "8.4")
        .equals("servers.0.databases.programs.1.sites", json!(["blog", "news", "shop"]))
        .equals("servers.0.databases.memory.offered", json!([]))
        .equals(
            "servers.0.databases.refusals",
            json!({ "mariadb": "MySQL is on this server already. A server has MySQL or MariaDB, not both." }),
        );
    Ok(())
}

#[laravel::test(app = support::database_queue)]
async fn a_new_site_whose_setup_never_reached_the_queue_is_set_up(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let mut server = server(&team, "app-1", ServerRole::AppDatabase, 4 * GIB).await?;
    let postgresql = json!({ "database_kind": "postgresql" });
    post(&app, &owner, form(&server, postgresql)).await.assert_redirect();
    app.assert_database_count("jobs", 1).await;

    // A message that only waits gets no second one beside it, also when its lock is over.
    for hours in [0, 3] {
        app.travel(hours.hours());
        Box::pin(database_programs::move_along()).await?;
        app.assert_database_count("jobs", 1).await;
    }

    // The panel stopped after it saved the site, before the queue had the message.
    db::query!("DELETE FROM jobs").delete().await?;
    // The end of an agent switch sends the setup itself.
    update!(server { switching_agent: true }).await?;
    Box::pin(database_programs::move_along()).await?;
    app.assert_database_count("jobs", 0).await;
    update!(server { switching_agent: false }).await?;
    Box::pin(database_programs::move_along()).await?;
    app.assert_database_count("jobs", 1).await;
    Ok(())
}

/// A worker can take the setup and finish it between the look at the sites and the look at the queue.
#[laravel::test(app = support::database_queue)]
async fn a_setup_that_ended_meanwhile_is_not_sent_again(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = server(&team, "app-1", ServerRole::AppDatabase, 4 * GIB).await?;
    let postgresql = json!({ "database_kind": "postgresql" });
    post(&app, &owner, form(&server, postgresql)).await.assert_redirect();
    let seen = the_site().await?;
    assert_eq!(seen.setup_status, SetupStatus::Pending);
    db::query!("DELETE FROM jobs").delete().await?;
    app.travel(3.hours());
    for (status, jobs) in [
        (SetupStatus::Ok, 0),
        (SetupStatus::Running, 0),
        (SetupStatus::Pending, 1),
    ] {
        let mut site = the_site().await?;
        update!(site { setup_status: status }).await?;
        Box::pin(database_programs::send_setups(vec![seen.clone()])).await?;
        app.assert_database_count("jobs", jobs).await;
    }
    Ok(())
}

#[laravel::test]
async fn an_installation_for_a_new_site_waits_for_another_job(app: Application) -> laravel::Result<()> {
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
    Box::pin(app.job(SetUpSite { site_id: api.id }).into_future())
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

/// The site stays on its own server, and its agent has a part in the work too.
#[laravel::test]
async fn both_servers_need_an_agent_that_knows_the_program(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut web = server(&team, "app-1", ServerRole::App, 2 * GIB).await?;
    let mut keeper = server(&team, "db-1", ServerRole::Database, 4 * GIB).await?;
    let more = json!({
        "database": "server", "database_server_id": keeper.public_id, "database_kind": "mariadb"
    });
    for (app_agent, data_agent, old) in [("0.16.0", "0.17.0", "app-1"), ("0.17.0", "0.16.0", "db-1")] {
        update!(web {
            agent_version: app_agent
        })
        .await?;
        update!(keeper {
            agent_version: data_agent
        })
        .await?;
        let text = error(&app, &owner, form(&web, more.clone()), "database_kind").await;
        let wanted = format!("MariaDB needs sokmo-agent 0.17.0 or later, and {old} has 0.16.0.");
        assert!(text.starts_with(&wanted), "{text}");
        assert_eq!(Site::query().count().await?, 0);
        assert!(!ServerDatabase::query().exists().await?);
        let page = app.get("/sites/create").acting_as(&owner).await;
        let page = page.assert_inertia();
        let said = if old == "app-1" {
            page.prop("servers.0.guest_refusals.mariadb")
        } else {
            page.prop("database_servers.0.databases.refusals.mariadb")
        };
        assert_eq!(said.and_then(Value::as_str), Some(text.as_str()));
    }
    queue.assert_nothing_pushed();

    // It is there already, and that changes nothing for the older server.
    let mut there = mysql_on(&keeper, "11.8", ProgramState::Ready).await?;
    update!(there { kind: "mariadb" }).await?;
    update!(keeper {
        agent_version: "0.17.0"
    })
    .await?;
    update!(web {
        agent_version: "0.16.0"
    })
    .await?;
    let text = error(&app, &owner, form(&web, more.clone()), "database_kind").await;
    assert!(text.contains("app-1 has 0.16.0"), "{text}");
    update!(web {
        agent_version: "0.17.0"
    })
    .await?;
    post(&app, &owner, form(&web, more)).await.assert_redirect();
    queue.assert_pushed_times::<SetUpSite>(1);
    Ok(())
}

/// Lets the care of the server ask it, which has these programs and says this about the job.
async fn care(app: &Application, server: &Server, job: FakeResponse, programs: Value) {
    let programs = FakeResponse::ok().stdout(programs.to_string());
    care_with(app, server, job, programs).await;
}

async fn care_with(app: &Application, server: &Server, job: FakeResponse, programs: FakeResponse) {
    let runner = support::FakeRemote::new().install(app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.17.0 protocol 1 configured"),
    );
    runner.on_key("job.status", job);
    runner.on_key("job.unit", FakeResponse::ok().stdout("inactive"));
    runner.on_key("database.status", programs);
    app.job(ServerUpkeep { server_id: server.id }).await.assert_succeeded();
}

fn there(kind: &str, version: &str) -> Value {
    json!({ "kind": kind, "version": version, "running": true, "memory_bytes": null, "memory_limit_bytes": null,
            "connections": null, "max_connections": null })
}

/// Nobody heard how the installation ended, so the choice stays until the server says what it has.
#[laravel::test]
async fn a_lost_installation_keeps_its_program_and_version(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    for (n, found) in [Some("11.8.4"), None].into_iter().enumerate() {
        let name = format!("app-{n}");
        let mut server = server(&team, &name, ServerRole::AppDatabase, 4 * GIB).await?;
        update!(server {
            agent_version: "0.17.0"
        })
        .await?;
        let more = json!({
            "name": format!("shop-{n}"), "domain": format!("shop-{n}.example.com"), "database_kind": "mariadb",
            "database_version": "11.8"
        });
        post(&app, &owner, form(&server, more)).await.assert_redirect();
        let id = ServerDatabase::on(server.id).await?.unwrap().id;
        let now = async || ServerDatabase::find_or_fail(id).await;
        let runner = support::backups::server("0.17.0");
        runner.on_key("job.start", job("running", json!({})));
        Box::pin(database_programs::advance(&support::backups::remote(&runner), id)).await?;
        let silent = support::FakeRemote::new().refusing("Connection timed out");
        assert_eq!(Box::pin(database_programs::advance(&silent, id)).await?, Next::Silent);
        app.travel(3.hours());
        assert_eq!(Box::pin(database_programs::advance(&silent, id)).await?, Next::Over);
        assert_eq!(now().await?.state, ProgramState::Unclear);

        let choose = async |kind: &str, version: &str| {
            app.post(format!("/servers/{}/databases", server.public_id))
                .acting_as(&owner)
                .json(json!({ "kind": kind, "version": version }))
                .await
        };
        for (kind, version, field) in [("mysql", "9.7", "kind"), ("mariadb", "12.3", "version")] {
            let refused = choose(kind, version).await;
            refused.assert_status(422);
            let reason = refused.json()["errors"][field][0]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            assert!(
                reason.starts_with(&format!("Sokmo does not know yet whether MariaDB 11.8 is on {name}")),
                "{reason}"
            );
        }
        let page = app
            .get(format!("/servers/{}/databases", server.public_id))
            .acting_as(&owner)
            .await;
        let page = page.assert_inertia();
        assert!(
            page.prop("database_programs.offers.0.refusal")
                .is_some_and(Value::is_string)
        );
        let page = page.equals("database_programs.offers.1.refusal", json!(null));
        let page = page.equals("database_programs.offers.1.suggested", "11.8");
        let versions = page
            .prop("database_programs.offers.1.versions")
            .and_then(Value::as_array);
        assert_eq!(versions.map(Vec::len), Some(1));

        // Its job still runs there: what is missing now can come.
        care(
            &app,
            &server,
            job("running", json!({})),
            json!([there("postgresql", "18.1")]),
        )
        .await;
        choose("mysql", "9.7").await.assert_status(422);

        let site = async || Site::query().latest(Site::id).first_or_fail().await;
        assert_eq!(site().await?.setup_status, SetupStatus::Failed);
        let programs = [Some(("postgresql", "18.1")), found.map(|version| ("mariadb", version))];
        let programs: Vec<_> = programs
            .into_iter()
            .flatten()
            .map(|(kind, version)| there(kind, version))
            .collect();
        care(&app, &server, support::backups::unknown(), json!(programs)).await;
        let added = now().await?;
        if found.is_some() {
            assert_eq!(
                (added.kind.as_str(), added.version.as_str(), added.state, added.error),
                ("mariadb", "11.8", ProgramState::Ready, None)
            );
            assert_eq!(site().await?.setup_status, SetupStatus::Pending);
            Box::pin(database_programs::move_along()).await?;
            queue.assert_pushed_times::<SetUpSite>(1);
        } else {
            assert_eq!(added.state, ProgramState::Failed);
            assert!(added.finished_at.is_some());
            choose("mysql", "9.7").await.assert_redirect();
            assert_eq!(now().await?.kind, "mysql");
        }
    }
    Ok(())
}

/// Asks for MySQL or MariaDB on the page of a server.
async fn choose(app: &Application, user: &User, server: &Server, kind: &str, version: &str) -> TestResponse {
    app.post(format!("/servers/{}/databases", server.public_id))
        .acting_as(user)
        .json(json!({ "kind": kind, "version": version }))
        .await
}

/// A server that Sokmo lost while it installed MariaDB 11.8.
async fn lost(app: &Application, user: &User, team: &Team, name: &str) -> laravel::Result<(Server, ServerDatabase)> {
    let mut server = server(team, name, ServerRole::AppDatabase, 4 * GIB).await?;
    update!(server {
        agent_version: "0.17.0"
    })
    .await?;
    choose(app, user, &server, "mariadb", "11.8").await.assert_redirect();
    let id = ServerDatabase::on(server.id).await?.unwrap().id;
    let runner = support::backups::server("0.17.0");
    runner.on_key("job.start", job("running", json!({})));
    Box::pin(database_programs::advance(&support::backups::remote(&runner), id)).await?;
    let silent = support::FakeRemote::new().refusing("Connection timed out");
    Box::pin(database_programs::advance(&silent, id)).await?;
    app.travel(3.hours());
    Box::pin(database_programs::advance(&silent, id)).await?;
    let added = ServerDatabase::find_or_fail(id).await?;
    assert!(added.state == ProgramState::Unclear && added.job_id.is_some());
    Ok((server, added))
}

#[laravel::test]
async fn an_installation_confirmed_after_two_hours_still_names_who_asked(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, added) = lost(&app, &owner, &team, "app-1").await?;
    assert_eq!(added.actor, owner.name);
    confirm_installation(&app, &team, &server, "11.8.4", (ActorType::User, &owner.name)).await
}

#[laravel::test]
async fn a_lost_job_still_names_who_sent_it_after_somebody_else_retries(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, added) = lost(&app, &owner, &team, "app-1").await?;
    let admin = User::factory()
        .recycle(&team)
        .with_role(TeamRole::Admin)
        .create()
        .name("Jo")
        .await?;
    choose(&app, &admin, &server, "mariadb", "11.8").await.assert_redirect();
    let silent = support::FakeRemote::new().refusing("Connection timed out");
    assert_eq!(
        Box::pin(database_programs::advance(&silent, added.id)).await?,
        Next::Over
    );
    let retry = ServerDatabase::find_or_fail(added.id).await?;
    assert_eq!(retry.job_id, added.job_id);
    assert_eq!(retry.actor, owner.name);
    confirm_installation(&app, &team, &server, "11.8.4", (ActorType::User, &owner.name)).await
}

/// The agent refuses a job for another version, so that job did not install what is there.
#[laravel::test]
async fn a_lost_job_gets_no_credit_for_another_version(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, _) = lost(&app, &owner, &team, "app-1").await?;
    confirm_installation(&app, &team, &server, "12.3.1", (ActorType::Sokmo, "Sokmo")).await
}

/// Without a lost job there is nobody else to keep.
#[laravel::test]
async fn a_new_request_after_one_that_never_reached_the_server_has_its_own_name(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut server = server(&team, "app-1", ServerRole::AppDatabase, 4 * GIB).await?;
    update!(server {
        agent_version: "0.17.0"
    })
    .await?;
    choose(&app, &owner, &server, "mysql", "8.4").await.assert_redirect();
    let mut added = ServerDatabase::on(server.id).await?.unwrap();
    update!(added {
        state: ProgramState::Failed
    })
    .await?;
    let admin = User::factory()
        .recycle(&team)
        .with_role(TeamRole::Admin)
        .create()
        .name("Jo")
        .await?;
    choose(&app, &admin, &server, "mariadb", "11.8").await.assert_redirect();
    let asked = ServerDatabase::find_or_fail(added.id).await?;
    assert_eq!((asked.actor, asked.retry_actor), (admin.name, None));
    Ok(())
}

#[laravel::test]
async fn an_installation_found_after_a_restore_without_a_sent_job_names_sokmo(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut server = server(&team, "app-1", ServerRole::AppDatabase, 4 * GIB).await?;
    update!(server {
        agent_version: "0.17.0"
    })
    .await?;
    choose(&app, &owner, &server, "mariadb", "11.8").await.assert_redirect();
    let mut added = ServerDatabase::on(server.id).await?.unwrap();
    assert!(added.job_id.is_none());
    // A panel restore interrupts the request without writing a failure in the Diary.
    update!(added {
        state: ProgramState::Unclear
    })
    .await?;
    confirm_installation(&app, &team, &server, "11.8.4", (ActorType::Sokmo, "Sokmo")).await
}

async fn confirm_installation(
    app: &Application,
    team: &Team,
    server: &Server,
    version: &str,
    who: (ActorType, &str),
) -> laravel::Result<()> {
    let programs = json!([there("postgresql", "18.1"), there("mariadb", version)]);
    care(app, server, support::backups::unknown(), programs).await;
    credited(team, server, who).await
}

/// Who the Diary and "What changed" name for the program that is ready on this server.
async fn credited(team: &Team, server: &Server, (actor, name): (ActorType, &str)) -> laravel::Result<()> {
    let site = Site::factory().recycle(team).recycle(server).create().await?;
    let success = AuditLog::query()
        .filter(AuditLog::action.eq("server.database_install") & AuditLog::result.eq("succeeded"))
        .filter(AuditLog::target.eq(&server.name))
        .first_or_fail()
        .await?;
    assert_eq!(success.actor_type, actor);
    assert_eq!(success.actor_name, name);
    let changed = app::actions::what_changed::WhatChanged::before(&site, laravel::now().timestamp()).await?;
    let install = changed
        .changes
        .iter()
        .find(|change| change.what.contains("MariaDB") || change.what.contains("MySQL"))
        .unwrap();
    assert_eq!(install.by.as_deref(), Some(name));
    Ok(())
}

/// The job whose end nobody heard can still work, or be done, so a new try begins with it.
#[laravel::test]
async fn a_new_try_first_asks_about_the_lost_job(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let admin = User::factory()
        .recycle(&team)
        .with_role(TeamRole::Admin)
        .create()
        .name("Jo")
        .await?;
    let mariadb = json!([there("postgresql", "18.1"), there("mariadb", "11.8.4")]);
    let nothing = json!([there("postgresql", "18.1")]);
    for (name, answer, programs, state, sent) in [
        (
            "done",
            job("succeeded", json!({})),
            &mariadb,
            ProgramState::Ready,
            false,
        ),
        (
            "works",
            job("running", json!({})),
            &nothing,
            ProgramState::Installing,
            false,
        ),
        (
            "forgot",
            support::backups::unknown(),
            &mariadb,
            ProgramState::Ready,
            false,
        ),
        (
            "failed",
            job("failed", json!({})),
            &nothing,
            ProgramState::Installing,
            true,
        ),
    ] {
        let (server, before) = lost(&app, &owner, &team, name).await?;
        choose(&app, &owner, &server, "mariadb", "11.8").await.assert_redirect();
        // The server does not answer yet. That says nothing about the job.
        let silent = support::FakeRemote::new().refusing("Connection timed out");
        assert_eq!(
            Box::pin(database_programs::advance(&silent, before.id)).await?,
            Next::Over
        );
        let added = ServerDatabase::find_or_fail(before.id).await?;
        assert_eq!(
            (added.state, added.job_id),
            (ProgramState::Unclear, before.job_id),
            "{name}"
        );
        choose(&app, &owner, &server, "mysql", "9.7").await.assert_status(422);

        choose(&app, &admin, &server, "mariadb", "11.8").await.assert_redirect();
        let runner = support::backups::server("0.17.0");
        runner.on_key("job.status", answer);
        runner.on_key("database.status", FakeResponse::ok().stdout(programs.to_string()));
        runner.on_key("job.start", job("running", json!({})));
        for _ in 0..2 {
            Box::pin(database_programs::advance(
                &support::backups::remote(&runner),
                before.id,
            ))
            .await?;
        }
        let added = ServerDatabase::find_or_fail(before.id).await?;
        assert_eq!(added.state, state, "{name}: {:?}", added.error);
        assert_eq!(runner.keys().iter().any(|key| key == "job.start"), sent, "{name}");
        assert_eq!(added.job_id != before.job_id, sent, "{name}");
        assert_eq!(&added.actor, if sent { &admin.name } else { &owner.name }, "{name}");
        if state == ProgramState::Ready {
            credited(&team, &server, (ActorType::User, &owner.name)).await?;
        }
    }
    Ok(())
}

/// The server answers, and only a newer Sokmo understands it. So the try goes on, and the sites wait with it.
#[laravel::test]
async fn a_new_try_waits_for_an_update_of_the_panel(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, before) = lost(&app, &owner, &team, "app-1").await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        server_id: server.id,
        port: 3999,
        database: "local",
        database_kind: "mariadb",
        setup_status: SetupStatus::Failed,
        setup_error: Some("MariaDB is not there."),
    })
    .await?;
    choose(&app, &owner, &server, "mariadb", "11.8").await.assert_redirect();
    let runner = support::backups::server("0.17.0");
    runner.on_key("job.status", support::backups::from_the_future());
    for hours in [0, 3, 3] {
        app.travel(hours.hours());
        let next = Box::pin(database_programs::advance(
            &support::backups::remote(&runner),
            before.id,
        ))
        .await?;
        let added = ServerDatabase::find_or_fail(before.id).await?;
        assert_eq!((next, added.state), (Next::Silent, ProgramState::Installing));
        assert_eq!(added.job_id, before.job_id);
        assert!(added.error.unwrap().contains("is newer than this Sokmo. Update Sokmo"));
        let site = Site::find_or_fail(site.id).await?;
        assert_eq!((site.setup_status, site.setup_error), (SetupStatus::Pending, None));
    }

    let runner = support::backups::server("0.17.0");
    runner.on_key("job.status", job("succeeded", json!({})));
    let programs = json!([there("postgresql", "18.1"), there("mariadb", "11.8.4")]);
    runner.on_key("database.status", FakeResponse::ok().stdout(programs.to_string()));
    Box::pin(database_programs::advance(
        &support::backups::remote(&runner),
        before.id,
    ))
    .await?;
    let added = ServerDatabase::find_or_fail(before.id).await?;
    assert_eq!((added.state, added.error), (ProgramState::Ready, None));
    Ok(())
}

/// Packages without their last step bind the server to their program and version. The agent says so.
#[laravel::test]
async fn an_installation_that_ended_halfway_stays_the_only_choice(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let half = json!([there("postgresql", "18.1"), { "kind": "mariadb", "version": "11.8", "unfinished": true }]);
    for (name, heard) in [("cut", false), ("failed", true)] {
        let (server, added) = if heard {
            // The panel heard that it failed, and asks at once what is left.
            let mut server = server(&team, name, ServerRole::AppDatabase, 4 * GIB).await?;
            update!(server {
                agent_version: "0.17.0"
            })
            .await?;
            choose(&app, &owner, &server, "mariadb", "11.8").await.assert_redirect();
            let id = ServerDatabase::on(server.id).await?.unwrap().id;
            let runner = support::backups::server("0.17.0");
            runner.on_key("job.start", job("running", json!({})));
            runner.on_key("job.status", job("failed", json!({ "problem": "interrupted" })));
            runner.on_key("database.status", FakeResponse::ok().stdout(half.to_string()));
            for _ in 0..2 {
                Box::pin(database_programs::advance(&support::backups::remote(&runner), id)).await?;
            }
            (server, ServerDatabase::find_or_fail(id).await?)
        } else {
            let (server, added) = lost(&app, &owner, &team, name).await?;
            care(&app, &server, support::backups::unknown(), half.clone()).await;
            (server, ServerDatabase::find_or_fail(added.id).await?)
        };
        assert!(
            added.state == ProgramState::Failed && added.finished_at.is_some(),
            "{name}"
        );
        let error = added.error.unwrap();
        assert_eq!(
            error.contains("MariaDB 11.8 is only partly installed there."),
            !heard,
            "{error}"
        );
        for (kind, version, field) in [("mysql", "9.7", "kind"), ("mariadb", "12.3", "version")] {
            let refused = choose(&app, &owner, &server, kind, version).await;
            refused.assert_status(422);
            let reason = refused.json()["errors"][field][0].to_string();
            assert!(
                reason.contains(&format!("MariaDB 11.8 is only partly installed on {name}")),
                "{reason}"
            );
        }
        let page = app.get("/sites/create").acting_as(&owner).await;
        let servers = page.assert_inertia().page().props["servers"].clone();
        let host = servers
            .as_array()
            .unwrap()
            .iter()
            .find(|one| one["name"] == name)
            .unwrap();
        assert_eq!(
            host["databases"]["reserved"],
            json!({ "kind": "mariadb", "version": "11.8" })
        );
        // Somebody took it off the server.
        care(
            &app,
            &server,
            support::backups::unknown(),
            json!([there("postgresql", "18.1")]),
        )
        .await;
        choose(&app, &owner, &server, "mysql", "9.7").await.assert_redirect();
    }
    Ok(())
}

/// A panel before this one wrote an end down that nobody had heard.
#[laravel::test]
async fn an_old_failure_ends_when_the_server_has_the_program(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    for (name, job_id) in [("old", Some(laravel::str::uuid7())), ("never-sent", None)] {
        let mut server = server(&team, name, ServerRole::AppDatabase, 4 * GIB).await?;
        update!(server {
            agent_version: "0.17.0"
        })
        .await?;
        let mut added = mysql_on(&server, "8.4", ProgramState::Failed).await?;
        update!(added {
            job_id,
            finished_at: Some(laravel::now().timestamp()),
            error: Some("Sokmo could not reach it for two hours."),
        })
        .await?;
        // What failed and is not there stays as it is.
        let nothing = json!([there("postgresql", "18.1")]);
        care(&app, &server, support::backups::unknown(), nothing).await;
        let added = ServerDatabase::find_or_fail(added.id).await?;
        assert_eq!(added.error.as_deref(), Some("Sokmo could not reach it for two hours."));

        let programs = json!([there("postgresql", "18.1"), there("mysql", "8.4.11")]);
        care(&app, &server, support::backups::unknown(), programs).await;
        let added = ServerDatabase::find_or_fail(added.id).await?;
        assert_eq!((added.state, added.error), (ProgramState::Ready, None), "{name}");
        choose(&app, &owner, &server, "mariadb", "12.3")
            .await
            .assert_status(422);
    }
    Ok(())
}

/// The care of a server finds the program while somebody presses "Try again".
#[laravel::test(app = support::lost_answers::app_that_loses_answers)]
async fn a_new_try_never_forgets_what_was_just_found(app: Application) -> laravel::Result<()> {
    support::lost_answers::ready(&app).await;
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, added) = lost(&app, &owner, &team, "app-1").await?;
    let found = tokio::sync::Notify::new();
    let care = db::transaction(async |_| {
        let mut added = ServerDatabase::query().lock_for_update().find_or_fail(added.id).await?;
        update!(added {
            state: ProgramState::Ready,
            finished_at: Some(laravel::now().timestamp()),
        })
        .await?;
        found.notify_one();
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        Ok(())
    });
    let again = async {
        found.notified().await;
        choose(&app, &owner, &server, "mariadb", "11.8").await
    };
    let (saved, again) = tokio::join!(care, again);
    saved?;
    again.assert_status(422);
    assert_eq!(ServerDatabase::find_or_fail(added.id).await?.state, ProgramState::Ready);
    Ok(())
}

/// The job failed, and the connection broke before the server said what is left.
#[laravel::test]
async fn a_failure_keeps_its_choice_until_the_server_says_what_is_left(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut server = server(&team, "app-1", ServerRole::AppDatabase, 4 * GIB).await?;
    update!(server {
        agent_version: "0.17.0"
    })
    .await?;
    choose(&app, &owner, &server, "mariadb", "11.8").await.assert_redirect();
    let id = ServerDatabase::on(server.id).await?.unwrap().id;
    let runner = support::backups::server("0.17.0");
    runner.on_key("job.start", job("running", json!({})));
    runner.on_key("job.status", job("failed", json!({ "problem": "packages_failed" })));
    runner.on_key("database.status", FakeResponse::exit(255));
    for _ in 0..2 {
        Box::pin(database_programs::advance(&support::backups::remote(&runner), id)).await?;
    }
    assert_eq!(ServerDatabase::find_or_fail(id).await?.state, ProgramState::Unclear);
    choose(&app, &owner, &server, "mysql", "9.7").await.assert_status(422);
    // Nor does a question that fails open it.
    let failed = || job("failed", json!({ "problem": "packages_failed" }));
    care_with(
        &app,
        &server,
        failed(),
        FakeResponse::exit(1).stderr("dpkg-query failed"),
    )
    .await;
    choose(&app, &owner, &server, "mysql", "9.7").await.assert_status(422);
    care(&app, &server, failed(), json!([there("postgresql", "18.1")])).await;
    choose(&app, &owner, &server, "mysql", "9.7").await.assert_redirect();
    Ok(())
}

/// Nobody can read how the job ended, so what the server has decides.
#[laravel::test]
async fn a_damaged_record_of_the_job_leaves_it_to_what_is_there(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let postgres = there("postgresql", "18.1");
    let half = json!({ "kind": "mariadb", "version": "11.8", "unfinished": true });
    for (name, programs, state, mysql) in [
        (
            "whole",
            json!([postgres, there("mariadb", "11.8.4")]),
            ProgramState::Ready,
            422,
        ),
        ("half", json!([postgres, half]), ProgramState::Failed, 422),
        ("nothing", json!([postgres]), ProgramState::Failed, 302),
    ] {
        let (server, before) = lost(&app, &owner, &team, name).await?;
        care(&app, &server, damaged(), programs).await;
        let added = ServerDatabase::find_or_fail(before.id).await?;
        assert_eq!((added.state, added.finished_at.is_some()), (state, true), "{name}");
        choose(&app, &owner, &server, "mysql", "9.7").await.assert_status(mysql);
    }

    // The same for somebody who does not wait for the care of the server.
    for (name, programs, sent) in [
        ("whole-again", json!([postgres, there("mariadb", "11.8.4")]), false),
        ("half-again", json!([postgres, half]), true),
    ] {
        let (server, before) = lost(&app, &owner, &team, name).await?;
        choose(&app, &owner, &server, "mariadb", "11.8").await.assert_redirect();
        let runner = support::backups::server("0.17.0");
        runner.on_key("job.status", damaged());
        runner.on_key("job.unit", FakeResponse::ok().stdout("inactive"));
        runner.on_key("database.status", FakeResponse::ok().stdout(programs.to_string()));
        runner.on_key("job.start", job("running", json!({})));
        for _ in 0..2 {
            Box::pin(database_programs::advance(
                &support::backups::remote(&runner),
                before.id,
            ))
            .await?;
        }
        let state = if sent {
            ProgramState::Installing
        } else {
            ProgramState::Ready
        };
        assert_eq!(ServerDatabase::find_or_fail(before.id).await?.state, state, "{name}");
        assert_eq!(runner.keys().iter().any(|key| key == "job.start"), sent, "{name}");
    }
    Ok(())
}

/// The care of the server and the installation ask in different workers.
#[laravel::test]
async fn an_answer_that_comes_late_replaces_no_newer_one(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, _) = lost(&app, &owner, &team, "app-1").await?;
    let half = json!([there("postgresql", "18.1"), { "kind": "mariadb", "version": "11.8", "unfinished": true }]);
    care(&app, &server, support::backups::unknown(), half).await;
    // Somebody asked a minute later than the next question, and heard this first.
    update!(ServerDatabaseReport::query().filter(ServerDatabaseReport::server_id.eq(server.id)) {
        answered_at: laravel::now().plus(1.minute()).timestamp(),
    })
    .await?;
    let nothing = json!([there("postgresql", "18.1")]);
    care(&app, &server, support::backups::unknown(), nothing.clone()).await;
    choose(&app, &owner, &server, "mysql", "9.7").await.assert_status(422);
    app.travel(2.minutes());
    care(&app, &server, support::backups::unknown(), nothing).await;
    choose(&app, &owner, &server, "mysql", "9.7").await.assert_redirect();
    Ok(())
}

#[laravel::test]
async fn a_lost_job_that_succeeded_is_done_with_that_one_answer(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, before) = lost(&app, &owner, &team, "app-1").await?;
    choose(&app, &owner, &server, "mariadb", "11.8").await.assert_redirect();
    // The connection breaks again right after it.
    let runner = support::backups::server("0.17.0");
    runner.on_key("job.status", job("succeeded", json!({})));
    runner.on_key("database.status", FakeResponse::exit(255));
    let next = Box::pin(database_programs::advance(
        &support::backups::remote(&runner),
        before.id,
    ))
    .await?;
    assert_eq!(next, Next::Over);
    assert_eq!(
        ServerDatabase::find_or_fail(before.id).await?.state,
        ProgramState::Ready
    );
    Ok(())
}

/// The panel before this one took a try with another version, and the server refused it.
#[laravel::test]
async fn a_new_try_of_the_site_takes_the_version_that_is_half_there(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut server = server(&team, "app-1", ServerRole::AppDatabase, 4 * GIB).await?;
    update!(server {
        agent_version: "0.17.0"
    })
    .await?;
    let input = json!({ "database_kind": "mariadb", "database_version": "11.8" });
    post(&app, &owner, form(&server, input)).await.assert_redirect();
    let mut site = the_site().await?;
    update!(site {
        setup_status: SetupStatus::Failed
    })
    .await?;
    let mut added = the_program().await?;
    update!(added {
        version: "12.3",
        state: ProgramState::Failed,
        finished_at: Some(laravel::now().timestamp()),
    })
    .await?;
    let half = json!([there("postgresql", "18.1"), { "kind": "mariadb", "version": "11.8", "unfinished": true }]);
    care(&app, &server, support::backups::unknown(), half).await;
    app.travel(1.hour());
    let retry = app.post(format!("/sites/{}/setup", site.public_id)).acting_as(&owner);
    retry.json(json!({})).await.assert_redirect();
    let added = the_program().await?;
    assert_eq!(
        (added.version.as_str(), added.state),
        ("11.8", ProgramState::Installing)
    );
    Ok(())
}

/// Nobody waits two hours for a record that cannot be read.
#[laravel::test]
async fn a_running_job_with_a_damaged_record_ends_with_what_is_there(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let postgres = there("postgresql", "18.1");
    let half = json!({ "kind": "mariadb", "version": "11.8", "unfinished": true });
    let said = |programs: Value| FakeResponse::ok().stdout(programs.to_string());
    for (name, programs, state, mysql) in [
        (
            "whole",
            said(json!([postgres, there("mariadb", "11.8.4")])),
            ProgramState::Ready,
            422,
        ),
        ("half", said(json!([postgres, half])), ProgramState::Failed, 422),
        ("nothing", said(json!([postgres])), ProgramState::Failed, 302),
        ("silent", FakeResponse::exit(1), ProgramState::Installing, 422),
    ] {
        let mut server = server(&team, name, ServerRole::AppDatabase, 4 * GIB).await?;
        update!(server {
            agent_version: "0.17.0"
        })
        .await?;
        choose(&app, &owner, &server, "mariadb", "11.8").await.assert_redirect();
        let id = ServerDatabase::on(server.id).await?.unwrap().id;
        let runner = support::backups::server("0.17.0");
        runner.on_key("job.start", job("running", json!({})));
        runner.on_key("job.status", damaged());
        runner.on_key("job.unit", FakeResponse::ok().stdout("inactive"));
        runner.on_key("database.status", programs);
        for _ in 0..2 {
            Box::pin(database_programs::advance(&support::backups::remote(&runner), id)).await?;
        }
        assert_eq!(ServerDatabase::find_or_fail(id).await?.state, state, "{name}");
        app.travel(5.minutes());
        choose(&app, &owner, &server, "mysql", "9.7").await.assert_status(mysql);
    }
    Ok(())
}

/// The panel before this one asked for another version, and nobody heard how that ended.
#[laravel::test]
async fn a_new_try_takes_the_version_that_the_server_names_during_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let half = |kind: &str, version: &str| json!({ "kind": kind, "version": version, "unfinished": true });
    for (name, left, state, version, reason) in [
        ("half", half("mariadb", "11.8"), ProgramState::Installing, "11.8", None),
        ("whole", there("mariadb", "11.8.4"), ProgramState::Ready, "11.8", None),
        (
            "other",
            half("mysql", "9.7"),
            ProgramState::Failed,
            "9.7",
            Some("MySQL 9.7 is only partly installed on other"),
        ),
    ] {
        let (server, mut added) = lost(&app, &owner, &team, name).await?;
        update!(added { version: "12.3" }).await?;
        choose(&app, &owner, &server, "mariadb", "12.3").await.assert_redirect();
        let runner = support::backups::server("0.17.0");
        runner.on_key(
            "job.status",
            job("failed", json!({ "problem": "other_database_version" })),
        );
        let programs = json!([there("postgresql", "18.1"), left]).to_string();
        runner.on_key("database.status", FakeResponse::ok().stdout(programs));
        runner.on_key("job.start", job("running", json!({})));
        for _ in 0..2 {
            Box::pin(database_programs::advance(&support::backups::remote(&runner), added.id)).await?;
        }
        let added = ServerDatabase::find_or_fail(added.id).await?;
        assert_eq!((added.state, added.version.as_str()), (state, version), "{name}");
        let error = added.error.unwrap_or_default();
        assert!(error.starts_with(reason.unwrap_or_default()), "{error}");
        assert_eq!(reason.is_some(), !error.is_empty(), "{error}");
        let sent = runner
            .history()
            .into_iter()
            .filter(|command| command.key == "job.start");
        let sent: Vec<_> = sent
            .map(|command| String::from_utf8_lossy(&command.stdin.unwrap_or_default()).into_owned())
            .collect();
        assert_eq!(sent.len(), usize::from(state == ProgramState::Installing), "{name}");
        assert!(sent.iter().all(|sent| sent.contains("\"11.8\"")), "{sent:?}");
        if name == "other" {
            // The job was for MariaDB, so it did not install the MySQL that is ready later.
            let programs = json!([there("postgresql", "18.1"), there("mysql", "9.7.1")]);
            care(&app, &server, support::backups::unknown(), programs).await;
            credited(&team, &server, (ActorType::Sokmo, "Sokmo")).await?;
        }
    }
    Ok(())
}

/// "Try again" alone would fail again.
#[laravel::test]
async fn a_reason_that_the_server_gave_stays(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, before) = lost(&app, &owner, &team, "app-1").await?;
    let failed = job(
        "failed",
        json!({ "problem": "foreign_database", "in_the_way": "/var/lib/mysql/shop.sql" }),
    );
    care(&app, &server, failed, json!([there("postgresql", "18.1")])).await;
    let added = ServerDatabase::find_or_fail(before.id).await?;
    assert!(added.finished_at.is_some());
    let error = added.error.unwrap_or_default();
    assert!(
        error.starts_with("/var/lib/mysql/shop.sql is not from MariaDB."),
        "{error}"
    );
    Ok(())
}

/// The agent prints the cause below its own words.
fn damaged() -> FakeResponse {
    FakeResponse::exit(1).stderr("Error: Damaged job status\n\nCaused by:\n    expected value at line 1 column 1")
}

/// Only a damaged record of a job that ended leaves it to what the server has.
#[laravel::test]
async fn an_installation_goes_on_while_nobody_says_that_it_ended(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    for (name, answer, unit, state) in [
        ("late", FakeResponse::exit(124), "inactive", ProgramState::Installing),
        (
            "refused",
            FakeResponse::exit(1).stderr("sudo: a password is required"),
            "inactive",
            ProgramState::Installing,
        ),
        (
            "strange",
            FakeResponse::ok().stdout("{}"),
            "inactive",
            ProgramState::Installing,
        ),
        ("works", damaged(), "active", ProgramState::Installing),
        ("nobody-knows", damaged(), "", ProgramState::Installing),
        ("over", damaged(), "inactive", ProgramState::Failed),
    ] {
        let mut server = server(&team, name, ServerRole::AppDatabase, 4 * GIB).await?;
        update!(server {
            agent_version: "0.17.0"
        })
        .await?;
        choose(&app, &owner, &server, "mariadb", "11.8").await.assert_redirect();
        let id = ServerDatabase::on(server.id).await?.unwrap().id;
        let runner = support::backups::server("0.17.0");
        runner.on_key("job.start", job("running", json!({})));
        runner.on_key("job.status", answer);
        runner.on_key("job.unit", FakeResponse::ok().stdout(unit));
        let programs = json!([there("postgresql", "18.1")]).to_string();
        runner.on_key("database.status", FakeResponse::ok().stdout(programs));
        for _ in 0..2 {
            Box::pin(database_programs::advance(&support::backups::remote(&runner), id)).await?;
        }
        assert_eq!(ServerDatabase::find_or_fail(id).await?.state, state, "{name}");
    }
    Ok(())
}

/// The server has a whole other program, so that one counts, and nothing else is offered.
#[laravel::test]
async fn a_new_try_takes_over_another_program_that_is_there(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, before) = lost(&app, &owner, &team, "app-1").await?;
    let mut site = Site::factory().recycle(&team).recycle(&server).create().await?;
    update!(site {
        database: "local",
        database_kind: "mariadb",
        setup_status: SetupStatus::Failed,
    })
    .await?;
    choose(&app, &owner, &server, "mariadb", "11.8").await.assert_redirect();
    let runner = support::backups::server("0.17.0");
    runner.on_key(
        "job.status",
        job("failed", json!({ "problem": "other_database_program" })),
    );
    let programs = json!([there("postgresql", "18.1"), there("mysql", "9.7.4")]).to_string();
    runner.on_key("database.status", FakeResponse::ok().stdout(programs));
    Box::pin(database_programs::advance(
        &support::backups::remote(&runner),
        before.id,
    ))
    .await?;
    let added = ServerDatabase::find_or_fail(before.id).await?;
    assert_eq!(
        (added.kind.as_str(), added.version.as_str(), added.state, added.error),
        ("mysql", "9.7", ProgramState::Ready, None)
    );
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, SetupStatus::Failed);
    let reason = site.setup_error.unwrap_or_default();
    assert!(reason.contains("MySQL is on this server already."), "{reason}");
    choose(&app, &owner, &server, "mariadb", "11.8")
        .await
        .assert_status(422);
    // Nobody asked for MySQL, and Sokmo installed none.
    let diary =
        AuditLog::query().filter(AuditLog::action.eq("server.database_install") & AuditLog::result.ne("started"));
    let diary: Vec<_> = diary.order_by(AuditLog::id).get().await?.into_iter().collect();
    assert!(diary.iter().all(|entry| entry.result == "failed"));
    let said = diary.last().and_then(|entry| entry.meta.clone()).unwrap();
    assert_eq!(
        (&said["program"], &said["version"]),
        (&json!("MariaDB"), &json!("11.8"))
    );
    assert!(
        said["reason"]
            .as_str()
            .unwrap()
            .starts_with("MySQL is on this server already.")
    );
    Ok(())
}

/// The care of the server hears why the job failed, and not what it left.
#[laravel::test]
async fn a_reason_is_kept_while_nobody_knows_what_is_left(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (server, before) = lost(&app, &owner, &team, "app-1").await?;
    let mut lines = None;
    for _ in 0..2 {
        let failed = json!({ "problem": "foreign_database", "in_the_way": "/var/lib/mysql/shop.sql" });
        care_with(&app, &server, job("failed", failed), FakeResponse::exit(1)).await;
        let added = ServerDatabase::find_or_fail(before.id).await?;
        assert_eq!((added.state, added.job_id), (ProgramState::Unclear, before.job_id));
        let error = added.error.unwrap_or_default();
        assert!(
            error.starts_with("/var/lib/mysql/shop.sql is not from MariaDB."),
            "{error}"
        );
        assert_eq!(*lines.get_or_insert(added.log.len()), added.log.len());
    }
    assert_eq!(lines, Some(before.log.len() + 1));
    // Silence is no news.
    care_with(&app, &server, FakeResponse::exit(124), FakeResponse::exit(1)).await;
    let added = ServerDatabase::find_or_fail(before.id).await?;
    assert_eq!(Some(added.log.len()), lines);
    Ok(())
}

/// A worker that was slow to connect read the try before.
#[laravel::test]
async fn a_slow_worker_leaves_a_newer_try_alone(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    for (name, answers) in [("app-1", false), ("app-2", true)] {
        let mut server = server(&team, name, ServerRole::AppDatabase, 4 * GIB).await?;
        update!(server {
            agent_version: "0.17.0"
        })
        .await?;
        choose(&app, &owner, &server, "mysql", "9.7").await.assert_redirect();
        let id = ServerDatabase::on(server.id).await?.unwrap().id;
        let runner = support::backups::server("0.17.0");
        runner.on_key("job.start", job("running", json!({})));
        let mut slow = support::backups::remote(&runner);
        slow.connect_delay = Some(std::time::Duration::from_secs(1));
        let slow = if answers {
            slow
        } else {
            slow.refusing("Connection timed out")
        };
        let newer = async {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            let silent = support::FakeRemote::new().refusing("Connection timed out");
            Box::pin(database_programs::advance(&silent, id)).await?;
            choose(&app, &owner, &server, "mariadb", "11.8").await.assert_redirect();
            Ok::<_, laravel::Error>(())
        };
        let (older, newer) = tokio::join!(Box::pin(database_programs::advance(&slow, id)), newer);
        older?;
        newer?;
        let added = ServerDatabase::find_or_fail(id).await?;
        assert_eq!(
            (added.kind.as_str(), added.version.as_str(), added.state, added.job_id),
            ("mariadb", "11.8", ProgramState::Installing, None),
            "{name}"
        );
        assert!(!runner.keys().contains(&"job.start".to_owned()));
    }
    Ok(())
}

/// Two workers have the same try, and only one of them reaches the server.
#[laravel::test]
async fn a_worker_that_cannot_connect_leaves_the_job_of_another(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut server = server(&team, "app-1", ServerRole::AppDatabase, 4 * GIB).await?;
    update!(server {
        agent_version: "0.17.0"
    })
    .await?;
    choose(&app, &owner, &server, "mariadb", "11.8").await.assert_redirect();
    let id = ServerDatabase::on(server.id).await?.unwrap().id;
    let mut slow = support::FakeRemote::new().refusing("Connection timed out");
    slow.connect_delay = Some(std::time::Duration::from_secs(1));
    let runner = support::backups::server("0.17.0");
    runner.on_key("job.start", job("running", json!({})));
    let other = async {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        Box::pin(database_programs::advance(&support::backups::remote(&runner), id)).await
    };
    let (one, two) = tokio::join!(Box::pin(database_programs::advance(&slow, id)), other);
    one?;
    two?;
    let added = ServerDatabase::find_or_fail(id).await?;
    assert!(added.installing() && added.job_id.is_some(), "{:?}", added.error);
    Ok(())
}

/// The installation finds MySQL while somebody makes a site that would wait for MariaDB.
#[laravel::test(app = support::lost_answers::app_that_loses_answers)]
async fn a_new_site_never_waits_for_an_installation_that_just_ended(app: Application) -> laravel::Result<()> {
    support::lost_answers::ready(&app).await;
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut server = server(&team, "app-1", ServerRole::AppDatabase, 4 * GIB).await?;
    update!(server {
        agent_version: "0.17.0"
    })
    .await?;
    choose(&app, &owner, &server, "mariadb", "11.8").await.assert_redirect();
    let id = ServerDatabase::on(server.id).await?.unwrap().id;
    let found = tokio::sync::Notify::new();
    let ends = db::transaction(async |_| {
        let mut added = ServerDatabase::query().lock_for_update().find_or_fail(id).await?;
        update!(added {
            kind: "mysql",
            version: "9.7",
            state: ProgramState::Ready,
        })
        .await?;
        found.notify_one();
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        Ok(())
    });
    let site = async {
        found.notified().await;
        let input = json!({ "database_kind": "mariadb", "database_version": "11.8" });
        error(&app, &owner, form(&server, input), "database_kind").await
    };
    let (ended, refused) = tokio::join!(ends, site);
    ended?;
    assert_eq!(
        refused,
        "MySQL is on this server already. A server has MySQL or MariaDB, not both."
    );
    assert_eq!(Site::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn an_answer_of_a_newer_agent_does_not_end_an_installation(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut server = server(&team, "app-1", ServerRole::AppDatabase, 4 * GIB).await?;
    update!(server {
        agent_version: "0.17.0"
    })
    .await?;
    choose(&app, &owner, &server, "mariadb", "11.8").await.assert_redirect();
    let id = the_program().await?.id;
    let runner = support::backups::server("0.17.0");
    runner.on_key("job.start", support::backups::from_the_future());
    runner.on_key("job.status", support::backups::unknown());
    let next = Box::pin(database_programs::advance(&support::backups::remote(&runner), id)).await?;
    assert_eq!(next, Next::Ask);

    let runner = support::backups::server("0.17.0");
    runner.on_key("job.status", support::backups::from_the_future());
    for hours in [0, 3, 3] {
        app.travel(hours.hours());
        let next = Box::pin(database_programs::advance(&support::backups::remote(&runner), id)).await?;
        let added = the_program().await?;
        assert_eq!((next, added.state), (Next::Silent, ProgramState::Installing));
        let note = added.error.unwrap();
        assert!(
            note.contains("is newer than this Sokmo") && note.contains("Update Sokmo"),
            "{note}"
        );
    }
    app.travel(3.hours());
    let silent = support::FakeRemote::new().refusing("Connection timed out");
    assert_eq!(Box::pin(database_programs::advance(&silent, id)).await?, Next::Silent);
    Ok(())
}

/// The page of the site says what a person has to do, and not that the server was away.
#[laravel::test]
async fn a_failed_site_hears_the_reason_that_comes_later(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut server = server(&team, "app-1", ServerRole::AppDatabase, 4 * GIB).await?;
    update!(server {
        agent_version: "0.17.0"
    })
    .await?;
    let input = json!({ "database_kind": "mariadb", "database_version": "11.8" });
    post(&app, &owner, form(&server, input)).await.assert_redirect();
    let id = the_program().await?.id;
    let runner = support::backups::server("0.17.0");
    runner.on_key("job.start", job("running", json!({})));
    Box::pin(database_programs::advance(&support::backups::remote(&runner), id)).await?;
    let silent = support::FakeRemote::new().refusing("Connection timed out");
    Box::pin(database_programs::advance(&silent, id)).await?;
    app.travel(3.hours());
    Box::pin(database_programs::advance(&silent, id)).await?;
    let mut site = the_site().await?;
    let original = site.setup_error.clone().unwrap_or_default();
    assert!(original.contains("for two hours"));
    update!(site {
        setup_error: "Waiting for the server."
    })
    .await?;
    let copy = async |port: i32, code: Option<&str>| -> laravel::Result<u64> {
        let mut copy = Site::factory().recycle(&team).create().await?;
        update!(copy {
            server_id: server.id,
            port,
            database: "local",
            database_kind: "mariadb",
            setup_status: SetupStatus::Failed,
            setup_error: &original,
            setup_error_code: code,
        })
        .await?;
        Ok(copy.id)
    };
    let legacy = copy(3997, None).await?;
    let newer = copy(3998, Some("newer")).await?;
    // It failed in an earlier try, and a restore of the panel holds it since.
    let held = copy(3996, Some("database_install")).await?;
    let mut held = Site::find_or_fail(held).await?;
    update!(held {
        setup_held: true,
        setup_error: Some("MariaDB 11.8 could not be installed on app-1. No package source answered."),
    })
    .await?;
    // Another site failed for a reason of its own.
    let mut other = Site::factory().recycle(&team).create().await?;
    update!(other {
        server_id: server.id,
        port: 3999,
        database: "local",
        database_kind: "mariadb",
        setup_status: SetupStatus::Failed,
        setup_error: Some("The domain is taken."),
    })
    .await?;

    let failed = job(
        "failed",
        json!({ "problem": "foreign_database", "in_the_way": "/var/lib/mysql/shop.sql" }),
    );
    care(&app, &server, failed, json!([there("postgresql", "18.1")])).await;
    let site = Site::find_or_fail(site.id).await?;
    let wanted = "MariaDB 11.8 could not be installed on app-1. /var/lib/mysql/shop.sql is not from MariaDB.";
    assert!(site.setup_error.as_deref().unwrap_or_default().starts_with(wanted));
    let legacy = Site::find_or_fail(legacy).await?;
    assert_eq!(legacy.setup_error, site.setup_error);
    let kept = Site::find_or_fail(held.id).await?;
    assert_eq!(kept.setup_error, held.setup_error);
    assert_eq!(legacy.setup_error_code.as_deref(), Some("database_install"));
    let newer = Site::find_or_fail(newer).await?;
    assert_eq!(newer.setup_error, Some(original));
    let other = Site::find_or_fail(other.id).await?;
    assert_eq!(other.setup_error.as_deref(), Some("The domain is taken."));
    let log = ServerDatabase::find_or_fail(id).await?.log;
    assert!(log.last().unwrap().text.starts_with("/var/lib/mysql/shop.sql"));
    Ok(())
}

#[path = "../../database/migrations/2026_12_26_000580_say_when_an_installation_is_unclear.rs"]
mod unclear_installations;

#[laravel::test]
async fn an_installation_that_was_lost_before_the_upgrade_is_unclear(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let mut rows = Vec::new();
    for (name, job_id, finished, state) in [
        ("lost", true, false, ProgramState::Unclear),
        ("known", true, true, ProgramState::Failed),
        ("never-sent", false, false, ProgramState::Failed),
    ] {
        let server = server(&team, name, ServerRole::AppDatabase, 4 * GIB).await?;
        let mut added = mysql_on(&server, "8.4", ProgramState::Failed).await?;
        update!(added {
            job_id: job_id.then(laravel::str::uuid7),
            finished_at: finished.then(|| laravel::now().timestamp()),
        })
        .await?;
        rows.push((name, added.id, state));
    }
    db::transaction(async |tx| unclear_installations::migrate(tx).await).await?;
    for (name, id, state) in rows {
        assert_eq!(ServerDatabase::find_or_fail(id).await?.state, state, "{name}");
    }
    Ok(())
}

/// What the copy knows about these sites is old, so only a person sets one of them up again.
#[laravel::test]
async fn a_program_that_is_found_after_a_restore_starts_no_old_setup(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    for (name, found) in [("missing", false), ("found", true)] {
        let (server, _) = lost(&app, &owner, &team, name).await?;
        let mut ids = Vec::new();
        for status in [SetupStatus::Pending, SetupStatus::Failed] {
            let (mut site, _) = support::site_with_releases(&team, 1).await?;
            update!(site {
                server_id: server.id,
                database: "local",
                database_kind: "mariadb",
                setup_status: status,
                setup_error: Some("An old reason."),
            })
            .await?;
            ids.push(site.id);
        }
        let statuses = async || {
            let sites = Site::query().filter(Site::id.is_in(ids.clone())).order_by(Site::id);
            sites.pluck(Site::setup_status).await
        };
        app.command("sokmo:after-restore").await.assert_successful();
        queue.assert_not_pushed::<SetUpSite>();
        let mut programs = vec![there("postgresql", "18.1")];
        if found {
            programs.push(there("mariadb", "11.8.4"));
        }
        care(&app, &server, support::backups::unknown(), json!(programs)).await;
        let added = ServerDatabase::on(server.id).await?.unwrap();
        let state = if found {
            ProgramState::Ready
        } else {
            ProgramState::Failed
        };
        assert_eq!(added.state, state);
        queue.assert_not_pushed::<SetUpSite>();
        assert_eq!(statuses().await?, [SetupStatus::Failed; 2]);

        let site = Site::find_or_fail(ids[0]).await?;
        let again = app
            .post(format!("/sites/{}/setup", site.public_id))
            .acting_as(&owner)
            .await;
        again.assert_redirect().assert_session_missing("errors");
        if found {
            queue.assert_pushed_times::<SetUpSite>(1);
            queue.assert_pushed_where::<SetUpSite>(|job| job.site_id == ids[0]);
        } else {
            // It waits for the program, and the other one stays.
            assert_eq!(statuses().await?, [SetupStatus::Pending, SetupStatus::Failed]);
        }
    }
    Ok(())
}
