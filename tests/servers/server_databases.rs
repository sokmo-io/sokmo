//! MySQL and MariaDB on a server: who may add it, where it fits, how the installation goes, and what the page shows.

use crate::support;

use app::actions::php_settings::PhpValues;
use app::actions::{agent_updates, database_programs, server_removal};
use app::jobs::{InstallDatabase, ServerUpkeep};
use app::models::{
    AuditLog, ConnectToken, Membership, ProgramState, Runtime, Server, ServerDatabase, ServerDatabaseReport,
    ServerMetric, ServerRole, Site, SiteDatabase, Team, TeamRole, User,
};
use app::services::jobs::Next;
use app::services::remote::Remote;
use app::services::ssh_keys;
use laravel::db;
use laravel::model::{create, joined, update};
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::job::JobWork;
use sokmo_engine::{FakeResponse, FakeRunner};

const GIB: i64 = 1024 * 1024 * 1024;

async fn server(team: &Team, role: ServerRole, memory: i64) -> laravel::Result<Server> {
    let mut server = Server::factory()
        .recycle(team)
        .create()
        .name("sg-prod-1")
        .role(role)
        .await?;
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
        mem_used_bytes: Some(GIB),
    })
    .await?;
    Ok(server)
}

async fn add(app: &Application, user: &User, server: &Server, version: &str) -> laravel::testing::TestResponse {
    app.post(format!("/servers/{}/databases", server.public_id))
        .acting_as(user)
        .from(&format!("/servers/{}/databases", server.public_id))
        .json(json!({ "kind": "mysql", "version": version }))
        .await
}

/// Why it is refused, for a person who may add it.
async fn refusal(app: &Application, user: &User, server: &Server) -> String {
    let response = add(app, user, server, "9.7").await;
    response.assert_status(422);
    let errors = response.json();
    errors["errors"]["kind"][0].as_str().unwrap_or_default().to_owned()
}

fn job(state: &str, step: &str, more: Value) -> FakeResponse {
    let mut status = json!({
        "answer": "job", "id": "x", "kind": "install_database", "state": state, "step": step, "started_at": 1,
        "updated_at": 9, "finished_at": (state != "running").then_some(9), "bytes": 0, "problem": null
    });
    for (key, value) in more.as_object().into_iter().flatten() {
        status[key] = value.clone();
    }
    FakeResponse::ok().stdout(status.to_string())
}

/// What the agent of a server with 4 GB says once MySQL is there.
fn programs() -> FakeResponse {
    FakeResponse::ok().stdout(
        json!([
            { "kind": "postgresql", "version": "18.1", "running": true, "memory_bytes": 94_371_840,
              "memory_limit_bytes": 939_524_096, "connections": 7, "max_connections": 100 },
            { "kind": "mysql", "version": "9.7.4", "running": true, "memory_bytes": 230_686_720,
              "memory_limit_bytes": 1_040_187_392, "connections": 0, "max_connections": 60 }
        ])
        .to_string(),
    )
}

async fn step(added: &ServerDatabase, runner: &FakeRunner) -> laravel::Result<(ServerDatabase, bool)> {
    let remote = support::backups::remote(runner);
    let again = Box::pin(database_programs::advance(&remote, added.id)).await?;
    Ok((ServerDatabase::find_or_fail(added.id).await?, again != Next::Over))
}

async fn the_one() -> laravel::Result<ServerDatabase> {
    ServerDatabase::query().first_or_fail().await
}

fn address(server: &Server) -> String {
    format!("/servers/{}/databases", server.public_id)
}

#[laravel::test]
async fn panel_memory_is_part_of_the_same_reserve_until_the_reading_expires(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = server(&team, ServerRole::AppDatabase, 4 * GIB).await?;
    // Without a database the server has no such page.
    let site = Site::factory()
        .recycle(&team)
        .for_(Site::server, &server)
        .create()
        .await?;
    create!(SiteDatabase {
        site: &site,
        name: "shop",
        username: "shop"
    })
    .await?;
    let remote = support::FakeRemote::new();
    let report = json!([{
        "kind": "postgresql", "version": "18.1", "running": true,
        "memory_bytes": 94_371_840, "panel_memory_bytes": 109_051_904
    }]);
    remote
        .runner
        .on_key("database.status", FakeResponse::ok().stdout(report.to_string()));
    database_programs::refresh(&remote.connect(&server).await?, &server).await?;
    let page = app.get(address(&server)).acting_as(&owner).await;
    page.assert_inertia()
        .equals("database_programs.memory.kept", 934)
        .equals("database_programs.memory.panel", 104);

    app.travel(31.minutes());
    let page = app.get(address(&server)).acting_as(&owner).await;
    page.assert_inertia()
        .equals("database_programs.memory.panel", json!(null));
    Ok(())
}

#[laravel::test]
async fn mysql_is_installed_beside_postgresql(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let server = server(&team, ServerRole::AppDatabase, 4 * GIB).await?;
    add(&app, &owner, &server, "9.7")
        .await
        .assert_redirect_to(address(&server));
    // A second press changes nothing.
    add(&app, &owner, &server, "8.4").await.assert_redirect();
    queue.assert_pushed_times::<InstallDatabase>(1);
    let added = the_one().await?;
    assert_eq!((added.kind.as_str(), added.version.as_str()), ("mysql", "9.7"));

    let runner = support::backups::server("0.15.0");
    runner.on_key("job.start", job("running", "starting", json!({})));
    let (added, again) = step(&added, &runner).await?;
    assert!(again);
    let request = support::backups::sent_request(&runner);
    assert_eq!(Some(request.id), added.job_id.map(|id| id.to_string()));
    assert!(matches!(
        request.work,
        JobWork::InstallDatabase { program: DatabaseKind::Mysql, version } if version == "9.7"
    ));

    let runner = FakeRunner::new();
    let output = json!({ "output": { "before": 0, "lines": ["Setting up mysql-server (9.7.4) ..."] } });
    runner.on_key("job.status", job("running", "installing", output));
    let (added, again) = step(&added, &runner).await?;
    assert!(again);
    let texts: Vec<_> = added.log.iter().map(|line| line.text.clone()).collect();
    assert_eq!(texts.len(), 3, "{texts:?}");
    assert!(texts[1].starts_with("Installing MySQL 9.7"));
    let page = app.get(address(&server)).acting_as(&owner).await;
    page.assert_inertia()
        .equals("database_programs.installation.state", "installing")
        .equals("database_programs.programs.1.state", "installing")
        .equals("database_programs.offers", json!([]));

    let runner = FakeRunner::new();
    runner.on_key("job.status", job("succeeded", "checking", json!({})));
    runner.on_key("database.status", programs());
    let (added, again) = step(&added, &runner).await?;
    assert!(!again);
    assert_eq!(added.state, ProgramState::Ready);
    assert_eq!(added.log.last().unwrap().text, "MySQL 9.7 is ready on sg-prod-1");

    let page = app.get(address(&server)).acting_as(&owner).await;
    page.assert_inertia()
        .equals("server.programs.0.kind", "postgresql")
        .equals("server.programs.1.version", "9.7")
        .equals("lists.databases", true)
        .equals("database_programs.installation", json!(null))
        .equals("database_programs.programs.1.release", "9.7.4")
        .equals("database_programs.programs.1.connections", 0)
        .equals("database_programs.programs.1.max_connections", 60)
        .equals("database_programs.programs.1.until", "2034-04-30")
        .equals("database_programs.memory.total", 4096)
        .equals(
            "database_programs.memory.programs.1",
            json!({ "kind": "mysql", "now": 220, "most": 992 }),
        )
        // 1 GB is used, and 310 MB of that is the two programs.
        .equals("database_programs.memory.kept", 714);

    let results = AuditLog::query()
        .filter(AuditLog::action.eq("server.database_install"))
        .order_by(AuditLog::id)
        .get()
        .await?;
    let states: Vec<_> = results.iter().map(|entry| entry.result.as_str()).collect();
    assert_eq!(states, ["started", "succeeded"]);
    for entry in results {
        assert_eq!(entry.meta.unwrap()["server_id"], server.id);
    }
    let diary = app.get("/audit").acting_as(&owner).await;
    let wanted = json!({ "version": "9.7", "program": "MySQL" });
    diary.assert_inertia().equals("entries.0.meta", wanted);
    Ok(())
}

#[laravel::test]
async fn only_people_who_may_change_a_server_add_a_program(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let server = server(&team, ServerRole::AppDatabase, 4 * GIB).await?;
    for role in [TeamRole::Deployer, TeamRole::Viewer] {
        let user = User::factory().create().current_team_id(team.id).await?;
        user.teams().attach((team.id, joined!(Membership { role }))).await?;
        add(&app, &user, &server, "9.7").await.assert_forbidden();
        // Nor is it offered, and the address of the question shows them no empty page.
        app.get(format!("{}?add=mysql", address(&server)))
            .acting_as(&user)
            .await
            .assert_redirect_to(format!("/servers/{}", server.public_id));
    }
    let (stranger, _) = support::owner().await?;
    add(&app, &stranger, &server, "9.7").await.assert_not_found();

    // A server without a database has no such page, except for the question.
    app.get(address(&server)).acting_as(&owner).await.assert_redirect();
    app.get(format!("{}?add=mysql", address(&server)))
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("database_programs.offers.0.kind", "mysql")
        .equals("database_programs.offers.0.suggested", "9.7")
        .equals("database_programs.offers.0.refusal", json!(null))
        .equals("database_programs.offers.1.kind", "mariadb")
        .equals("database_programs.offers.1.suggested", "12.3")
        .equals("database_programs.memory.offered.0.most", 736);
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test]
async fn what_the_panel_knows_already_is_refused_before_the_job(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let with_sites = server(&team, ServerRole::AppDatabase, 4 * GIB).await?;
    let response = add(&app, &owner, &with_sites, "5.7").await;
    response.assert_status(422);
    assert_eq!(response.json()["errors"]["version"][0], "Choose MySQL 9.7 or 8.4.");
    for kind in ["postgresql", "oracle", "mysql; reboot"] {
        app.post(address(&with_sites))
            .acting_as(&owner)
            .json(json!({ "kind": kind, "version": "9.7" }))
            .await
            .assert_status(422);
    }

    let small = server(&team, ServerRole::AppDatabase, 957 * 1024 * 1024).await?;
    assert_eq!(
        refusal(&app, &owner, &small).await,
        "MySQL beside PostgreSQL needs a server with 2 GB of memory, and sg-prod-1 has less."
    );

    let mut old = server(&team, ServerRole::AppDatabase, 4 * GIB).await?;
    update!(old {
        agent_version: "0.14.0"
    })
    .await?;
    assert!(refusal(&app, &owner, &old).await.contains("0.15.0"));

    let arm = server(&team, ServerRole::AppDatabase, 4 * GIB).await?;
    create!(ConnectToken {
        server_id: arm.id,
        team_id: team.id,
        user_id: owner.id,
        use_hostname: false,
        token_hash: "0".repeat(64),
        expires_at: laravel::now().timestamp(),
        report: Some(json!({ "facts": { "x86_64": false } })),
    })
    .await?;
    assert!(refusal(&app, &owner, &arm).await.contains("processor"));
    app.travel(1.minute());

    let other = server(&team, ServerRole::Database, 4 * GIB).await?;
    create!(ServerDatabase {
        server_id: other.id,
        kind: "mariadb",
        version: "11.8",
        state: ProgramState::Ready,
        actor: "Alex",
    })
    .await?;
    assert!(refusal(&app, &owner, &other).await.contains("MariaDB"));
    queue.assert_nothing_pushed();

    // A server without sites can have it too, and so can a small one without PostgreSQL.
    let keeper = server(&team, ServerRole::Database, 4 * GIB).await?;
    add(&app, &owner, &keeper, "8.4").await.assert_redirect();
    let plain = server(&team, ServerRole::App, 957 * 1024 * 1024).await?;
    add(&app, &owner, &plain, "9.7").await.assert_redirect();
    queue.assert_pushed_times::<InstallDatabase>(2);
    let kinds: Vec<_> = plain.programs().await?.iter().map(|program| program.kind).collect();
    assert_eq!(kinds, [DatabaseKind::Mysql]);
    Ok(())
}

/// The same way as MySQL, with words and versions of its own. The older agent has no word for it.
#[laravel::test]
async fn mariadb_is_installed_too_and_never_beside_mysql(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut server = server(&team, ServerRole::AppDatabase, 4 * GIB).await?;
    let ask = async |server: &Server, kind: &str, version: &str| {
        app.post(address(server))
            .acting_as(&owner)
            .json(json!({ "kind": kind, "version": version }))
            .await
    };
    let old = ask(&server, "mariadb", "12.3").await;
    old.assert_status(422);
    let reason = old.json()["errors"]["kind"][0].as_str().unwrap_or_default().to_owned();
    assert!(
        reason.contains("MariaDB needs") && reason.contains("0.17.0"),
        "{reason}"
    );
    assert!(!ServerDatabase::query().exists().await?);

    update!(server {
        agent_version: "0.17.0"
    })
    .await?;
    app.get(format!("{}?add=mariadb", address(&server)))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("database_programs.offers.1.refusal", json!(null))
        .equals("database_programs.memory.offered.1.kind", "mariadb");
    let wrong = ask(&server, "mariadb", "9.7").await;
    wrong.assert_status(422);
    assert_eq!(wrong.json()["errors"]["version"][0], "Choose MariaDB 12.3 or 11.8.");
    ask(&server, "mariadb", "11.8").await.assert_redirect();
    queue.assert_pushed_times::<InstallDatabase>(1);
    let added = the_one().await?;
    assert_eq!((added.kind.as_str(), added.version.as_str()), ("mariadb", "11.8"));

    let runner = support::backups::server("0.17.0");
    runner.on_key("job.start", job("running", "starting", json!({})));
    let (added, _) = step(&added, &runner).await?;
    assert!(matches!(
        support::backups::sent_request(&runner).work,
        JobWork::InstallDatabase { program: DatabaseKind::Mariadb, version } if version == "11.8"
    ));
    let runner = FakeRunner::new();
    runner.on_key("job.status", job("succeeded", "checking", json!({})));
    runner.on_key("database.status", programs());
    let (added, _) = step(&added, &runner).await?;
    assert_eq!(added.state, ProgramState::Ready);
    assert_eq!(added.log.last().unwrap().text, "MariaDB 11.8 is ready on sg-prod-1");
    app.get(address(&server))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("server.programs.1.kind", "mariadb")
        .equals("database_programs.programs.1.until", "2028-06-04")
        .equals("database_programs.offers", json!([]));
    let diary = app.get("/audit").acting_as(&owner).await;
    let wanted = json!({ "version": "11.8", "program": "MariaDB" });
    diary.assert_inertia().equals("entries.0.meta", wanted);

    app.travel(1.hour());
    let reason = refusal(&app, &owner, &server).await;
    assert_eq!(
        reason,
        "MariaDB is on this server already. A server has MySQL or MariaDB, not both."
    );
    queue.assert_pushed_times::<InstallDatabase>(1);
    Ok(())
}

#[laravel::test]
async fn a_failed_installation_says_why_and_can_be_tried_again(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let server = server(&team, ServerRole::AppDatabase, 4 * GIB).await?;
    add(&app, &owner, &server, "9.7").await.assert_redirect();

    // The server cannot be reached: nothing was sent, and the page says so.
    let refusing = support::FakeRemote::new().refusing("Connection timed out");
    let next = Box::pin(database_programs::advance(&refusing, the_one().await?.id)).await?;
    assert_eq!(next, Next::Over);
    let failed = the_one().await?;
    assert_eq!(failed.state, ProgramState::Failed);
    assert!(failed.job_id.is_none());

    // It went away while the job was sent, and the job can still be on its way there.
    app.travel(1.hour());
    add(&app, &owner, &server, "9.7").await.assert_redirect();
    let runner = support::backups::server("0.15.0");
    runner.on_key("job.start", FakeResponse::exit(255).stderr("Connection timed out"));
    runner.on_key("job.status", support::backups::unknown());
    runner.on_key("database.status", FakeResponse::ok().stdout("[]"));
    let remote = support::backups::remote(&runner);
    let id = the_one().await?.id;
    assert_eq!(Box::pin(database_programs::advance(&remote, id)).await?, Next::Ask);
    assert_eq!(the_one().await?.state, ProgramState::Installing);
    app.travel(4.minutes());
    assert_eq!(Box::pin(database_programs::advance(&remote, id)).await?, Next::Over);
    assert_eq!(the_one().await?.state, ProgramState::Failed);

    // This time nobody knows yet.
    app.travel(1.hour());
    add(&app, &owner, &server, "9.7").await.assert_redirect();
    let runner = support::backups::server("0.15.0");
    for key in ["job.start", "job.status"] {
        runner.on_key(key, FakeResponse::exit(255).stderr("Connection timed out"));
    }
    let remote = support::backups::remote(&runner);
    let next = Box::pin(database_programs::advance(&remote, the_one().await?.id)).await?;
    assert_eq!(next, Next::Silent);
    assert_eq!(the_one().await?.state, ProgramState::Installing);
    let runner = FakeRunner::new();
    runner.on_key(
        "job.status",
        job("failed", "installing", json!({ "problem": "package_source" })),
    );
    runner.on_key("database.status", FakeResponse::ok().stdout("[]"));
    step(&the_one().await?, &runner).await?;
    // The first job ended, and nothing runs jobs here that would let go of its lock.
    app.travel(1.hour());
    add(&app, &owner, &server, "8.4").await.assert_redirect();
    let runner = support::backups::server("0.15.0");
    runner.on_key("job.start", job("running", "starting", json!({})));
    let (again, _) = step(&the_one().await?, &runner).await?;
    assert_eq!((again.id, again.version.as_str()), (failed.id, "8.4"));
    let runner = FakeRunner::new();
    let problem = json!({ "problem": "package_source" });
    runner.on_key("job.status", job("failed", "installing", problem));
    runner.on_key("database.status", FakeResponse::ok().stdout("[]"));
    let (failed, more) = step(&again, &runner).await?;
    assert!(!more);
    let reason = failed.error.unwrap();
    assert!(reason.contains("package source of MySQL"), "{reason}");
    app.get(address(&server))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("database_programs.installation.error", reason.as_str())
        .equals("database_programs.offers.0.kind", "mysql");
    let last = AuditLog::query().latest(AuditLog::id).first_or_fail().await?;
    assert_eq!(
        (last.result.as_str(), last.meta.unwrap()["reason"].as_str()),
        ("failed", Some(reason.as_str()))
    );

    // A file that somebody put in the folder of MySQL between two tries.
    app.travel(1.hour());
    add(&app, &owner, &server, "8.4").await.assert_redirect();
    let runner = support::backups::server("0.15.0");
    runner.on_key("job.start", job("running", "starting", json!({})));
    let (again, _) = step(&the_one().await?, &runner).await?;
    let runner = FakeRunner::new();
    let problem = json!({ "problem": "foreign_database", "in_the_way": "/var/lib/mysql/shop.sql" });
    runner.on_key("job.status", job("failed", "installing", problem));
    runner.on_key("database.status", FakeResponse::ok().stdout("[]"));
    let (failed, _) = step(&again, &runner).await?;
    assert_eq!(
        failed.error.as_deref(),
        Some(
            "/var/lib/mysql/shop.sql is not from MySQL. Move it to another folder, then try again. Sokmo deleted nothing."
        )
    );

    // Every try has its own job.
    app.travel(1.hour());
    add(&app, &owner, &server, "9.7").await.assert_redirect();
    let third = the_one().await?;
    assert_eq!(
        (third.state, third.job_id, third.error),
        (ProgramState::Installing, None, None)
    );
    queue.assert_pushed_times::<InstallDatabase>(6);
    Ok(())
}

#[laravel::test]
async fn a_worker_lets_go_of_a_server_that_does_not_answer(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let server = server(&team, ServerRole::AppDatabase, 4 * GIB).await?;
    add(&app, &owner, &server, "9.7").await.assert_redirect();
    let runner = support::backups::server("0.15.0");
    runner.on_key("job.start", job("running", "starting", json!({})));
    let (added, _) = step(&the_one().await?, &runner).await?;

    let silent = support::FakeRemote::new().refusing("Connection timed out");
    let connections = silent.connections.clone();
    silent.install(&app);
    let server_database_id = added.id;
    app.job(InstallDatabase { server_database_id }).await.assert_succeeded();
    assert_eq!(connections.load(std::sync::atomic::Ordering::Relaxed), 2);
    let added = the_one().await?;
    assert_eq!(added.state, ProgramState::Installing);
    assert!(
        added
            .error
            .unwrap()
            .contains("The work goes on there, and Sokmo keeps asking.")
    );
    Ok(())
}

#[laravel::test]
async fn one_job_at_a_time_runs_on_a_server(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let server = server(&team, ServerRole::AppDatabase, 4 * GIB).await?;
    add(&app, &owner, &server, "9.7").await.assert_redirect();
    let error = server_removal::remove(&owner, &server, None, None).await.unwrap_err();
    assert!(error.to_string().contains("installing a database"), "{error}");

    Ok(())
}

/// Also when no site waits for it: whoever pressed the button on the page of the server waits just the same.
#[laravel::test]
async fn an_installation_from_the_page_of_the_server_waits_for_another_job(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let server = server(&team, ServerRole::AppDatabase, 4 * GIB).await?;
    add(&app, &owner, &server, "9.7").await.assert_redirect();
    let busy = async || {
        let runner = support::backups::server("0.15.0");
        let answer = json!({ "answer": "busy", "running": "y" });
        runner.on_key("job.start", FakeResponse::ok().stdout(answer.to_string()));
        step(&the_one().await?, &runner).await
    };
    let (added, again) = busy().await?;
    assert!(!again, "the minute's check goes on");
    assert_eq!((added.state, added.job_id), (ProgramState::Installing, None));
    assert_eq!(
        added.error.as_deref(),
        Some("sg-prod-1 finishes another job first. This goes on by itself.")
    );

    let runner = support::backups::server("0.15.0");
    runner.on_key("job.start", job("running", "starting", json!({})));
    let (added, again) = step(&added, &runner).await?;
    assert!(again && added.job_id.is_some());

    // Not for ever.
    let mut waits = added;
    update!(waits {
        job_id: None::<laravel::str::Uuid>,
        sent_at: None::<laravel::time::Timestamp>,
    })
    .await?;
    app.travel(31.minutes());
    let (added, _) = busy().await?;
    assert_eq!(added.state, ProgramState::Failed);
    assert!(added.error.unwrap_or_default().contains("busy with another job"));
    Ok(())
}

#[laravel::test]
async fn a_backup_waits_until_the_installation_is_over(app: Application) -> laravel::Result<()> {
    let world = support::backups::World::ready(app).await?;
    let backup = world.request().await?;
    let mut added = create!(ServerDatabase {
        server_id: world.site.server_id,
        kind: "mysql",
        version: "9.7",
        actor: "Alex",
    })
    .await?;
    let runner = support::backups::server("0.15.0");
    runner.on_key("job.start", support::backups::job(&backup, "running", 0, "null"));
    assert!(!world.start_on(&runner, &backup).await?);
    assert!(runner.history().is_empty());
    update!(added {
        state: ProgramState::Ready
    })
    .await?;
    // Now it goes on. The storage of this test takes no file, which is no matter here.
    world.start_on(&runner, &backup).await?;
    assert!(!runner.history().is_empty());
    Ok(())
}

#[laravel::test]
async fn the_database_itself_keeps_one_second_program_and_known_words(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let server = server(&team, ServerRole::AppDatabase, 4 * GIB).await?;
    let id = i64::try_from(server.id)?;
    let insert = async |kind: &str, state: &str| {
        db::transaction(async |_| {
            db::query!(
                "INSERT INTO server_databases (server_id, kind, version, state, actor, created_at, updated_at)
                 VALUES ({id}, {kind}, '9.7', {state}, 'Alex', now(), now())"
            )
            .statement()
            .await
        })
        .await
    };
    assert!(insert("postgresql", "ready").await.is_err());
    assert!(insert("mysql", "gone").await.is_err());
    insert("mysql", "ready").await?;
    assert!(insert("mariadb", "ready").await.is_err());

    let site = Site::factory().recycle(&team).recycle(&server).create().await?;
    assert_eq!(
        Site::find_or_fail(site.id).await?.database_program(),
        DatabaseKind::Postgresql
    );
    let site = i64::try_from(site.id)?;
    let other = db::transaction(async |_| {
        db::query!("UPDATE sites SET database_kind = 'oracle' WHERE id = {site}")
            .statement()
            .await
    })
    .await;
    assert!(other.is_err());
    Ok(())
}

#[laravel::test]
async fn upkeep_reads_the_programs_from_an_agent_that_knows_them(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let server = server(&team, ServerRole::AppDatabase, 4 * GIB).await?;
    for (agent, asked) in [("0.14.0", false), ("0.15.0", true)] {
        let mut server = Server::find_or_fail(server.id).await?;
        update!(server { agent_version: agent }).await?;
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout(format!("sokmo-agent {agent} protocol 1 configured")),
        );
        runner.on_key("database.status", programs());
        app.job(ServerUpkeep { server_id: server.id }).await.assert_succeeded();
        assert_eq!(
            runner.keys().iter().any(|key| key == "database.status"),
            asked,
            "{agent}"
        );
        assert_eq!(ServerDatabaseReport::query().exists().await?, asked, "{agent}");
    }
    Ok(())
}

#[laravel::test]
async fn a_server_with_a_second_program_keeps_an_agent_that_knows_it(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let server = server(&team, ServerRole::AppDatabase, 4 * GIB).await?;
    assert!(server.required_agent().await? < (0, 15, 0));
    create!(ServerDatabase {
        server_id: server.id,
        kind: "mysql",
        version: "9.7",
        state: ProgramState::Ready,
        actor: "Alex",
    })
    .await?;
    assert_eq!(server.required_agent().await?, (0, 15, 0));
    Ok(())
}

#[laravel::test]
async fn php_sites_get_less_room_beside_a_second_program(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let server = server(&team, ServerRole::AppDatabase, 4 * GIB).await?;
    let site = Site::factory()
        .recycle(&team)
        .recycle(&server)
        .create()
        .runtime(Runtime::Php)
        .php_version(Some("8.5".to_owned()))
        .await?;
    let kept = async || {
        let site = Site::query().with(Site::server).find_or_fail(site.id).await?;
        let values = serde_json::to_value(PhpValues::load(&site).await?)?;
        Ok::<u64, laravel::Error>(values["memory"]["kept"].as_u64().unwrap_or_default())
    };
    assert_eq!(server.second_program().await?, None);
    // PostgreSQL and Ubuntu.
    assert_eq!(kept().await?, 768 + 384);

    let mut added = create!(ServerDatabase {
        server_id: server.id,
        kind: "mysql",
        version: "9.7",
        state: ProgramState::Ready,
        actor: "Alex",
    })
    .await?;
    assert_eq!(server.second_program().await?, Some(DatabaseKind::Mysql));
    assert_eq!(kept().await?, 2 * 512 + 224 + 384);

    // One that failed holds nothing.
    update!(added {
        state: ProgramState::Failed
    })
    .await?;
    assert_eq!(server.second_program().await?, None);
    assert_eq!(kept().await?, 768 + 384);
    Ok(())
}

/// Its private network came up after MySQL, so no site on another server reaches it.
#[laravel::test]
async fn the_page_names_an_address_where_a_program_does_not_listen(app: Application) -> laravel::Result<()> {
    support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let server = server(&team, ServerRole::Database, 4 * GIB).await?;
    create!(ServerDatabase {
        server_id: server.id,
        kind: "mysql",
        version: "9.7",
        state: ProgramState::Ready,
        actor: "Alex",
    })
    .await?;
    let hear = async |lines: &str| {
        let agent = support::FakeRemote::new();
        agent.runner().on_key(
            "agent.version",
            FakeResponse::ok().stdout(format!("{lines}\nsokmo-agent 0.15.0 protocol 1 configured")),
        );
        let mut seen = Server::find_or_fail(server.id).await?;
        agent_updates::keep_current(&agent.connect(&server).await?, &mut seen).await
    };
    let page = async || {
        app.get(format!("/servers/{}", server.public_id))
            .acting_as(&owner)
            .await
            .assert_inertia()
    };
    hear("database_restart_pending=true\ndatabase_unreachable=mysql 10.0.0.5\ndatabase_unreachable=valkey 10.0.0.5")
        .await?;
    page()
        .await
        .equals("server.programs.1.unreachable_on", json!(["10.0.0.5"]))
        .missing("server.programs.0.unreachable_on");
    app.get("/servers")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("servers.0.marks.unreachable", json!(["mysql"]));

    // Its restart puts the address back, and the page says so at once.
    app.post(format!("/servers/{}/maintenance", server.public_id))
        .acting_as(&owner)
        .form([("operation", "restart_database")])
        .await
        .assert_redirect();
    page().await.missing("server.programs.1.unreachable_on");

    hear("postgres_restart_pending=true\ndatabase_unreachable=postgresql 10.0.0.5").await?;
    page()
        .await
        .equals("server.programs.0.unreachable_on", json!(["10.0.0.5"]));
    hear("postgres_restart_pending=false").await?;
    page().await.missing("server.programs.0.unreachable_on");
    Ok(())
}

/// The agent looks twice, and the address can come back between the two.
#[laravel::test]
async fn a_restart_that_the_page_offers_for_an_address_is_not_refused(app: Application) -> laravel::Result<()> {
    let (owner, mut server) = with_two_programs().await?;
    for (kind, operation) in [
        (DatabaseKind::Postgresql, "restart_postgres"),
        (DatabaseKind::Mysql, "restart_database"),
    ] {
        let runner = support::FakeRemote::new().install(&app);
        let url = format!("/servers/{}/maintenance", server.public_id);
        let post = async || {
            app.post(url.clone())
                .acting_as(&owner)
                .form([("operation", operation)])
                .await
        };
        post().await.assert_invalid(&["operation"]);
        let address = std::net::IpAddr::from([10, 0, 0, 5]);
        update!(server {
            database_unreachable: vec![(kind, address)]
        })
        .await?;
        post().await.assert_redirect().assert_valid(&["operation"]);
        assert!(runner.history()[0].script.contains(" restart"));
        server = Server::find_or_fail(server.id).await?;
        assert!(server.database_unreachable.is_empty());
    }
    Ok(())
}

#[laravel::test]
async fn two_restarts_at_once_each_take_only_their_own_warning(app: Application) -> laravel::Result<()> {
    for (slow, operation, key) in [
        (DatabaseKind::Mysql, "restart_database", "agent.database_restart"),
        (DatabaseKind::Postgresql, "restart_postgres", "agent.postgres_restart"),
    ] {
        let (owner, mut server) = with_two_programs().await?;
        let address = std::net::IpAddr::from([10, 0, 0, 5]);
        update!(server {
            database_unreachable: vec![(DatabaseKind::Postgresql, address), (DatabaseKind::Mysql, address)]
        })
        .await?;
        let mut remote = support::FakeRemote::new();
        let pause = remote.pause(key);
        remote.install(&app);
        let mut attempt = Box::pin(async {
            app.post(format!("/servers/{}/maintenance", server.public_id))
                .acting_as(&owner)
                .form([("operation", operation)])
                .await
        });
        tokio::select! {
            _ = &mut attempt => panic!("the restart did not pause"),
            () = pause.started.notified() => {}
        }
        // The other restart ends first.
        let mut other = Server::find_or_fail(server.id).await?;
        update!(other {
            database_unreachable: vec![(slow, address)]
        })
        .await?;
        pause.resume.notify_one();
        attempt.await.assert_redirect().assert_valid(&["operation"]);
        assert!(
            Server::find_or_fail(server.id).await?.database_unreachable.is_empty(),
            "{operation}"
        );
    }
    Ok(())
}

async fn with_two_programs() -> laravel::Result<(app::models::User, Server)> {
    let (owner, team) = support::owner().await?;
    let server = server(&team, ServerRole::AppDatabase, 4 * GIB).await?;
    create!(ServerDatabase {
        server_id: server.id,
        kind: "mysql",
        version: "9.7",
        state: ProgramState::Ready,
        actor: "Alex",
    })
    .await?;
    Ok((owner, server))
}

/// `configure` on the server changed settings that MySQL reads only when it starts.
#[laravel::test]
async fn a_person_restarts_mysql_only_when_something_waits_for_it(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let server = server(&team, ServerRole::AppDatabase, 4 * GIB).await?;
    let restart = async || {
        app.post(format!("/servers/{}/maintenance", server.public_id))
            .acting_as(&owner)
            .form([("operation", "restart_database")])
            .await
    };
    restart().await.assert_invalid(&["operation"]);
    let program = create!(ServerDatabase {
        server_id: server.id,
        kind: "mysql",
        version: "9.7",
        state: ProgramState::Ready,
        actor: "Alex",
    })
    .await?;
    restart().await.assert_invalid(&["operation"]);
    assert!(runner.keys().is_empty());

    let says = |pending: bool| {
        FakeResponse::ok().stdout(format!(
            "postgres_restart_pending=false\ndatabase_restart_pending={pending}\nsokmo-agent 0.15.0 protocol 1 configured"
        ))
    };
    let agent = support::FakeRemote::new();
    agent.runner().on_key("agent.version", says(true));
    let mut seen = server.clone();
    agent_updates::keep_current(&agent.connect(&server).await?, &mut seen).await?;
    assert!(ServerDatabase::find_or_fail(program.id).await?.restart_pending);
    app.get(format!("/servers/{}/updates", server.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("server.programs.1.restart_pending", true)
        .missing("server.programs.0.restart_pending");

    restart().await.assert_redirect();
    assert!(!ServerDatabase::find_or_fail(program.id).await?.restart_pending);
    assert!(
        runner
            .history()
            .iter()
            .any(|command| command.script.ends_with("sokmo-agent database restart mysql"))
    );
    app.assert_database_has(
        "audit_logs",
        json!({"action": "server.database_restart", "result": "succeeded", "target": server.name}),
    )
    .await;
    restart().await.assert_invalid(&["operation"]);
    Ok(())
}

#[laravel::test]
async fn a_failed_pair_shows_the_version_found_by_care_before_a_retry(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut world = super::server_pairs::World::new("mariadb", "12.3", [None; 2]).await?;
    update!(world.data { agent_version: "0.17.0" }).await?;
    let failed = create!(ServerDatabase {
        server_id: world.data.id,
        kind: "mariadb",
        version: "12.3",
        state: ProgramState::Failed,
        actor: "Alex",
        error: Some("Could not connect to db-1. Check the server and try again."),
        finished_at: Some(laravel::now().timestamp()),
    })
    .await?;
    let pair = world.step().await?;
    assert_eq!(pair.state, app::models::PairState::Failed);

    let remote = support::FakeRemote::new();
    let half = json!([{ "kind": "mariadb", "version": "11.8", "unfinished": true }]);
    remote
        .runner
        .on_key("database.status", FakeResponse::ok().stdout(half.to_string()));
    let connection = remote.connect(&world.data).await?;
    database_programs::refresh(&connection, &world.data).await?;

    let project = app::models::Project::find_or_fail(world.data.project_id).await?;
    let page = app
        .get(format!("/projects/{}", project.public_id))
        .acting_as(&world.user)
        .await;
    let page = page.assert_inertia();
    let steps = page.prop("making.0.database.steps").and_then(Value::as_array).unwrap();
    assert_eq!(steps.last().unwrap()["label"], "Install MariaDB 11.8");
    page.equals("making.0.version", "11.8");
    let saved = ServerDatabase::find_or_fail(failed.id).await?;
    assert_eq!((saved.state, saved.error), (failed.state, failed.error));
    Ok(())
}
