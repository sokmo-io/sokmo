use crate::support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use app::actions::deployments::{Actor, SiteBusy};
use app::actions::{baseline, deployments, php_extensions, php_versions};
use app::jobs::{ChangeSitePhp, RunDeployment, ServerUpkeep, SetUpSite};
use app::models::{
    AccessToken, AppFacts, AuditLog, ChosenExtensions, Deployment, DeploymentStatus, DeploymentStep, LineTone,
    Membership, PHP_PROGRAM, PhpChangeState, PhpLeftover, Project, Release, Runtime, Server, ServerMetric, SetupStatus,
    Site, SiteAppReading, SitePhpChange, SitePhpUsage, SiteStatus, StepStatus, Team, TeamRole, TokenScope, Trigger,
    User,
};
use app::services::github::GitHub;
use app::services::jobs::Next;
use app::services::ssh_keys;
use laravel::db::Json;
use laravel::model::{create, joined, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;
use sokmo_engine::job::{JobProblem, JobRequest, JobWork};
use sokmo_engine::php::extensions::{ExtensionChoice, PhpExtensions};
use sokmo_engine::php::settings::{PhpSettings, PhpStart};
use sokmo_engine::php::{PhpStatus, PhpVersion};
use sokmo_engine::{FakeResponse, FakeRunner};
use sokmo_github::FakeHttpClient;

const AGENT: &str = "sokmo-agent 0.14.0 protocol 1 configured";

async fn on_agent(server_id: u64, version: &str) -> laravel::Result<Server> {
    let mut server = Server::find_or_fail(server_id).await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: ssh_keys::generate("sokmo@test")?.private_key,
        agent_version: version,
    })
    .await?;
    Ok(server)
}

/// A site that serves, on PHP 8.4.
pub(super) async fn live(team: &Team, agent: &str) -> laravel::Result<Site> {
    let (mut site, _) = support::site_with_releases(team, 1).await?;
    on_agent(site.server_id, agent).await?;
    update!(site {
        runtime: Runtime::Php,
        php_version: "8.4",
        binary_name: PHP_PROGRAM,
        setup_status: SetupStatus::Ok,
    })
    .await?;
    Ok(site)
}

pub(crate) fn versions(installed: &[&str], site: Option<(u64, &str)>) -> FakeResponse {
    let versions: Vec<_> = installed
        .iter()
        .map(|version| {
            let sites: Vec<u64> = site.iter().filter(|(_, on)| on == version).map(|(id, _)| *id).collect();
            json!({ "version": version, "release": format!("{version}.14"), "ready": true, "sites": sites, "in_use": false })
        })
        .collect();
    FakeResponse::ok().stdout(json!({ "versions": versions, "terminal": null, "suggested": null }).to_string())
}

fn job(kind: &str, state: &str, step: &str, more: Value) -> FakeResponse {
    let mut status = json!({
        "answer": "job", "id": "x", "kind": kind, "state": state, "step": step, "started_at": 1, "updated_at": 9,
        "finished_at": (state != "running").then_some(9), "bytes": 0, "problem": null
    });
    for (key, value) in more.as_object().into_iter().flatten() {
        status[key] = value.clone();
    }
    FakeResponse::ok().stdout(status.to_string())
}

fn sent(runner: &FakeRunner) -> JobRequest {
    let history = runner.history();
    let start = history.iter().find(|command| command.key == "job.start").unwrap();
    serde_json::from_slice(start.stdin.as_deref().unwrap()).unwrap()
}

fn form(server: &Server) -> Value {
    json!({
        "server_id": server.public_id, "name": "shop", "domain": "shop.example.com", "repository": "acme/shop",
        "branch": "main", "runtime": "php", "php_version": "8.4", "database_kind": "postgresql"
    })
}

async fn create(app: &Application, user: &User, input: &Value) -> laravel::testing::TestResponse {
    app.post("/sites")
        .acting_as(user)
        .from("/sites/create")
        .json(input.clone())
        .await
}

#[laravel::test]
async fn a_php_site_needs_a_version_and_no_program_or_port(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let server = on_agent(server.id, "0.13.0").await?;

    for (field, value, error) in [
        ("php_version", Value::Null, "php_version"),
        ("php_version", json!("7.4"), "php_version"),
        ("php_version", json!("8.4; id"), "php_version"),
        ("port", json!(8105), "port"),
        ("runtime", json!("go"), "binary_name"),
    ] {
        let mut input = form(&server);
        input[field] = value;
        let response = create(&app, &user, &input).await;
        response.assert_status(422);
        assert!(
            response.json()["errors"][error].is_array(),
            "{field}: {}",
            response.json()
        );
    }
    let mut go = form(&server);
    go["runtime"] = json!("go");
    go["binary_name"] = json!("shop");
    assert!(create(&app, &user, &go).await.json()["errors"]["php_version"].is_array());
    assert_eq!(Site::query().count().await?, 0);

    create(&app, &user, &form(&server)).await.assert_redirect();
    let site = Site::query().first_or_fail().await?;
    assert_eq!((site.runtime, site.php()), (Runtime::Php, Some(PhpVersion::V8_4)));
    let target = site.target()?;
    target.validate().unwrap();
    assert_eq!(target.php, Some(PhpVersion::V8_4));
    app.assert_database_has("audit_logs", json!({ "action": "site.create" }))
        .await;

    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("site.php_version", "8.4")
        .missing("site.port")
        .equals("php.version", "8.4");
    Ok(())
}

#[laravel::test]
async fn a_server_that_cannot_run_php_says_why(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let refused = async |server: &Server| {
        let response = create(&app, &user, &form(server)).await;
        response.assert_status(422);
        response.json()["errors"]["server_id"][0]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    let text = refused(&server).await;
    assert!(text.contains("still works over root"), "{text}");
    let server = on_agent(server.id, "0.12.0").await?;
    let text = refused(&server).await;
    assert!(
        text.starts_with("Laravel PHP sites need sokmo-agent 0.13.0 or later, and") && text.contains("has 0.12.0."),
        "{text}"
    );
    app.get("/sites/create")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("servers.0.php_problem", text.as_str())
        .equals("servers.0.php_versions", json!([]));
    assert_eq!(Site::query().count().await?, 0);
    Ok(())
}

async fn php_sites(team: &Team, server: &Server, count: usize) -> laravel::Result<()> {
    for _ in 0..count {
        let mut site = Site::factory().recycle(team).recycle(server).create().await?;
        update!(site {
            runtime: Runtime::Php,
            php_version: "8.4"
        })
        .await?;
    }
    Ok(())
}

#[laravel::test]
async fn a_server_without_room_for_more_php_says_so_and_still_takes_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let server = on_agent(server.id, "0.14.0").await?;
    // What a server of 1 GB reports. It holds 6 sites.
    create!(ServerMetric {
        server_id: server.id,
        mem_total_bytes: Some(957 * 1024 * 1024_i64),
        captured_at: laravel::now(),
    })
    .await?;
    let shown = async || {
        let page = app.get("/sites/create").acting_as(&user).await;
        page.assert_inertia().page().props["servers"][0]["php_full"].clone()
    };
    php_sites(&team, &server, 5).await?;
    // Sites of another kind do not count.
    Site::factory().recycle(&team).recycle(&server).create().await?;
    assert_eq!(shown().await, json!(null));
    php_sites(&team, &server, 1).await?;
    let text = shown().await;
    let text = text.as_str().unwrap_or_default();
    assert!(
        text.contains("has 6 Laravel PHP sites, and its memory holds about 6."),
        "{text}"
    );
    create(&app, &user, &form(&server)).await.assert_redirect();
    Ok(())
}

async fn new_site(team: &Team) -> laravel::Result<Site> {
    let mut site = Site::factory().recycle(team).create().await?;
    on_agent(site.server_id, "0.14.0").await?;
    update!(site {
        runtime: Runtime::Php,
        php_version: "8.4",
        binary_name: PHP_PROGRAM,
    })
    .await?;
    Ok(site)
}

#[laravel::test]
async fn setup_retries_the_same_php_installation_after_a_lost_start(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let site = new_site(&team).await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("agent.version", FakeResponse::ok().stdout(AGENT));
    runner.on_key("site.database.sign_in", FakeResponse::ok().stdout("1"));
    let checks = AtomicUsize::new(0);
    runner.on(
        move |command| command.key == "php.status" && checks.fetch_add(1, Ordering::Relaxed) == 0,
        versions(&["8.5"], None),
    );
    runner.on_key("php.status", versions(&["8.4", "8.5"], None));
    let starts = AtomicUsize::new(0);
    runner.on(
        move |command| command.key == "job.start" && starts.fetch_add(1, Ordering::Relaxed) == 0,
        FakeResponse::exit(255),
    );
    runner.on_key("job.start", job("install_php", "running", "installing", json!({})));
    runner.on_key("job.status", job("install_php", "succeeded", "installing", json!({})));

    Box::pin(app.job(SetUpSite { site_id: site.id }).into_future())
        .await
        .assert_succeeded();
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    let history = runner.history();
    let starts: Vec<_> = history.iter().filter(|command| command.key == "job.start").collect();
    assert_eq!(starts.len(), 2);
    assert!(starts[0].stdin.is_some() && starts[0].stdin == starts[1].stdin);
    let id = sent(&runner).id;
    assert!(
        history
            .iter()
            .any(|command| command.key == "job.status" && command.script.contains(&id))
    );
    Ok(())
}

#[laravel::test]
async fn the_setup_installs_the_php_version_first_and_shows_it(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let site = new_site(&team).await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("agent.version", FakeResponse::ok().stdout(AGENT));
    let asked = Arc::new(AtomicUsize::new(0));
    let first = asked.clone();
    runner.on(
        move |command| command.key == "php.status" && first.fetch_add(1, Ordering::Relaxed) == 0,
        versions(&["8.5"], None),
    );
    runner.on_key("php.status", versions(&["8.4", "8.5"], None));
    runner.on_key("job.start", job("install_php", "succeeded", "installing", json!({})));
    runner.on_key("site.database.sign_in", FakeResponse::ok().stdout("1"));

    Box::pin(app.job(SetUpSite { site_id: site.id }).into_future())
        .await
        .assert_succeeded();

    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    let JobWork::InstallPhp { version } = sent(&runner).work else {
        panic!("not an installation");
    };
    assert_eq!(version, PhpVersion::V8_4);
    let keys = runner.keys();
    let at = |key: &str| keys.iter().position(|one| one == key);
    assert!(at("job.start") < at("site.directories"), "{keys:?}");

    let environment = site.environment.as_deref().unwrap();
    let line = |name: &str| environment.lines().position(|line| line.starts_with(name));
    assert!(environment.contains("\nDB_CONNECTION=pgsql\n") && environment.contains("DB_URL=\"${DATABASE_URL}\"\n"));
    assert!(line("DATABASE_URL=") < line("DB_URL="), "{environment}");
    let address = format!("@127.0.0.1:5432/{}?host=/var/run/postgresql\n", site.database_name());
    assert!(environment.contains(&address), "{environment}");
    // The site works now, so the page shows no output of the setup.
    assert!(php_versions::install_output(&site).await.is_empty());
    support::assert_page_hides(&app, &user, &format!("/sites/{}", site.public_id), &["postgres://"]).await;
    Ok(())
}

/// What a job answers about its output: the lines it still has, after `before` older ones.
fn output(before: usize, lines: &[&str]) -> Value {
    json!({ "output": { "before": before, "lines": lines } })
}

#[laravel::test]
async fn the_setup_shows_each_line_of_the_installation_once(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let site = new_site(&team).await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("agent.version", FakeResponse::ok().stdout(AGENT));
    runner.on_key("php.status", versions(&["8.5"], None));
    let first = output(0, &["Unpacking php8.4-cli (8.4.29-1) ..."]);
    runner.on_key("job.start", job("install_php", "running", "installing", first));
    let mut last = output(
        0,
        &[
            "Unpacking php8.4-cli (8.4.29-1) ...",
            "E: Sub-process returned an error code (1)",
        ],
    );
    last["problem"] = json!("packages_failed");
    runner.on_key("job.status", job("install_php", "failed", "installing", last));

    Box::pin(app.job(SetUpSite { site_id: site.id }).into_future())
        .await
        .assert_succeeded();

    let lines = php_versions::install_output(&Site::find_or_fail(site.id).await?).await;
    let said: Vec<_> = lines
        .iter()
        .filter(|line| line.tone == LineTone::Output)
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(
        said,
        [
            "Unpacking php8.4-cli (8.4.29-1) ...",
            "E: Sub-process returned an error code (1)"
        ]
    );
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("setup_php", 4)
        .equals("setup_php.2.tone", "output");
    Ok(())
}

#[laravel::test]
async fn a_version_that_cannot_be_installed_stops_the_setup_with_the_reason(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let site = new_site(&team).await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("agent.version", FakeResponse::ok().stdout(AGENT));
    runner.on_key("php.status", versions(&["8.5"], None));
    runner.on_key(
        "job.start",
        job(
            "install_php",
            "failed",
            "installing",
            json!({ "problem": "packages_failed" }),
        ),
    );

    Box::pin(app.job(SetUpSite { site_id: site.id }).into_future())
        .await
        .assert_succeeded();

    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, SetupStatus::Failed);
    let error = site.setup_error.clone().unwrap_or_default();
    assert!(error.starts_with("Could not install PHP 8.4. "), "{error}");
    assert!(
        !runner.keys().iter().any(|key| key.starts_with("site.")),
        "{:?}",
        runner.keys()
    );
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("setup_php", 2)
        .equals("setup_stage", "php");
    Ok(())
}

#[laravel::test]
async fn a_php_site_without_a_database_keeps_its_state_in_files(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let mut site = new_site(&team).await?;
    update!(site { database: "none" }).await?;
    let values = baseline::values(&site, None);
    for (key, value) in [
        ("CACHE_STORE", "file"),
        ("SESSION_DRIVER", "file"),
        ("QUEUE_CONNECTION", "sync"),
    ] {
        assert!(values.contains(&(key, value.to_owned())), "{values:?}");
    }
    assert!(!values.iter().any(|(key, _)| key.starts_with("DB_")));
    Ok(())
}

pub(super) async fn ask(app: &Application, user: &User, site: &Site, version: &str) -> laravel::testing::TestResponse {
    app.put(format!("/sites/{}/php-version", site.public_id))
        .acting_as(user)
        .from(&format!("/sites/{}", site.public_id))
        .json(json!({ "version": version }))
        .await
}

async fn reason(app: &Application, user: &User, site: &Site, version: &str) -> String {
    let response = ask(app, user, site, version).await;
    response.assert_status(422);
    response.json()["errors"]["version"][0]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[laravel::test]
async fn only_an_admin_changes_the_version_and_the_agent_must_know_how(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.13.0").await?;
    let text = reason(&app, &owner, &site, "8.5").await;
    assert!(
        text.starts_with("Changing the PHP version needs sokmo-agent 0.14.0 or later, and"),
        "{text}"
    );
    on_agent(site.server_id, "0.14.0").await?;
    assert!(
        reason(&app, &owner, &site, "8.4")
            .await
            .contains("runs PHP 8.4 already")
    );
    assert!(reason(&app, &owner, &site, "8.5\nx").await.contains("Choose PHP"));

    for role in [TeamRole::Deployer, TeamRole::Viewer] {
        let user = User::factory().create().current_team_id(team.id).await?;
        user.teams().attach((team.id, joined!(Membership { role }))).await?;
        ask(&app, &user, &site, "8.5").await.assert_forbidden();
    }
    let (stranger, _) = support::owner().await?;
    ask(&app, &stranger, &site, "8.5").await.assert_not_found();
    assert_eq!(SitePhpChange::query().count().await?, 0);

    let mut rust = site.clone();
    update!(rust {
        runtime: Runtime::Rust,
        php_version: None::<String>
    })
    .await?;
    assert!(
        reason(&app, &owner, &rust, "8.5")
            .await
            .contains("Only a Laravel PHP site")
    );
    Ok(())
}

async fn choose(app: &Application, user: &User, site: &Site, settings: Value) -> laravel::testing::TestResponse {
    app.put(format!("/sites/{}/php-settings", site.public_id))
        .acting_as(user)
        .from(&format!("/sites/{}/php", site.public_id))
        .json(settings)
        .await
}

async fn no(app: &Application, user: &User, site: &Site, settings: Value) -> String {
    let response = choose(app, user, site, settings).await;
    response.assert_status(422);
    let errors = response.json();
    let first = errors["errors"].as_object().and_then(|errors| errors.values().next());
    first.and_then(|error| error[0].as_str()).unwrap_or_default().to_owned()
}

#[laravel::test]
async fn only_an_admin_chooses_values_and_only_ones_that_make_sense(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.14.0").await?;
    let more = json!({ "memory": 256 });
    assert!(
        no(&app, &owner, &site, more.clone())
            .await
            .starts_with("Changing PHP settings needs sokmo-agent 0.15.0 or later, and")
    );
    on_agent(site.server_id, "0.15.0").await?;
    assert!(
        no(&app, &owner, &site, json!({}))
            .await
            .contains("has these values already")
    );
    for role in [TeamRole::Deployer, TeamRole::Viewer] {
        let user = User::factory().create().current_team_id(team.id).await?;
        user.teams().attach((team.id, joined!(Membership { role }))).await?;
        choose(&app, &user, &site, more.clone()).await.assert_forbidden();
    }
    let (stranger, _) = support::owner().await?;
    choose(&app, &stranger, &site, more.clone()).await.assert_not_found();
    for wrong in [
        json!({ "memory": 31 }),
        json!({ "memory": 2049 }),
        json!({ "processes": 0 }),
        json!({ "upload": 0 }),
        json!({ "seconds": 3601 }),
        json!({ "fields": 99 }),
        json!({ "start": "sometimes" }),
        json!({ "memory": "128\nuser = root" }),
        json!({ "max_memory": 5000 }),
        json!({ "job_memory": 127 }),
        json!({ "job_memory": 4097 }),
        json!({ "block_commands": "exec" }),
        json!({ "more": { "error_log": 1 } }),
        json!({ "more": { "max_file_uploads": 501 } }),
        json!({ "more": { "max_file_uploads": "20\nuser = root" } }),
        // The site runs PHP 8.4, which has no such limit.
        json!({ "max_memory": 512 }),
    ] {
        app.travel(1.minute());
        choose(&app, &owner, &site, wrong).await.assert_status(422);
    }
    app.travel(1.minute());
    let mut new = site.clone();
    update!(new {
        current_release_id: None::<u64>
    })
    .await?;
    assert!(
        no(&app, &owner, &new, more.clone())
            .await
            .starts_with("Deploy the site first.")
    );
    update!(new { runtime: Runtime::Rust }).await?;
    assert!(
        no(&app, &owner, &new, more)
            .await
            .contains("Only a Laravel PHP site has PHP settings")
    );
    app.get(format!("/sites/{}/php", site.public_id))
        .acting_as(&owner)
        .await
        .assert_not_found();
    assert_eq!(SitePhpChange::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn a_site_gets_the_values_that_work(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    let page = format!("/sites/{}/php", site.public_id);
    create!(ServerMetric {
        server_id: site.server_id,
        captured_at: Timestamp::now(),
        mem_total_bytes: Some(4_080_218_931_i64),
    })
    .await?;
    app.get(&page)
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("php_values.chosen", json!({}))
        .equals("php_values.usual.processes", 16)
        .equals("php_values.usual.start", "ready")
        .equals("php_values.limits.memory", json!([32, 2048]))
        .equals("php_values.limits.job_memory", json!([128, 4096]))
        .equals("php_values.max_memory_since", "8.5")
        .equals("php_values.commands.5", "proc_open")
        .has_count("php_values.more", 8)
        .equals("php_values.more.1.ini", "max_file_uploads")
        .equals("php_values.more.1.usual", 20)
        .missing("php_values.more.1.form")
        .equals("php_values.memory.total", 3891)
        .equals("php_values.memory.database", true)
        .equals("php_values.neighbours", 0)
        .missing("php_values.problem")
        .missing("php_values.before");
    // The other parts of the page do not ask for it.
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("php_values", Value::Null);

    choose(
        &app,
        &owner,
        &site,
        json!({
            "memory": 256, "processes": 8, "start": "needed", "job_memory": 512, "block_commands": true,
            "more": { "max_file_uploads": 50, "pm.max_requests": 500 }
        }),
    )
    .await
    .assert_redirect_to(&page);
    queue.assert_pushed::<app::jobs::ChangeSitePhp>();
    let change = SitePhpChange::query().first_or_fail().await?;
    assert_eq!(change.from_version, change.to_version);
    let runner = support::backups::server("0.15.0");
    runner.on_key("job.start", job("change_php", "running", "starting", json!({})));
    let (change, again) = step(&change, &runner).await?;
    assert!(again);
    let wanted = PhpSettings {
        memory: Some(256),
        processes: Some(8),
        start: Some(PhpStart::Needed),
        job_memory: Some(512),
        block_commands: true,
        more: serde_json::from_value(json!({ "max_file_uploads": 50, "pm.max_requests": 500 })).unwrap(),
        ..PhpSettings::default()
    };
    assert!(matches!(
        sent(&runner).work,
        JobWork::ChangePhp { version: PhpVersion::V8_4, settings: Some(sent), .. } if sent == wanted
    ));
    app.get(&page)
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("php.change.settings", true)
        .equals("php_values.chosen", json!({}));

    let runner = FakeRunner::new();
    runner.on_key("job.status", job("change_php", "succeeded", "changing", json!({})));
    let (change, _) = step(&change, &runner).await?;
    assert_eq!(change.state, PhpChangeState::Done);
    assert_eq!(change.log.last().unwrap().text, "The site has the new values");
    let now = Site::find_or_fail(site.id).await?;
    assert_eq!(now.chosen_php(), wanted);
    assert_eq!(now.target()?.php_settings, wanted);
    let changed = json!([
        "memory for one request from 128 MB to 256 MB",
        "processes from automatic to 8",
        "processes ready from automatic to when needed",
        "memory for one job from no limit to 512 MB",
        "system commands from web pages from allowed to blocked",
        "files in one upload from 20 to 50",
        "requests for one process from 1000 to 500"
    ]);
    app.get("/audit")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("entries.0.action", "site.php_settings")
        .equals("entries.0.meta", json!({ "changed": changed }));
    app.get(&page)
        .acting_as(&owner)
        .await
        .assert_inertia()
        .missing("php.change")
        .equals("php_values.before.settings", json!({}))
        .equals("php_values.before.actor", &owner.name);

    // Another version keeps them.
    ask(&app, &owner, &site, "8.5").await.assert_redirect();
    let version = SitePhpChange::query().latest(SitePhpChange::id).first_or_fail().await?;
    let runner = support::backups::server("0.15.0");
    runner.on_key("job.start", job("change_php", "running", "starting", json!({})));
    let (version, _) = step(&version, &runner).await?;
    assert!(matches!(
        sent(&runner).work,
        JobWork::ChangePhp {
            settings: None,
            extensions: None,
            ..
        }
    ));
    let runner = FakeRunner::new();
    runner.on_key("job.status", job("change_php", "succeeded", "changing", json!({})));
    step(&version, &runner).await?;
    let now = Site::find_or_fail(site.id).await?;
    assert_eq!((now.php(), now.chosen_php()), (Some(PhpVersion::V8_5), wanted));
    app.get(&page)
        .acting_as(&owner)
        .await
        .assert_inertia()
        .missing("php_values.max_memory_since");
    app.get("/audit")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("entries.0.meta", json!({ "from": "8.4", "to": "8.5" }));

    // Back to the defaults: nothing is chosen any more.
    choose(&app, &owner, &site, json!({})).await.assert_redirect();
    let back = SitePhpChange::query().latest(SitePhpChange::id).first_or_fail().await?;
    let runner = support::backups::server("0.15.0");
    runner.on_key("job.start", job("change_php", "running", "starting", json!({})));
    let (back, _) = step(&back, &runner).await?;
    let runner = FakeRunner::new();
    runner.on_key("job.status", job("change_php", "succeeded", "changing", json!({})));
    step(&back, &runner).await?;
    assert!(Site::find_or_fail(site.id).await?.php_settings.is_none());
    Ok(())
}

#[laravel::test]
async fn values_that_do_not_work_leave_the_site_as_it_was(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    for (problem, words) in [
        ("trial_failed", "In a trial with the new values,"),
        (
            "php_undone",
            "The site did not work with the new values, so it has the old ones again.",
        ),
        ("site_unhealthy", "The site does not answer on its health page now."),
    ] {
        app.travel(1.minute());
        choose(&app, &owner, &site, json!({ "memory": 32 }))
            .await
            .assert_redirect();
        let change = SitePhpChange::query().latest(SitePhpChange::id).first_or_fail().await?;
        let runner = support::backups::server("0.15.0");
        runner.on_key("job.start", job("change_php", "running", "starting", json!({})));
        let (change, _) = step(&change, &runner).await?;
        let runner = FakeRunner::new();
        runner.on_key("php.status", versions(&["8.4"], Some((site.id, "8.4"))));
        runner.on_key(
            "job.status",
            job("change_php", "failed", "trying", json!({ "problem": problem })),
        );
        let (change, again) = step(&change, &runner).await?;
        assert!(!again && change.state == PhpChangeState::Failed && change.leftover.is_none());
        let error = change.error.unwrap();
        assert!(error.starts_with(words), "{error}");
        assert!(Site::find_or_fail(site.id).await?.php_settings.is_none());
    }
    Ok(())
}

#[laravel::test]
async fn a_limit_for_background_work_speaks_of_the_workers(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    choose(&app, &owner, &site, json!({ "job_memory": 256 }))
        .await
        .assert_redirect();
    let change = SitePhpChange::query().first_or_fail().await?;
    let runner = support::backups::server("0.15.0");
    runner.on_key("job.start", job("change_php", "running", "starting", json!({})));
    let (change, _) = step(&change, &runner).await?;
    let runner = FakeRunner::new();
    let restarting = job("change_php", "running", "restarting_workers", json!({}));
    runner.on_key("job.status", restarting);
    let (change, _) = step(&change, &runner).await?;
    let words = "Restarting the workers. They finish their jobs first";
    assert!(change.log.iter().any(|line| line.text == words), "{:?}", change.log);
    let runner = FakeRunner::new();
    runner.on_key("php.status", versions(&["8.4"], Some((site.id, "8.4"))));
    let failed = json!({ "problem": "php_undone" });
    runner.on_key("job.status", job("change_php", "failed", "restoring", failed));
    let (change, _) = step(&change, &runner).await?;
    assert!(
        change
            .error
            .unwrap()
            .starts_with("The workers did not start with the new limit")
    );
    Ok(())
}

#[laravel::test]
async fn the_server_says_which_values_it_has_when_the_job_was_cut_off(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    for (has, state) in [
        (json!([]), PhpChangeState::Failed),
        (
            json!([{ "site": site.id, "settings": { "memory": 256 } }]),
            PhpChangeState::Done,
        ),
    ] {
        choose(&app, &owner, &site, json!({ "memory": 256 }))
            .await
            .assert_redirect();
        let change = SitePhpChange::query().latest(SitePhpChange::id).first_or_fail().await?;
        let runner = support::backups::server("0.15.0");
        runner.on_key("job.start", job("change_php", "running", "starting", json!({})));
        let (change, _) = step(&change, &runner).await?;
        let status = json!({
            "versions": [{ "version": "8.4", "release": "8.4.14", "ready": true, "sites": [site.id], "in_use": false }],
            "terminal": null, "suggested": null, "settings": has
        });
        let runner = FakeRunner::new();
        runner.on_key("php.status", FakeResponse::ok().stdout(status.to_string()));
        runner.on_key(
            "job.status",
            job("change_php", "failed", "changing", json!({ "problem": "interrupted" })),
        );
        let (change, _) = step(&change, &runner).await?;
        assert_eq!(change.state, state, "{:?}", change.error);
        if state == PhpChangeState::Failed {
            assert!(change.error.unwrap().contains("The site keeps its values. Try again."));
        }
    }
    assert_eq!(Site::find_or_fail(site.id).await?.chosen_php().memory, Some(256));
    Ok(())
}

pub(super) async fn step(change: &SitePhpChange, runner: &FakeRunner) -> laravel::Result<(SitePhpChange, bool)> {
    let remote = support::backups::remote(runner);
    let again = Box::pin(php_versions::advance(&remote, change.id)).await?;
    Ok((SitePhpChange::find_or_fail(change.id).await?, again != Next::Over))
}

#[laravel::test]
async fn a_site_moves_to_another_version_when_the_server_says_it_works(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.14.0").await?;
    ask(&app, &owner, &site, "8.5").await.assert_redirect();
    queue.assert_pushed::<app::jobs::ChangeSitePhp>();
    let change = SitePhpChange::query().first_or_fail().await?;
    assert_eq!(change.state, PhpChangeState::Queued);

    // Nothing else touches the site meanwhile.
    let release = Release::find_or_fail(site.current_release_id.or_abort(500)?).await?;
    let deploy = deployments::deploy(&site, &release, Trigger::Manual, Actor::GitHub).await;
    assert!(deploy.unwrap_err().is::<SiteBusy>());
    assert!(
        reason(&app, &owner, &site, "8.6")
            .await
            .contains("another change of this site is running")
    );

    let runner = support::backups::server("0.14.0");
    runner.on_key("job.start", job("change_php", "running", "starting", json!({})));
    let (change, again) = step(&change, &runner).await?;
    assert!(again && change.job_id.is_some());
    let request = sent(&runner);
    assert_eq!(request.id, change.job_id.unwrap().to_string());
    assert!(matches!(
        request.work,
        JobWork::ChangePhp {
            version: PhpVersion::V8_5,
            ..
        }
    ));

    let runner = FakeRunner::new();
    runner.on_key("job.status", job("change_php", "running", "trying", json!({})));
    let (change, again) = step(&change, &runner).await?;
    assert!(again && change.log.last().unwrap().text.contains("Trying PHP 8.5"));
    assert_eq!(step(&change, &runner).await?.0.log.len(), change.log.len());
    assert_eq!(Site::find_or_fail(site.id).await?.php(), Some(PhpVersion::V8_4));

    let runner = FakeRunner::new();
    let old = json!({ "old_php": { "web": 0, "workers": 2, "scheduler": 0, "other": 0 } });
    runner.on_key("job.status", job("change_php", "succeeded", "restarting_workers", old));
    let (change, again) = step(&change, &runner).await?;
    assert!(!again);
    assert_eq!(change.state, PhpChangeState::Done);
    assert_eq!(change.log.last().unwrap().text, "Still finishing on PHP 8.4: 2 workers");
    assert_eq!(Site::find_or_fail(site.id).await?.php(), Some(PhpVersion::V8_5));
    let diary = AuditLog::query()
        .filter(AuditLog::action.eq("site.php"))
        .order_by(AuditLog::id)
        .pluck(AuditLog::result)
        .await?;
    assert_eq!(diary, ["started", "succeeded"]);
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("php.version", "8.5")
        .missing("php.change")
        .missing("php.problem");
    Ok(())
}

#[laravel::test]
async fn a_version_that_does_not_work_leaves_the_site_as_it_was(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.14.0").await?;
    ask(&app, &owner, &site, "8.5").await.assert_redirect();
    let change = SitePhpChange::query().first_or_fail().await?;
    let runner = support::backups::server("0.14.0");
    runner.on_key("job.start", job("change_php", "running", "starting", json!({})));
    let (change, _) = step(&change, &runner).await?;

    let runner = FakeRunner::new();
    runner.on_key("php.status", versions(&["8.4", "8.5"], Some((site.id, "8.4"))));
    let failed = json!({ "problem": "trial_failed", "health": 500 });
    runner.on_key("job.status", job("change_php", "failed", "trying", failed));
    let (change, again) = step(&change, &runner).await?;
    assert!(!again);
    assert_eq!(change.state, PhpChangeState::Failed);
    let error = change.error.unwrap();
    assert!(error.ends_with("It answered 500."), "{error}");
    assert_eq!(Site::find_or_fail(site.id).await?.php(), Some(PhpVersion::V8_4));
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("php.change.state", "failed")
        .equals("php.change.to", "8.5");
    // Another try is allowed.
    ask(&app, &owner, &site, "8.6").await.assert_redirect();
    Ok(())
}

#[laravel::test]
async fn a_change_keeps_the_newest_output_of_apt_in_its_log(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    ask(&app, &owner, &site, "8.5").await.assert_redirect();
    let change = SitePhpChange::query().first_or_fail().await?;
    let runner = support::backups::server("0.15.0");
    runner.on_key("job.start", job("change_php", "running", "starting", json!({})));
    let (mut change, _) = step(&change, &runner).await?;

    let outputs = |change: &SitePhpChange| -> Vec<String> {
        let lines = change.log.iter().filter(|line| line.tone == LineTone::Output);
        lines.map(|line| line.text.clone()).collect()
    };
    let all: Vec<String> = (0..500).map(|line| format!("Setting up a{line} (1) ...")).collect();
    for before in [0, 0, 50, 400] {
        let lines: Vec<&str> = all[before..before + 100].iter().map(String::as_str).collect();
        let runner = FakeRunner::new();
        let answer = job("change_php", "running", "installing", output(before, &lines));
        runner.on_key("job.status", answer);
        change = step(&change, &runner).await?.0;
        if before == 0 {
            assert_eq!(outputs(&change), all[..100]);
        }
    }
    let kept = outputs(&change);
    assert_eq!(kept.len(), 200);
    assert_eq!((&kept[99], &kept[100], &kept[199]), (&all[149], &all[400], &all[499]));
    // Our own sentences stay, and an older agent sends no output.
    let own = change.log.len() - kept.len();
    let runner = FakeRunner::new();
    runner.on_key("job.status", job("change_php", "running", "trying", json!({})));
    let (change, _) = step(&change, &runner).await?;
    assert_eq!((outputs(&change).len(), change.log.len()), (200, 200 + own + 1));
    Ok(())
}

/// A change of `site` to PHP 8.5 that failed on a server that had `had` and has `has` now.
async fn failed(
    app: &Application,
    owner: &User,
    site: &Site,
    had: &[&str],
    has: FakeResponse,
) -> laravel::Result<SitePhpChange> {
    ask(app, owner, site, "8.5").await.assert_redirect();
    let change = SitePhpChange::query().latest(SitePhpChange::id).first_or_fail().await?;
    let runner = support::backups::server("0.14.0");
    runner.on_key("php.status", versions(had, Some((site.id, "8.4"))));
    runner.on_key("job.start", job("change_php", "running", "starting", json!({})));
    let (change, _) = step(&change, &runner).await?;
    let runner = FakeRunner::new();
    runner.on_key("php.status", has);
    let problem = json!({ "problem": "trial_failed", "health": 500 });
    runner.on_key("job.status", job("change_php", "failed", "trying", problem));
    let (change, again) = step(&change, &runner).await?;
    assert!(!again && change.state == PhpChangeState::Failed);
    Ok(change)
}

pub(super) async fn remove(app: &Application, user: &User, site: &Site) -> laravel::testing::TestResponse {
    app.delete(format!("/sites/{}/php-leftover", site.public_id))
        .acting_as(user)
        .from(&format!("/sites/{}/settings", site.public_id))
        .json(json!({}))
        .await
}

async fn refusal(app: &Application, user: &User, site: &Site) -> String {
    let response = remove(app, user, site).await;
    response.assert_status(422);
    let errors = response.json();
    errors["errors"]["leftover"][0].as_str().unwrap_or_default().to_owned()
}

#[laravel::test]
async fn a_version_is_only_offered_for_removal_when_the_failed_try_brought_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.14.0").await?;
    let on = Some((site.id, "8.4"));
    let both = ["8.4", "8.5"];
    let with = |more: Value| {
        let mut one = json!({ "version": "8.5", "release": "8.5.14", "ready": true, "sites": [], "in_use": false });
        let mut status = json!({ "versions": [], "terminal": null, "suggested": null });
        for (key, value) in more.as_object().into_iter().flatten() {
            let place = if key == "terminal" { &mut status } else { &mut one };
            place[key] = value.clone();
        }
        status["versions"] = json!([one]);
        FakeResponse::ok().stdout(status.to_string())
    };
    for (why, had, has, offered) in [
        ("the server had it", &both[..], versions(&both, on), false),
        ("apt could not install it", &both[..1], versions(&both[..1], on), false),
        (
            "a site uses it",
            &both[..1],
            with(json!({ "sites": [site.id + 1] })),
            false,
        ),
        ("a process uses it", &both[..1], with(json!({ "in_use": true })), false),
        (
            "the terminal uses it",
            &both[..1],
            with(json!({ "terminal": "8.5" })),
            false,
        ),
        ("the server does not say", &both[..1], FakeResponse::exit(1), false),
        ("the try brought it", &both[..1], versions(&both, on), true),
        ("an earlier try brought it", &both[..], versions(&both, on), true),
    ] {
        // Ten requests a minute are allowed.
        app.travel(1.minute());
        let change = failed(&app, &owner, &site, had, has).await?;
        assert_eq!(change.leftover, offered.then_some(PhpLeftover::Offered), "{why}");
        let page = app
            .get(format!("/sites/{}", site.public_id))
            .acting_as(&owner)
            .await
            .assert_inertia();
        if offered {
            page.equals("php.change.leftover", json!({ "state": "offered", "error": null }));
        } else {
            page.missing("php.change.leftover");
            assert_eq!(
                refusal(&app, &owner, &site).await,
                "There is no PHP version left to remove."
            );
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_version_that_a_failed_try_left_is_removed_with_one_press(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.14.0").await?;
    let has = versions(&["8.4", "8.5"], Some((site.id, "8.4")));
    failed(&app, &owner, &site, &["8.4"], has).await?;

    for role in [TeamRole::Deployer, TeamRole::Viewer] {
        let user = User::factory().create().current_team_id(team.id).await?;
        user.teams().attach((team.id, joined!(Membership { role }))).await?;
        remove(&app, &user, &site).await.assert_forbidden();
    }
    let (stranger, _) = support::owner().await?;
    remove(&app, &stranger, &site).await.assert_not_found();

    // The job of the change ended, and nothing runs jobs here that would let go of its lock.
    app.travel(1.hour());
    remove(&app, &owner, &site).await.assert_redirect();
    // A second press changes nothing.
    remove(&app, &owner, &site).await.assert_redirect();
    queue.assert_pushed_times::<app::jobs::ChangeSitePhp>(2);
    let change = SitePhpChange::query().first_or_fail().await?;
    assert_eq!(change.leftover, Some(PhpLeftover::Queued));
    assert!(
        reason(&app, &owner, &site, "8.6")
            .await
            .contains("is removing a PHP version")
    );

    let runner = support::backups::server("0.14.0");
    runner.on_key("job.start", job("remove_php", "running", "starting", json!({})));
    let (change, again) = step(&change, &runner).await?;
    assert!(again && change.leftover == Some(PhpLeftover::Removing));
    let request = sent(&runner);
    assert_eq!(request.id, change.removal_job_id.unwrap().to_string());
    assert!(matches!(
        request.work,
        JobWork::RemovePhp {
            version: PhpVersion::V8_5
        }
    ));

    // The panel stops and starts: the minute that follows asks the server again.
    let runner = support::FakeRemote::new().install(&app);
    let line = "Removing php8.5-cli (8.5.14-1) ...";
    runner.on_key(
        "job.status",
        job("remove_php", "running", "removing", output(0, &[line])),
    );
    app.travel(1.hour());
    php_versions::move_along().await?;
    queue.assert_pushed_times::<app::jobs::ChangeSitePhp>(3);
    let (change, again) = step(&change, &runner).await?;
    assert!(again && change.log.last().unwrap().text == line);

    let runner = FakeRunner::new();
    runner.on_key(
        "job.status",
        job("remove_php", "succeeded", "removing", output(0, &[line])),
    );
    let (change, again) = step(&change, &runner).await?;
    assert!(!again);
    assert_eq!(
        change.log.last().unwrap().text,
        format!(
            "PHP 8.5 is removed from {}",
            Server::find_or_fail(site.server_id).await?.name
        )
    );
    let diary = AuditLog::query()
        .filter(AuditLog::action.eq("server.php_remove"))
        .order_by(AuditLog::id)
        .get()
        .await?;
    let states: Vec<_> = diary.iter().map(|entry| entry.result.as_str()).collect();
    assert_eq!(states, ["started", "succeeded"]);
    for entry in diary {
        assert_eq!(entry.meta.unwrap()["server_id"], site.server_id);
    }
    app.get("/audit")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("entries.0.action", "server.php_remove")
        .equals("entries.0.meta", json!({ "version": "8.5" }));
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("php.change.state", "failed")
        .equals("php.change.leftover", json!({ "state": "removed", "error": null }));
    Ok(())
}

#[laravel::test]
async fn the_reason_why_a_version_stays_is_shown_and_another_try_is_allowed(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.14.0").await?;
    let has = versions(&["8.4", "8.5"], Some((site.id, "8.4")));
    let mut change = failed(&app, &owner, &site, &["8.4"], has).await?;

    for problem in [JobProblem::PhpInUse, JobProblem::PhpInTerminal] {
        remove(&app, &owner, &site).await.assert_redirect();
        let runner = support::backups::server("0.14.0");
        runner.on_key("job.start", job("remove_php", "running", "starting", json!({})));
        change = step(&change, &runner).await?.0;
        let runner = FakeRunner::new();
        let refused = json!({ "problem": problem });
        runner.on_key("job.status", job("remove_php", "failed", "removing", refused));
        let (now, again) = step(&change, &runner).await?;
        assert!(!again);
        change = now;
        app.get(format!("/sites/{}", site.public_id))
            .acting_as(&owner)
            .await
            .assert_inertia()
            .equals(
                "php.change.leftover",
                json!({ "state": "kept", "error": problem.message() }),
            );
    }
    // A server that runs something else.
    remove(&app, &owner, &site).await.assert_redirect();
    let runner = support::backups::server("0.14.0");
    let busy = json!({ "answer": "busy", "running": "x" });
    runner.on_key("job.start", FakeResponse::ok().stdout(busy.to_string()));
    let (change, again) = step(&change, &runner).await?;
    assert!(!again && change.leftover == Some(PhpLeftover::Kept));
    assert!(change.removal_error.as_ref().unwrap().contains("busy with another job"));

    // The connection broke, and the job can still be on its way to the server.
    remove(&app, &owner, &site).await.assert_redirect();
    let runner = support::backups::server("0.14.0");
    runner.on_key("job.start", FakeResponse::exit(255).stderr("Connection timed out"));
    runner.on_key("job.status", support::backups::unknown());
    let (change, again) = step(&change, &runner).await?;
    assert!(again && change.leftover == Some(PhpLeftover::Removing));
    app.travel(4.minutes());
    let (change, again) = step(&change, &runner).await?;
    assert!(!again && change.leftover == Some(PhpLeftover::Kept));

    // One that gives no answer at all.
    remove(&app, &owner, &site).await.assert_redirect();
    let runner = support::backups::server("0.14.0");
    for key in ["job.start", "job.status"] {
        runner.on_key(key, FakeResponse::exit(255).stderr("Connection timed out"));
    }
    let remote = support::backups::remote(&runner);
    let next = Box::pin(php_versions::advance(&remote, change.id)).await?;
    assert_eq!(next, Next::Silent);
    let change = SitePhpChange::find_or_fail(change.id).await?;
    assert_eq!(change.leftover, Some(PhpLeftover::Removing));
    Ok(())
}

#[laravel::test]
async fn a_removal_waits_for_other_work_and_ends_when_a_site_uses_the_version(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.14.0").await?;
    let has = versions(&["8.4", "8.5"], Some((site.id, "8.4")));
    failed(&app, &owner, &site, &["8.4"], has).await?;
    let shown = async || {
        app.get(format!("/sites/{}", site.public_id))
            .acting_as(&owner)
            .await
            .assert_inertia()
    };

    let mut server = Server::find_or_fail(site.server_id).await?;
    let mut other = Site::factory().recycle(&team).recycle(&server).create().await?;
    update!(other {
        runtime: Runtime::Php,
        php_version: "8.4"
    })
    .await?;
    let mut moving = create!(SitePhpChange {
        site_id: other.id,
        actor: "Alex",
        from_version: "8.4",
        to_version: "8.6",
    })
    .await?;
    assert!(refusal(&app, &owner, &site).await.contains("Another site on"));
    // Another site is on its way to the version, and then runs it.
    update!(moving { to_version: "8.5" }).await?;
    assert!(refusal(&app, &owner, &site).await.contains("uses PHP 8.5 now"));
    shown().await.missing("php.change.leftover");
    update!(moving {
        state: PhpChangeState::Done
    })
    .await?;
    update!(other { php_version: "8.5" }).await?;
    assert!(refusal(&app, &owner, &site).await.contains("uses PHP 8.5 now"));
    shown().await.missing("php.change.leftover");
    update!(other { php_version: "8.4" }).await?;
    shown().await.has("php.change.leftover");

    update!(server { switching_agent: true }).await?;
    assert!(refusal(&app, &owner, &site).await.starts_with("Wait until"));
    update!(server { switching_agent: false }).await?;
    remove(&app, &owner, &site).await.assert_redirect();
    Ok(())
}

#[laravel::test]
async fn a_server_restart_during_a_change_is_told_as_one(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.14.0").await?;
    ask(&app, &owner, &site, "8.5").await.assert_redirect();
    let change = SitePhpChange::query().first_or_fail().await?;
    let runner = support::backups::server("0.14.0");
    runner.on_key("job.start", job("change_php", "running", "starting", json!({})));
    let (change, _) = step(&change, &runner).await?;

    let runner = FakeRunner::new();
    runner.on_key("php.status", versions(&["8.4", "8.5"], Some((site.id, "8.4"))));
    let cut = json!({ "problem": "interrupted" });
    runner.on_key("job.status", job("change_php", "failed", "changing", cut));
    let (change, again) = step(&change, &runner).await?;
    assert!(!again);
    assert_eq!(change.state, PhpChangeState::Failed);
    let error = change.error.unwrap();
    assert!(error.contains("server restart. The site keeps PHP 8.4."), "{error}");
    assert_eq!(Site::find_or_fail(site.id).await?.php(), Some(PhpVersion::V8_4));
    Ok(())
}

#[laravel::test]
async fn a_job_that_was_cut_off_after_the_move_counts_as_done(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.14.0").await?;
    ask(&app, &owner, &site, "8.5").await.assert_redirect();
    let change = SitePhpChange::query().first_or_fail().await?;
    let runner = support::backups::server("0.14.0");
    runner.on_key("job.start", job("change_php", "running", "starting", json!({})));
    let (change, _) = step(&change, &runner).await?;

    // Just after it was sent the server may not know it yet.
    let runner = FakeRunner::new();
    runner.on_key("job.status", support::backups::unknown());
    runner.on_key("php.status", versions(&["8.4", "8.5"], Some((site.id, "8.5"))));
    assert!(step(&change, &runner).await?.1);
    app.travel(5.minutes());
    let (change, again) = step(&change, &runner).await?;
    assert!(!again);
    assert_eq!(change.state, PhpChangeState::Done);
    assert_eq!(Site::find_or_fail(site.id).await?.php(), Some(PhpVersion::V8_5));
    Ok(())
}

#[laravel::test]
async fn an_agent_that_stays_old_ends_the_change_before_anything_is_sent(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.14.0").await?;
    ask(&app, &owner, &site, "8.5").await.assert_redirect();
    let change = SitePhpChange::query().first_or_fail().await?;
    let runner = support::backups::server("0.12.0");
    let (change, again) = step(&change, &runner).await?;
    assert!(!again);
    assert_eq!(change.state, PhpChangeState::Failed);
    assert!(change.error.unwrap().contains("sokmo-agent 0.14.0 or later"));
    assert!(!runner.keys().contains(&"job.start".to_owned()));
    Ok(())
}

#[laravel::test]
async fn a_build_for_another_version_is_named(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.14.0").await?;
    let mut release = Release::find_or_fail(site.current_release_id.or_abort(500)?).await?;
    for (built, shown) in [("PHP 8.5.14", Some("8.5")), ("PHP 8.4.29", None)] {
        update!(release { built_with: built }).await?;
        let page = app
            .get(format!("/sites/{}", site.public_id))
            .acting_as(&owner)
            .await
            .assert_inertia();
        match shown {
            Some(version) => page.equals("php.built_for", version),
            None => page.missing("php.built_for"),
        };
    }
    Ok(())
}

#[laravel::test]
async fn an_agent_creates_and_reads_a_php_site_over_mcp(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let token = AccessToken::issue(&user, "site-admin", TokenScope::Admin).await?;
    let call = async |tool: &str, arguments: Value| {
        app.post("/mcp")
            .token(&token.plain_text)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", "2025-06-18")
            .body(
                json!({
                    "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": { "name": tool, "arguments": arguments }
                })
                .to_string(),
            )
            .await
            .json()
            .to_string()
    };
    let site = |more: Value| {
        let mut site = json!({
            "server_id": server.id, "name": "shop", "domain": "shop.example.com", "repository": "acme/shop",
            "branch": "main", "runtime": "php", "database_kind": "postgresql"
        });
        for (key, value) in more.as_object().into_iter().flatten() {
            site[key] = value.clone();
        }
        site
    };
    let refused = call("create_site", site(json!({}))).await;
    assert!(refused.contains("still works over root"), "{refused}");
    on_agent(server.id, "0.13.0").await?;
    let refused = call("create_site", site(json!({ "php_version": "7.4" }))).await;
    assert!(refused.contains("Choose PHP 8.3, 8.4, 8.5 or 8.6."), "{refused}");
    call("create_site", site(json!({}))).await;
    let created = Site::query().first_or_fail().await?;
    assert_eq!(created.php(), Some(PhpVersion::SUGGESTED));
    let listed = call("list_sites", json!({})).await;
    assert!(
        listed.contains(r#"\"php_version\":\"8.5\""#) || listed.contains(r#""php_version":"8.5""#),
        "{listed}"
    );
    Ok(())
}

#[laravel::test]
async fn the_panel_reads_which_versions_the_live_release_accepts(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    support::github_app(&team).await?;
    let mut site = live(&team, "0.14.0").await?;
    update!(site {
        repository: "acme/shop"
    })
    .await?;
    let release = Release::find_or_fail(site.current_release_id.unwrap()).await?;
    let url = format!("/sites/{}/php-version", site.public_id);
    let (stranger, _) = support::owner().await?;
    app.get(&url).acting_as(&stranger).await.assert_not_found();

    let http = Arc::new(FakeHttpClient::new());
    app.swap(GitHub::fake(http.clone()));
    let token = r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#;
    let shop = json!({
        "full_name": "acme/shop", "private": true, "default_branch": "main", "pushed_at": null,
        "owner": { "type": "Organization" }
    });
    http.respond(201, token)
        .respond(200, json!({ "total_count": 1, "repositories": [shop] }).to_string())
        .respond(201, token)
        .respond(200, r#"{"require":{"php":"^8.4","laravel/framework":"^13.0"}}"#)
        .respond(
            200,
            r#"{"packages":[{"name":"acme/pdf","version":"2.0.0","require":{"php":"~8.4.0 || ~8.5.0"}}]}"#,
        );
    app.get(&url)
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_json(json!({ "refused": [
            { "version": "8.6", "blocked_by": "acme/pdf" }, { "version": "8.3", "blocked_by": null }
        ] }));
    // The code that serves now, not the newest of the branch.
    let read = http.requests().pop().unwrap();
    assert!(
        read.url
            .ends_with(&format!("/contents/composer.lock?ref={}", release.sha)),
        "{}",
        read.url
    );
    Ok(())
}

/// What an agent answers about one site, 10 minutes after the largest page.
fn used(site: u64, more: Value) -> Value {
    let mut report = json!({
        "site": site, "read_at": 10_000_000, "running": 3, "since": 9_990_000, "requests": 1200,
        "memory": { "most": 62 * 1024 * 1024, "at": 9_999_400 },
        "busy": { "most": 5, "at": 9_999_400 },
        "work": { "most": 1200, "at": 9_999_400 },
        "slowest": { "most": 4200, "at": 9_999_400 },
    });
    for (key, value) in more.as_object().unwrap() {
        report[key] = value.clone();
    }
    report
}

/// One upkeep of the server. How often it was asked what PHP used.
async fn upkeep(app: &Application, server_id: u64, agent: &str, answer: Value) -> usize {
    let runner = support::FakeRemote::new().install(app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout(format!("sokmo-agent {agent} protocol 1 configured")),
    );
    runner.on_key("php.usage", FakeResponse::ok().stdout(answer.to_string()));
    app.job(ServerUpkeep { server_id }).await.assert_succeeded();
    runner.keys().iter().filter(|key| *key == "php.usage").count()
}

#[laravel::test]
async fn the_page_shows_what_php_really_used(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    app.freeze_time();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    let (_, other_team) = support::owner().await?;
    let elsewhere = live(&other_team, "0.15.0").await?;
    let page = format!("/sites/{}/php", site.public_id);
    app.get(&page)
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .missing("php_values.used");

    // The clock of the server is years behind, so only the distances count.
    let now = laravel::now().timestamp();
    let answer = json!([
        used(site.id, json!({ "out_of_memory": { "count": 3, "last": 9_999_940 } })),
        used(elsewhere.id, json!({})),
        used(999_999, json!({})),
    ]);
    assert_eq!(upkeep(&app, site.server_id, "0.15.0", answer).await, 1);
    assert_eq!(
        SitePhpUsage::query().pluck::<_, u64>(SitePhpUsage::site_id).await?,
        [site.id]
    );
    let props = app
        .get(&page)
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .page()
        .props
        .clone();
    let shown = &props["php_values"]["used"];
    let at = |value: &Value| value.as_str().unwrap().parse::<Timestamp>().unwrap();
    assert_eq!(at(&shown["read_at"]).as_second(), now.as_second());
    assert_eq!(shown["memory"]["most"], json!(62 * 1024 * 1024));
    assert_eq!(at(&shown["memory"]["at"]).as_second(), now.as_second() - 600);
    assert_eq!(shown["processes"]["most"], json!(5));
    assert_eq!(shown["running"], json!(3));
    assert_eq!(shown["seconds"]["most"], json!(1200));
    assert_eq!(shown["slowest"]["most"], json!(4200));
    assert_eq!(shown["hits"]["memory"]["count"], json!(3));
    assert_eq!(at(&shown["hits"]["memory"]["last"]).as_second(), now.as_second() - 60);
    assert!(shown.get("upload").is_none() && shown["hits"].get("fields").is_none());

    // The next answer takes the place of this one.
    let answer = json!([used(site.id, json!({ "requests": 1300 }))]);
    upkeep(&app, site.server_id, "0.15.0", answer).await;
    assert_eq!(SitePhpUsage::query().count().await?, 1);
    let props = app
        .get(&page)
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .page()
        .props
        .clone();
    assert_eq!(props["php_values"]["used"]["requests"], json!(1300));
    assert!(props["php_values"]["used"]["hits"].get("memory").is_none());
    Ok(())
}

/// What the first page of a site says about requests that PHP ended.
async fn limit(app: &Application, owner: &User, site: &Site, tab: &str) -> Value {
    let page = app
        .get(format!("/sites/{}{tab}", site.public_id))
        .acting_as(owner)
        .await;
    page.assert_ok().assert_inertia().page().props["php_limit"].clone()
}

#[laravel::test]
async fn the_first_page_names_the_worst_limit_until_the_values_change(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    app.freeze_time();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    assert_eq!(limit(&app, &owner, &site, "").await, Value::Null);

    let hit = |count: u32| json!({ "count": count, "last": 9_999_940 });
    // Busy processes only make a visitor wait, so they belong to the PHP page.
    let answer = json!([used(site.id, json!({ "full": hit(9) }))]);
    upkeep(&app, site.server_id, "0.15.0", answer).await;
    assert_eq!(limit(&app, &owner, &site, "").await, Value::Null);

    let answer = json!([used(site.id, json!({ "out_of_time": hit(7) }))]);
    upkeep(&app, site.server_id, "0.15.0", answer).await;
    assert_eq!(limit(&app, &owner, &site, "").await["of"], json!("seconds"));

    let answer = json!([used(site.id, json!({ "out_of_time": hit(7), "out_of_memory": hit(3) }))]);
    upkeep(&app, site.server_id, "0.15.0", answer).await;
    let shown = limit(&app, &owner, &site, "").await;
    assert_eq!((&shown["of"], &shown["count"]), (&json!("memory"), &json!(3)));
    assert_eq!(limit(&app, &owner, &site, "/logs").await, Value::Null);

    // A limit for background work is none for web pages.
    create!(SitePhpChange {
        site_id: site.id,
        actor: "Alex",
        from_version: "8.5",
        to_version: "8.5",
        state: PhpChangeState::Done,
        from_settings: Some(Json(PhpSettings::default())),
        to_settings: Some(Json(PhpSettings {
            job_memory: Some(256),
            ..PhpSettings::default()
        })),
        finished_at: laravel::now().timestamp(),
    })
    .await?;
    assert_eq!(limit(&app, &owner, &site, "").await["of"], json!("memory"));

    // What happened before the values changed says nothing about the new ones.
    create!(SitePhpChange {
        site_id: site.id,
        actor: "Alex",
        from_version: "8.5",
        to_version: "8.5",
        state: PhpChangeState::Done,
        to_settings: Some(Json(PhpSettings {
            memory: Some(256),
            ..PhpSettings::default()
        })),
        finished_at: laravel::now().timestamp(),
        created_at: laravel::now().minus(1.minute()).timestamp(),
    })
    .await?;
    assert_eq!(limit(&app, &owner, &site, "").await, Value::Null);

    // One more after it. The first agents have it in one number with the old ones.
    app.travel(10.minutes());
    let mut report = used(site.id, json!({ "out_of_memory": hit(4) }));
    upkeep(&app, site.server_id, "0.15.0", json!([report])).await;
    let shown = limit(&app, &owner, &site, "").await;
    assert_eq!((&shown["of"], shown.get("count")), (&json!("memory"), None));

    // The others count it alone, and say when they could not read the log.
    report["out_of_memory"]["count"] = json!(1);
    report["log_read_at"] = json!(10_000_000 - 500);
    report["failures_since"] = json!(10_000_000 - 630);
    upkeep(&app, site.server_id, "0.15.0", json!([report])).await;
    assert_eq!(limit(&app, &owner, &site, "").await["count"], json!(1));
    let used = async |key: &str| {
        let page = app
            .get(format!("/sites/{}/php", site.public_id))
            .acting_as(&owner)
            .await;
        page.assert_ok().assert_inertia().page().props["php_values"]["used"][key].clone()
    };
    for (key, seconds) in [("log_read_at", 500), ("failures_since", 630)] {
        let at: Timestamp = used(key).await.as_str().unwrap().parse().unwrap();
        assert_eq!(
            at.as_second(),
            laravel::now().timestamp().as_second() - seconds,
            "{key}"
        );
    }
    // The old values came back before the server counted again: it knows of no change.
    report["failures_since"] = json!(9_990_000);
    upkeep(&app, site.server_id, "0.15.0", json!([report])).await;
    let shown = limit(&app, &owner, &site, "").await;
    assert_eq!((&shown["of"], shown.get("count")), (&json!("memory"), None));

    report["log_read_at"] = json!(10_000_000 - 900);
    upkeep(&app, site.server_id, "0.15.0", json!([report])).await;
    assert_eq!(used("log_unread_since").await, Value::Null);
    report["log_read_at"] = json!(10_000_000 - 1200);
    upkeep(&app, site.server_id, "0.15.0", json!([report])).await;
    let since: Timestamp = used("log_unread_since").await.as_str().unwrap().parse().unwrap();
    assert_eq!(since.as_second(), laravel::now().timestamp().as_second() - 1200);
    Ok(())
}

#[laravel::test]
async fn only_an_agent_that_counts_is_asked_about_php(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let mut site = live(&team, "0.14.0").await?;
    let answer = json!([used(site.id, json!({}))]);
    assert_eq!(upkeep(&app, site.server_id, "0.14.0", answer.clone()).await, 0);

    // An answer that is no list changes nothing, and the other work of the upkeep goes on.
    on_agent(site.server_id, "0.15.0").await?;
    assert_eq!(
        upkeep(&app, site.server_id, "0.15.0", json!({ "error": "no" })).await,
        1
    );
    assert_eq!(SitePhpUsage::query().count().await?, 0);

    update!(site { runtime: Runtime::Rust }).await?;
    assert_eq!(upkeep(&app, site.server_id, "0.15.0", answer).await, 0);
    Ok(())
}

async fn extend(app: &Application, user: &User, site: &Site, ask: Value) -> laravel::testing::TestResponse {
    app.put(format!("/sites/{}/php-extensions", site.public_id))
        .acting_as(user)
        .from(&format!("/sites/{}/php", site.public_id))
        .json(ask)
        .await
}

async fn not_now(app: &Application, user: &User, site: &Site, ask: Value) -> String {
    app.travel(1.minute());
    let response = extend(app, user, site, ask).await;
    response.assert_status(422);
    let errors = response.json();
    let first = errors["errors"].as_object().and_then(|errors| errors.values().next());
    first.and_then(|error| error[0].as_str()).unwrap_or_default().to_owned()
}

/// What `php status` says about extensions: PHP 8.6 has no imagick yet.
fn extension_status(site: Option<(u64, &[&str])>) -> String {
    let all = ["gmp", "imagick", "memcached", "msgpack", "soap", "xdebug", "pcov"];
    let version = |version: &str, available: &[&str]| json!({ "version": version, "installed": [], "available": available, "everywhere": [] });
    let without: Vec<_> = all.into_iter().filter(|id| *id != "imagick").collect();
    let sites: Vec<_> = site
        .iter()
        .map(|(id, on)| json!({ "site": id, "on": on, "until": null, "failing": [] }))
        .collect();
    let on: Vec<u64> = site.iter().map(|(id, _)| *id).collect();
    let status = json!({
        "versions": [{ "version": "8.4", "release": "8.4.14", "ready": true, "sites": on, "in_use": false }],
        "terminal": null, "suggested": null,
        "extensions": [version("8.4", &all), version("8.5", &all), version("8.6", &without)],
        "site_extensions": sites,
    });
    status.to_string()
}

fn extensions(site: Option<(u64, &[&str])>) -> FakeResponse {
    FakeResponse::ok().stdout(extension_status(site))
}

async fn newest() -> laravel::Result<SitePhpChange> {
    SitePhpChange::query().latest(SitePhpChange::id).first_or_fail().await
}

/// Sends the newest change to a server that takes it, and gives back what it got.
async fn start(status: FakeResponse) -> laravel::Result<(SitePhpChange, JobWork)> {
    let runner = support::backups::server("0.15.0");
    runner.on_key("php.status", status);
    runner.on_key("job.start", job("change_php", "running", "starting", json!({})));
    let (change, _) = step(&newest().await?, &runner).await?;
    assert_eq!(change.error, None);
    Ok((change, sent(&runner).work))
}

async fn finish(change: &SitePhpChange) -> laravel::Result<SitePhpChange> {
    let runner = FakeRunner::new();
    runner.on_key("job.status", job("change_php", "succeeded", "changing", json!({})));
    Ok(step(change, &runner).await?.0)
}

fn on(ids: &[&str]) -> PhpExtensions {
    PhpExtensions::of(ids.iter().copied()).unwrap()
}

/// What the last deploy said that the app asks for.
async fn asks(site: &Site, extensions: Value) -> laravel::Result<()> {
    let facts = json!({
        "php": { "asked": null, "suggested": null, "refused": [], "extensions": { "list": extensions, "packages": true } },
        "jobs": false, "jobs_began": false
    });
    create!(SiteAppReading {
        site_id: site.id,
        release_id: site.current_release_id.or_abort(500)?,
        facts: laravel::db::Json(serde_json::from_value::<AppFacts>(facts).unwrap()),
    })
    .await?;
    Ok(())
}

#[laravel::test]
async fn only_an_admin_adds_extensions_and_only_ones_that_can_work(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut site = live(&team, "0.14.0").await?;
    let add = |ids: &[&str]| json!({ "add": ids });
    let text = not_now(&app, &owner, &site, add(&["imagick"])).await;
    assert!(
        text.starts_with("Adding PHP extensions needs sokmo-agent 0.15.0 or later, and"),
        "{text}"
    );
    on_agent(site.server_id, "0.15.0").await?;

    for role in [TeamRole::Deployer, TeamRole::Viewer] {
        let user = User::factory().create().current_team_id(team.id).await?;
        user.teams().attach((team.id, joined!(Membership { role }))).await?;
        extend(&app, &user, &site, add(&["imagick"])).await.assert_forbidden();
    }
    let (stranger, _) = support::owner().await?;
    extend(&app, &stranger, &site, add(&["imagick"]))
        .await
        .assert_not_found();

    php_extensions::remember(site.server_id, &PhpStatus::parse(&extension_status(None)).unwrap()).await?;
    let time = "Choose a time from 5 minutes to 24 hours.";
    for (ask, says) in [
        (json!({}), "Choose an extension first."),
        (add(&["sqlsrv"]), "Sokmo does not offer one of these extensions."),
        (
            add(&["imagick\nuser = root"]),
            "Sokmo does not offer one of these extensions.",
        ),
        // Every site has it, and Octane brings the other.
        (add(&["gd"]), "Sokmo does not offer one of these extensions."),
        (add(&["swoole"]), "Sokmo does not offer one of these extensions."),
        (json!({ "remove": ["imagick"] }), "does not have imagick."),
        (add(&["xdebug"]), time),
        (add(&["ssh2"]), "has no ssh2 for PHP 8.4."),
    ] {
        let text = not_now(&app, &owner, &site, ask.clone()).await;
        assert!(text.contains(says), "{ask}: {text}");
    }
    for minutes in [4, 1441] {
        not_now(&app, &owner, &site, json!({ "add": ["xdebug"], "minutes": minutes })).await;
    }

    // What the site has, and what the others need, says no as well.
    let chosen = ChosenExtensions {
        on: on(&["memcached", "msgpack"]),
        until: None,
    };
    update!(site {
        php_extensions: laravel::db::Json(chosen)
    })
    .await?;
    let text = not_now(&app, &owner, &site, add(&["memcached"])).await;
    assert!(text.ends_with("has memcached already."), "{text}");
    let text = not_now(&app, &owner, &site, json!({ "remove": ["msgpack"] })).await;
    assert_eq!(text, "memcached needs msgpack, so it stays. Remove memcached first.");

    // A site can get one before its first deploy, which can need it.
    app.travel(1.minute());
    update!(site {
        current_release_id: None::<u64>
    })
    .await?;
    extend(&app, &owner, &site, add(&["imagick"])).await.assert_redirect();
    assert_eq!(SitePhpChange::query().count().await?, 1);
    Ok(())
}

#[laravel::test]
async fn a_site_gets_the_extension_and_every_other_change_keeps_it(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    let page = format!("/sites/{}/php", site.public_id);
    assert!(site.chosen_extensions().on.is_empty());

    // Memcached needs msgpack, and nobody has to know that.
    extend(&app, &owner, &site, json!({ "add": ["memcached"] }))
        .await
        .assert_redirect();
    queue.assert_pushed::<app::jobs::ChangeSitePhp>();
    app.get(&page)
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("php.change.settings", false)
        .equals("php.change.extensions.added", json!(["memcached", "msgpack"]))
        .equals("php.change.extensions.removed", json!([]));

    // Two at once: the second one waits for nobody, it is refused.
    for text in [
        not_now(&app, &owner, &site, json!({ "add": ["gmp"] })).await,
        no(&app, &owner, &site, json!({ "memory": 256 })).await,
        reason(&app, &owner, &site, "8.5").await,
    ] {
        assert!(text.contains("another change of this site is running"), "{text}");
    }

    let (change, work) = start(extensions(None)).await?;
    let wanted = on(&["memcached", "msgpack"]);
    let JobWork::ChangePhp {
        version,
        settings,
        extensions: got,
        ..
    } = work
    else {
        panic!("another job")
    };
    assert_eq!((version, settings), (PhpVersion::V8_4, None));
    assert_eq!(
        got,
        Some(ExtensionChoice {
            on: wanted,
            minutes: None,
            again: PhpExtensions::none(),
        })
    );
    // The site has it when the server says so.
    assert!(Site::find_or_fail(site.id).await?.php_extensions.is_none());

    let runner = FakeRunner::new();
    runner.on_key("job.status", job("change_php", "running", "installing", json!({})));
    let (change, _) = step(&change, &runner).await?;
    assert_eq!(
        change.log.last().unwrap().text,
        "Installing memcached and msgpack for PHP 8.4, unless the server has it"
    );
    let change = finish(&change).await?;
    assert_eq!(change.state, PhpChangeState::Done);
    let now = Site::find_or_fail(site.id).await?;
    assert_eq!(now.chosen_extensions().on, wanted);
    // The agent has them from the job, and a setup must not name them.
    assert!(now.target()?.php_extensions.is_empty());
    assert_eq!(now.target()?.php, Some(PhpVersion::V8_4));
    app.get("/audit")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("entries.0.action", "site.php_extensions")
        .equals(
            "entries.0.meta",
            json!({ "from": "none", "to": "memcached and msgpack" }),
        );

    // Another version, and other values.
    ask(&app, &owner, &site, "8.5").await.assert_redirect();
    let (change, work) = start(extensions(Some((site.id, &["memcached", "msgpack"])))).await?;
    assert!(matches!(work, JobWork::ChangePhp { extensions: None, .. }));
    finish(&change).await?;
    app.travel(1.minute());
    choose(&app, &owner, &site, json!({ "memory": 256 }))
        .await
        .assert_redirect();
    let (change, _) = start(extensions(Some((site.id, &["memcached", "msgpack"])))).await?;
    finish(&change).await?;
    let now = Site::find_or_fail(site.id).await?;
    assert_eq!(
        (now.php(), now.chosen_php().memory),
        (Some(PhpVersion::V8_5), Some(256))
    );
    assert_eq!(now.chosen_extensions().on, wanted);

    // The last one goes, and nothing is chosen any more.
    app.travel(1.minute());
    extend(&app, &owner, &site, json!({ "remove": ["memcached", "msgpack"] }))
        .await
        .assert_redirect();
    let (change, _) = start(extensions(None)).await?;
    finish(&change).await?;
    assert!(Site::find_or_fail(site.id).await?.php_extensions.is_none());
    Ok(())
}

#[laravel::test]
async fn a_change_right_after_a_deploy_waits_for_the_server(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    let busy = || {
        let runner = support::backups::server("0.15.0");
        runner.on_key("php.status", extensions(None));
        let says = format!("Error: {}\n", JobProblem::SiteBusy);
        runner.on_key("job.start", FakeResponse::exit(1).stderr(says));
        runner.on_key("job.status", support::backups::unknown());
        runner
    };
    let waits = "to finish the last deploy of this site";

    extend(&app, &owner, &site, json!({ "add": ["imagick"] }))
        .await
        .assert_redirect();
    // Every two seconds, and it says so once.
    for _ in 0..3 {
        let (change, again) = step(&newest().await?, &busy()).await?;
        assert!(again);
        assert_eq!(
            (change.state, change.job_id, change.error),
            (PhpChangeState::Queued, None, None)
        );
        assert_eq!(change.log.iter().filter(|line| line.text.contains(waits)).count(), 1);
        app.travel(2.seconds());
    }
    let (change, work) = start(extensions(None)).await?;
    assert!(matches!(
        work,
        JobWork::ChangePhp {
            extensions: Some(_),
            ..
        }
    ));
    assert_eq!(finish(&change).await?.state, PhpChangeState::Done);
    assert_eq!(
        Site::find_or_fail(site.id).await?.chosen_extensions().on,
        on(&["imagick"])
    );

    // Not for ever.
    app.travel(1.minute());
    extend(&app, &owner, &site, json!({ "add": ["gmp"] }))
        .await
        .assert_redirect();
    assert!(step(&newest().await?, &busy()).await?.1);
    app.travel(5.minutes());
    let (change, again) = step(&newest().await?, &busy()).await?;
    assert!(!again);
    assert_eq!(change.state, PhpChangeState::Failed);
    let error = change.error.unwrap();
    assert!(
        error.starts_with("A deploy or another command of this site still runs on "),
        "{error}"
    );
    assert!(error.contains("Nothing was changed."), "{error}");
    Ok(())
}

#[laravel::test]
async fn a_deploy_that_lacked_an_extension_names_it(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let mut site = live(&team, "0.15.0").await?;
    let release = Release::find_or_fail(site.current_release_id.or_abort(500)?).await?;
    let deployment = Deployment::factory()
        .recycle(&team)
        .recycle(&site)
        .recycle(&release)
        .create()
        .status(DeploymentStatus::Failed)
        .await?;
    create!(DeploymentStep {
        deployment_id: deployment.id,
        position: 2i16,
        key: "link",
        label: "Link",
        command: "",
        status: StepStatus::Failed,
        output: "`ln -s` failed with exit status 1: This release needs PHP extensions that PHP 8.4.29 on this \
                 server does not have: zend-acme, imagick.",
    })
    .await?;
    let shown = async || {
        let page = app
            .get(format!("/deployments/{}", deployment.public_id))
            .acting_as(&owner)
            .await;
        page.assert_ok().assert_inertia().page().props["cause"]["extensions"].clone()
    };
    let acme = json!({ "id": null, "name": "zend-acme", "on": false });
    let imagick = |on: bool| json!({ "id": "imagick", "name": "imagick", "on": on });
    assert_eq!(shown().await, json!([acme, imagick(false)]));
    let chosen = ChosenExtensions {
        on: on(&["imagick"]),
        until: None,
    };
    update!(site {
        php_extensions: laravel::db::Json(chosen)
    })
    .await?;
    assert_eq!(shown().await, json!([acme, imagick(true)]));
    Ok(())
}

#[laravel::test]
async fn an_extension_that_a_package_needs_stays(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut site = live(&team, "0.15.0").await?;
    let chosen = ChosenExtensions {
        on: on(&["gmp", "imagick", "soap"]),
        until: None,
    };
    update!(site {
        php_extensions: laravel::db::Json(chosen)
    })
    .await?;
    asks(
        &site,
        json!([
            { "name": "gmp", "by": ["web-token/jwt-library"], "more": 0 },
            { "name": "imagick", "by": ["composer.json"], "more": 0 },
        ]),
    )
    .await?;
    for (id, says) in [
        ("gmp", "web-token/jwt-library needs gmp, so it stays."),
        ("imagick", "composer.json needs imagick, so it stays."),
    ] {
        assert_eq!(not_now(&app, &owner, &site, json!({ "remove": [id] })).await, says);
    }

    // PHP does not load imagick, so the app runs without it already. It can go, and be added again.
    let status = extension_status(Some((site.id, &["gmp", "imagick", "soap"])));
    let status = status.replace(r#""failing":[]"#, r#""failing":["imagick"]"#);
    let report = PhpStatus::parse(&status).unwrap();
    php_extensions::remember(site.server_id, &report).await?;
    assert_eq!(
        not_now(&app, &owner, &site, json!({ "remove": ["gmp"] })).await,
        "web-token/jwt-library needs gmp, so it stays."
    );
    app.travel(1.minute());
    extend(&app, &owner, &site, json!({ "remove": ["imagick", "soap"] }))
        .await
        .assert_redirect();
    Ok(())
}

#[laravel::test]
async fn the_panel_follows_what_the_server_has(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    let has = async || {
        let site = Site::find_or_fail(site.id).await;
        site.map(|site| site.chosen_extensions().on)
    };
    let upkeep = async |on: Option<&[&str]>| {
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.15.0 protocol 1 configured"),
        );
        runner.on_key("php.usage", FakeResponse::ok().stdout("[]"));
        runner.on_key("php.status", extensions(on.map(|on| (site.id, on))));
        app.travel(61.minutes());
        let server_id = site.server_id;
        app.job(ServerUpkeep { server_id }).await.assert_succeeded();
    };
    // The end of a change got lost, and the server had finished it.
    upkeep(Some(&["gmp", "soap"])).await;
    assert_eq!(has().await?, on(&["gmp", "soap"]));

    // While a change runs, its own answer counts.
    app.travel(1.minute());
    extend(&app, &owner, &site, json!({ "add": ["imagick"] }))
        .await
        .assert_redirect();
    upkeep(None).await;
    assert_eq!(has().await?, on(&["gmp", "soap"]));
    let (change, _) = start(extensions(Some((site.id, &["gmp", "soap"])))).await?;
    finish(&change).await?;
    assert_eq!(has().await?, on(&["gmp", "imagick", "soap"]));

    // A server that does not have the site says nothing. One that was set up again has it, with none.
    upkeep(None).await;
    assert_eq!(has().await?, on(&["gmp", "imagick", "soap"]));
    upkeep(Some(&[])).await;
    assert!(Site::find_or_fail(site.id).await?.php_extensions.is_none());
    Ok(())
}

/// What the server says in a regular look, five minutes after the last one.
pub(super) async fn look(app: &Application, site: &Site, versions: Value, settings: Value) {
    app.travel(5.minutes());
    let runner = support::FakeRemote::new().install(app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.15.0 protocol 1 configured"),
    );
    runner.on_key("php.usage", FakeResponse::ok().stdout("[]"));
    let versions: Vec<_> = versions
        .as_object()
        .unwrap()
        .iter()
        .map(|(version, sites)| {
            json!({ "version": version, "release": format!("{version}.14"), "ready": true, "sites": sites, "in_use": true })
        })
        .collect();
    let status = json!({ "versions": versions, "terminal": null, "suggested": null, "settings": settings });
    runner.on_key("php.status", FakeResponse::ok().stdout(status.to_string()));
    runner.on_key("job.status", support::backups::unknown());
    let server_id = site.server_id;
    app.job(ServerUpkeep { server_id }).await.assert_succeeded();
}

/// The same with a whole answer, and with what the server says about the job of a change.
async fn look_with(app: &Application, site: &Site, status: String, job: FakeResponse) -> Vec<String> {
    app.travel(5.minutes());
    let runner = support::FakeRemote::new().install(app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.15.0 protocol 1 configured"),
    );
    runner.on_key("php.usage", FakeResponse::ok().stdout("[]"));
    runner.on_key("php.status", FakeResponse::ok().stdout(status));
    runner.on_key("job.status", job);
    let server_id = site.server_id;
    app.job(ServerUpkeep { server_id }).await.assert_succeeded();
    runner.keys()
}

/// Sends the newest change to a server that takes it and then does not answer for hours.
async fn lost(app: &Application) -> laravel::Result<SitePhpChange> {
    let runner = support::backups::server("0.15.0");
    runner.on_key("job.start", job("change_php", "running", "starting", json!({})));
    let (change, _) = step(&newest().await?, &runner).await?;
    let ask = async || {
        let silent = support::FakeRemote::new().refusing("Connection timed out");
        Box::pin(php_versions::advance(&silent, change.id)).await?;
        newest().await
    };
    // The panel was off for longer than two hours. One question without an answer says little.
    app.travel(3.hours());
    let waits = ask().await?;
    assert_eq!(waits.state, PhpChangeState::Running);
    assert!(
        waits
            .error
            .unwrap()
            .contains("The work goes on there, and Sokmo keeps asking.")
    );
    app.travel(119.minutes());
    assert_eq!(ask().await?.state, PhpChangeState::Running);
    app.travel(1.minute());
    let over = ask().await?;
    assert_eq!(over.state, PhpChangeState::Failed);
    let error = over.error.as_deref().unwrap();
    assert!(error.contains("for two hours") && error.ends_with("It looks again when the server answers."));
    Ok(over)
}

#[laravel::test]
async fn a_change_that_the_server_finished_during_an_outage_is_found_later(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    let id = site.id;
    look(&app, &site, json!({ "8.4": [id] }), json!([])).await;
    let now = async || Site::find_or_fail(id).await;

    ask(&app, &owner, &site, "8.5").await.assert_redirect();
    lost(&app).await?;
    // In the middle of a change, the server can name both.
    look(&app, &site, json!({ "8.4": [id], "8.5": [id] }), json!([])).await;
    assert_eq!(now().await?.php(), Some(PhpVersion::V8_4));
    look(&app, &site, json!({ "8.4": [], "8.5": [id] }), json!([])).await;
    app.travel(61.minutes());
    look(&app, &site, json!({ "8.4": [], "8.5": [id] }), json!([])).await;
    assert_eq!(now().await?.php(), Some(PhpVersion::V8_5));
    assert_eq!(newest().await?.state, PhpChangeState::Done);
    app.get("/audit")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("entries.0.action", "site.php")
        .equals("entries.0.result", "succeeded")
        .equals("entries.0.meta.from", "8.4")
        .equals("entries.0.meta.to", "8.5")
        .equals(
            "entries.0.meta.reason",
            "The server had it already, and Sokmo had not heard of it.",
        );
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("php.version", "8.5")
        .missing("php.change");

    // The way back is open, and while a change runs its own answer counts.
    ask(&app, &owner, &site, "8.4").await.assert_redirect();
    app.travel(61.minutes());
    look(&app, &site, json!({ "8.6": [id] }), json!([])).await;
    assert_eq!(now().await?.php(), Some(PhpVersion::V8_5));
    Ok(())
}

#[laravel::test]
async fn values_that_the_server_got_during_an_outage_are_found_later(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    let on = json!({ "8.4": [site.id] });
    look(&app, &site, on.clone(), json!([])).await;
    choose(&app, &owner, &site, json!({ "memory": 256 }))
        .await
        .assert_redirect();
    lost(&app).await?;
    // One look is enough, although the last one was not an hour ago.
    let has = json!([{ "site": site.id, "settings": { "memory": 256 } }]);
    look(&app, &site, on.clone(), has).await;
    assert_eq!(Site::find_or_fail(site.id).await?.chosen_php().memory, Some(256));
    assert_eq!(newest().await?.state, PhpChangeState::Done);
    app.get("/audit")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("entries.0.action", "site.php_settings")
        .equals(
            "entries.0.meta.changed",
            json!(["memory for one request from 128 MB to 256 MB"]),
        );

    // Values that this Sokmo cannot read are not the standard ones.
    app.travel(61.minutes());
    let newer = json!([{ "site": site.id, "settings": { "memory": "all" } }]);
    look(&app, &site, on.clone(), newer).await;
    assert_eq!(Site::find_or_fail(site.id).await?.chosen_php().memory, Some(256));
    app.travel(61.minutes());
    look(&app, &site, on, json!([])).await;
    assert!(Site::find_or_fail(site.id).await?.php_settings.is_none());
    Ok(())
}

#[laravel::test]
async fn a_worker_lets_go_of_a_server_that_does_not_answer(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    let silent = support::FakeRemote::new().refusing("Connection timed out");
    let connections = silent.connections.clone();
    silent.install(&app);
    let looks = async |change_id| {
        app.job(ChangeSitePhp { change_id }).await.assert_succeeded();
        connections.swap(0, std::sync::atomic::Ordering::Relaxed)
    };
    let name = Server::find_or_fail(site.server_id).await?.name;
    let note = format!("Sokmo cannot reach {name} right now. The work goes on there, and Sokmo keeps asking.");

    ask(&app, &owner, &site, "8.5").await.assert_redirect();
    let runner = support::backups::server("0.15.0");
    runner.on_key("job.start", job("change_php", "running", "starting", json!({})));
    let (sent, _) = step(&newest().await?, &runner).await?;
    assert_eq!(looks(sent.id).await, 2);
    let mut change = newest().await?;
    assert_eq!(change.state, PhpChangeState::Running);
    assert_eq!(change.error.as_ref(), Some(&note));

    // The same for the removal of the version that a failed try left.
    update!(change {
        state: PhpChangeState::Failed,
        leftover: Some(PhpLeftover::Removing),
        removal_job_id: Some(laravel::str::uuid7()),
        removal_sent_at: Some(laravel::now().timestamp()),
    })
    .await?;
    assert_eq!(looks(change.id).await, 2);
    let change = newest().await?;
    assert_eq!(change.leftover, Some(PhpLeftover::Removing));
    assert_eq!(change.removal_error, Some(note));
    Ok(())
}

#[laravel::test]
async fn an_answer_of_a_newer_agent_does_not_end_a_change(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    let newer = support::backups::from_the_future;
    ask(&app, &owner, &site, "8.5").await.assert_redirect();
    let runner = support::backups::server("0.15.0");
    runner.on_key("job.start", newer());
    runner.on_key("job.status", support::backups::unknown());
    let (sent, again) = step(&newest().await?, &runner).await?;
    assert!(again && sent.state == PhpChangeState::Running);

    let runner = support::backups::server("0.15.0");
    runner.on_key("job.status", newer());
    for hours in [0, 3, 3] {
        app.travel(hours.hours());
        let (change, again) = step(&sent, &runner).await?;
        assert!(again && change.state == PhpChangeState::Running);
        let note = change.error.unwrap();
        assert!(
            note.contains("is newer than this Sokmo") && note.contains("Update Sokmo"),
            "{note}"
        );
    }
    // The silence of a server counts from its own beginning.
    app.travel(3.hours());
    let silent = support::FakeRemote::new().refusing("Connection timed out");
    Box::pin(php_versions::advance(&silent, sent.id)).await?;
    let mut change = newest().await?;
    assert_eq!(change.state, PhpChangeState::Running);
    assert!(change.error.as_ref().unwrap().contains("cannot reach"));

    // The same for the removal of the version that a failed try left.
    update!(change {
        state: PhpChangeState::Failed,
        error: None::<String>,
        leftover: Some(PhpLeftover::Removing),
        removal_job_id: Some(laravel::str::uuid7()),
        removal_sent_at: Some(laravel::now().timestamp()),
    })
    .await?;
    for hours in [0, 3, 3] {
        app.travel(hours.hours());
        let (change, again) = step(&change, &runner).await?;
        assert!(again && change.leftover == Some(PhpLeftover::Removing));
        assert!(change.removal_error.unwrap().contains("is newer than this Sokmo"));
    }
    Ok(())
}

/// The server writes a job down only after its preparations, so it does not know the one that it just queued.
#[laravel::test]
async fn a_queued_installation_has_time_to_arrive(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    for arrives in [true, false] {
        let site = new_site(&team).await?;
        let runner = support::FakeRemote::new().install(&app);
        let usual = |runner: &FakeRunner| {
            runner.on_key("agent.version", FakeResponse::ok().stdout(AGENT));
            runner.on_key("site.database.sign_in", FakeResponse::ok().stdout("1"));
        };
        runner.on_key("php.status", versions(&["8.5"], None));
        runner.on_key("job.start", support::backups::from_the_future());
        runner.on_key("job.status", support::backups::unknown());
        usual(&runner);
        let setup = Box::pin(app.job(SetUpSite { site_id: site.id }).into_future());
        let later = async {
            while !runner.keys().contains(&"job.status".to_owned()) {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            if arrives {
                runner.forget_answers();
                runner.on_key("job.status", job("install_php", "succeeded", "installing", json!({})));
                runner.on_key("php.status", versions(&["8.4", "8.5"], None));
                usual(&runner);
            } else {
                app.travel(4.minutes());
            }
        };
        let (done, ()) = tokio::join!(setup, later);
        done.assert_succeeded();
        let site = Site::find_or_fail(site.id).await?;
        let error = site.setup_error.unwrap_or_default();
        if arrives {
            assert_eq!(site.setup_status, SetupStatus::Ok, "{error}");
        } else {
            assert!(error.contains("The server did not accept the job"), "{error}");
        }
        assert_eq!(runner.keys().iter().filter(|key| *key == "job.start").count(), 1);
    }
    Ok(())
}

#[laravel::test]
async fn an_answer_of_a_newer_agent_does_not_end_the_setup_of_a_site(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let site = new_site(&team).await?;
    let runner = support::FakeRemote::new().install(&app);
    let usual = |runner: &FakeRunner| {
        runner.on_key("agent.version", FakeResponse::ok().stdout(AGENT));
        runner.on_key("site.database.sign_in", FakeResponse::ok().stdout("1"));
    };
    runner.on_key("php.status", versions(&["8.5"], None));
    runner.on_key("job.start", support::backups::from_the_future());
    runner.on_key("job.status", support::backups::from_the_future());
    usual(&runner);
    let setup = Box::pin(app.job(SetUpSite { site_id: site.id }).into_future());
    let later = async {
        while !runner.keys().contains(&"job.status".to_owned()) {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let lines = php_versions::install_output(&Site::find_or_fail(site.id).await?).await;
        runner.forget_answers();
        runner.on_key("job.status", job("install_php", "succeeded", "installing", json!({})));
        runner.on_key("php.status", versions(&["8.4", "8.5"], None));
        usual(&runner);
        Ok::<_, laravel::Error>(lines)
    };
    let (done, lines) = tokio::join!(setup, async {
        tokio::time::timeout(std::time::Duration::from_secs(20), later).await
    });
    done.assert_succeeded();
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    let lines = lines.expect("the server was not asked again")?;
    assert!(lines.last().unwrap().text.contains("is newer than this Sokmo"));
    Ok(())
}

#[laravel::test]
async fn a_change_that_the_site_has_already_is_done(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.14.0").await?;
    for (has, state) in [("8.4", PhpChangeState::Failed), ("8.5", PhpChangeState::Done)] {
        app.travel(1.minute());
        ask(&app, &owner, &site, "8.5").await.assert_redirect();
        let runner = support::backups::server("0.14.0");
        runner.on_key("php.status", versions(&["8.4", "8.5"], Some((site.id, has))));
        let refusal = "Error: This site already runs PHP 8.5 with these settings";
        runner.on_key("job.start", FakeResponse::exit(1).stderr(refusal));
        runner.on_key("job.status", support::backups::unknown());
        let (change, _) = step(&newest().await?, &runner).await?;
        assert_eq!(change.state, state, "{:?}", change.error);
        assert_eq!(Site::find_or_fail(site.id).await?.php_version.as_deref(), Some(has));
    }
    Ok(())
}

#[laravel::test]
async fn a_refused_change_is_only_done_when_the_server_has_the_site(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut site = live(&team, "0.15.0").await?;
    let id = site.id;
    let chosen = PhpSettings {
        memory: Some(256),
        ..PhpSettings::default()
    };
    update!(site {
        php_settings: Json(chosen)
    })
    .await?;
    has(&mut site, &["gmp"], None).await?;
    let answer = |sites: Value, settings: Value, extensions: Value| {
        let status = json!({
            "versions": [{ "version": "8.4", "release": "8.4.14", "ready": true, "sites": sites, "in_use": false }],
            "terminal": null, "suggested": null, "settings": settings, "site_extensions": extensions,
        });
        FakeResponse::ok().stdout(status.to_string())
    };
    let refused = async |status: FakeResponse| {
        let runner = support::backups::server("0.15.0");
        runner.on_key("php.status", status);
        let refusal = "Error: This server has no such site";
        runner.on_key("job.start", FakeResponse::exit(1).stderr(refusal));
        runner.on_key("job.status", support::backups::unknown());
        laravel::Result::<PhpChangeState>::Ok(step(&newest().await?, &runner).await?.0.state)
    };
    // The server does not have the site, or this Sokmo cannot read what it says about one.
    let newer = json!([{ "site": id, "settings": { "memory": "all" } }]);
    for status in [
        answer(json!([]), json!([]), json!([])),
        answer(json!([id]), newer, json!([])),
    ] {
        app.travel(1.minute());
        choose(&app, &owner, &site, json!({})).await.assert_redirect();
        assert_eq!(refused(status).await?, PhpChangeState::Failed);
        assert_eq!(Site::find_or_fail(id).await?.chosen_php(), chosen);
    }
    let newer = json!([{ "site": id, "on": ["from-the-future"] }]);
    for status in [
        answer(json!([]), json!([]), json!([])),
        answer(json!([id]), json!([]), newer),
    ] {
        app.travel(1.minute());
        extend(&app, &owner, &site, json!({ "remove": ["gmp"] }))
            .await
            .assert_redirect();
        assert_eq!(refused(status).await?, PhpChangeState::Failed);
        assert_eq!(Site::find_or_fail(id).await?.chosen_extensions().on, on(&["gmp"]));
    }
    // It has the site, with the defaults.
    app.travel(1.minute());
    choose(&app, &owner, &site, json!({})).await.assert_redirect();
    let status = answer(json!([id]), json!([]), json!([]));
    assert_eq!(refused(status).await?, PhpChangeState::Done);
    assert!(Site::find_or_fail(id).await?.php_settings.is_none());
    Ok(())
}

#[laravel::test]
async fn what_sokmo_cannot_read_about_one_site_says_nothing_about_another(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let mut site = live(&team, "0.15.0").await?;
    has(&mut site, &["gmp"], None).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let mut other = Site::factory().recycle(&team).recycle(&server).create().await?;
    update!(other {
        runtime: Runtime::Php,
        php_version: "8.4",
        setup_status: SetupStatus::Ok,
    })
    .await?;
    let mut status = json!({
        "versions": [{ "version": "8.5", "release": "8.5.1", "ready": true, "sites": [site.id, other.id], "in_use": true }],
        "terminal": null, "suggested": null,
        "settings": [{ "site": other.id, "settings": { "memory": "all" } }],
        "site_extensions": [{ "site": site.id, "on": ["gmp", "from-the-future"] }],
    });
    look_with(&app, &site, status.to_string(), support::backups::unknown()).await;
    for id in [site.id, other.id] {
        assert_eq!(Site::find_or_fail(id).await?.php(), Some(PhpVersion::V8_5));
    }
    // Its extensions are not gone, only not readable here.
    assert_eq!(Site::find_or_fail(site.id).await?.chosen_extensions().on, on(&["gmp"]));

    // A third site went back to the defaults. Nobody can tell while an entry does not even name its site.
    let mut plain = Site::factory().recycle(&team).recycle(&server).create().await?;
    update!(plain {
        runtime: Runtime::Php,
        php_version: "8.5",
        php_settings: Json(PhpSettings {
            memory: Some(256),
            ..PhpSettings::default()
        }),
        setup_status: SetupStatus::Ok,
    })
    .await?;
    has(&mut plain, &["gmp"], None).await?;
    status["versions"][0]["sites"] = json!([site.id, other.id, plain.id]);
    let mut nameless = status.clone();
    nameless["settings"][0]["site"] = json!("shop");
    nameless["site_extensions"][0]["site"] = json!("shop");
    for (status, keeps) in [(nameless, true), (status, false)] {
        app.travel(1.hour());
        look_with(&app, &site, status.to_string(), support::backups::unknown()).await;
        let plain = Site::find_or_fail(plain.id).await?;
        assert_eq!(
            (plain.php_settings.is_some(), plain.php_extensions.is_some()),
            (keeps, keeps)
        );
        assert_eq!(Site::find_or_fail(site.id).await?.chosen_extensions().on, on(&["gmp"]));
    }
    Ok(())
}

#[laravel::test]
async fn work_on_another_site_does_not_put_off_the_look_at_a_lost_change(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    let id = site.id;
    look(&app, &site, json!({ "8.4": [id] }), json!([])).await;
    ask(&app, &owner, &site, "8.5").await.assert_redirect();
    lost(&app).await?;

    let server = Server::find_or_fail(site.server_id).await?;
    let mut other = Site::factory().recycle(&team).recycle(&server).create().await?;
    update!(other {
        runtime: Runtime::Php,
        php_version: "8.4",
        setup_status: SetupStatus::Ok,
    })
    .await?;
    app.travel(1.minute());
    knows(&other, &extension_status(Some((other.id, &[])))).await?;
    look(&app, &site, json!({ "8.4": [other.id], "8.5": [id] }), json!([])).await;
    assert_eq!(Site::find_or_fail(id).await?.php(), Some(PhpVersion::V8_5));
    Ok(())
}

#[laravel::test]
async fn a_change_that_is_found_later_has_the_time_when_the_server_did_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    let on = json!([{ "version": "8.4", "release": "8.4.14", "ready": true, "sites": [site.id], "in_use": true }]);
    for (memory, job, seconds) in [
        (256, job("change_php", "succeeded", "changing", json!({})), 8),
        // The server keeps a job for some days. Without it, the time when it was sent is close enough.
        (512, support::backups::unknown(), 0),
    ] {
        choose(&app, &owner, &site, json!({ "memory": memory }))
            .await
            .assert_redirect();
        lost(&app).await?;
        let status = json!({
            "versions": on, "terminal": null, "suggested": null,
            "settings": [{ "site": site.id, "settings": { "memory": memory } }],
        });
        look_with(&app, &site, status.to_string(), job).await;
        let change = newest().await?;
        assert_eq!(change.state, PhpChangeState::Done);
        assert_eq!(
            change.finished_at,
            change.sent_at.map(|sent| sent.plus(seconds.seconds()))
        );

        // A request ran into the new limit while the panel heard nothing.
        let hit = json!({ "out_of_memory": { "count": 3, "last": 10_000_000 - 4 * 3600 } });
        upkeep(&app, site.server_id, "0.15.0", json!([used(site.id, hit)])).await;
        assert_eq!(limit(&app, &owner, &site, "").await["of"], json!("memory"));
    }
    Ok(())
}

/// The site is right at once. The end of the change waits for the job, or until the server does not know it.
#[laravel::test]
async fn a_change_waits_for_its_job_and_the_site_does_not(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    let status = |version: &str, memory: u16| {
        let on =
            json!([{ "version": version, "release": "8.4.14", "ready": true, "sites": [site.id], "in_use": true }]);
        let settings = json!([{ "site": site.id, "settings": { "memory": memory } }]);
        json!({ "versions": on, "terminal": null, "suggested": null, "settings": settings }).to_string()
    };
    let succeeded = || job("change_php", "succeeded", "changing", json!({}));
    for (version, memory, job, seconds) in [
        ("8.4", 256, succeeded(), 8),
        ("8.4", 512, support::backups::unknown(), 0),
        ("8.5", 512, succeeded(), 8),
        ("8.6", 512, support::backups::unknown(), 0),
    ] {
        let before = Site::find_or_fail(site.id).await?;
        let asked = if before.php_version.as_deref() == Some(version) {
            choose(&app, &owner, &site, json!({ "memory": memory })).await
        } else {
            ask(&app, &owner, &site, version).await
        };
        asked.assert_redirect();
        lost(&app).await?;
        for silent in [
            FakeResponse::exit(255),
            self::job("change_php", "running", "changing", json!({})),
            // A word of a newer agent.
            self::job("change_php", "resting", "changing", json!({ "finished_at": null })),
        ] {
            look_with(&app, &site, status(version, memory), silent).await;
            let now = Site::find_or_fail(site.id).await?;
            assert_eq!(now.php_version.as_deref(), Some(version));
            assert_eq!(now.chosen_php().memory, Some(memory));
            assert_eq!(newest().await?.state, PhpChangeState::Failed, "{version} {memory}");
        }
        look_with(&app, &site, status(version, memory), job).await;
        let change = newest().await?;
        assert_eq!(change.state, PhpChangeState::Done, "{version} {memory}");
        assert_eq!(
            change.finished_at,
            change.sent_at.map(|sent| sent.plus(seconds.seconds()))
        );
    }
    Ok(())
}

/// The same for extensions that came, and for one that only lasts longer.
#[laravel::test]
async fn extensions_wait_for_their_job_and_the_site_does_not(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut site = live(&team, "0.15.0").await?;
    let soon = laravel::now().plus(20.hours()).timestamp();
    has(&mut site, &["imagick", "xdebug"], Some(soon)).await?;
    knows(&site, &extension_status(Some((site.id, &["imagick", "xdebug"])))).await?;
    extend(&app, &owner, &site, json!({ "minutes": 1440 }))
        .await
        .assert_redirect();
    let until = lost(&app).await?.sent_at.unwrap().plus(24.hours());
    let mut status: Value = serde_json::from_str(&extension_status(Some((site.id, &["imagick", "xdebug"])))).unwrap();
    status["site_extensions"][0]["until"] = json!(until.as_second());
    for (job, ends) in [
        (FakeResponse::exit(255), PhpChangeState::Failed),
        (support::backups::unknown(), PhpChangeState::Done),
    ] {
        look_with(&app, &site, status.to_string(), job).await;
        let now = Site::find_or_fail(site.id).await?.chosen_extensions();
        assert_eq!(now.until.map(|until| until.as_second()), Some(until.as_second()));
        assert_eq!(newest().await?.state, ends);
    }

    // Nothing changed for a retry, so a server that forgot the job does not make it a success.
    let mut site = Site::find_or_fail(site.id).await?;
    has(&mut site, &["imagick"], None).await?;
    knows(&site, &broken(&site, &["imagick"], &["imagick"])).await?;
    app.travel(1.minute());
    extend(&app, &owner, &site, json!({ "again": ["imagick"] }))
        .await
        .assert_redirect();
    lost(&app).await?;
    for job in [FakeResponse::exit(255), support::backups::unknown()] {
        look_with(&app, &site, extension_status(Some((site.id, &["imagick"]))), job).await;
        assert_eq!(newest().await?.state, PhpChangeState::Failed);
    }
    Ok(())
}

#[laravel::test]
async fn a_damaged_job_does_not_hide_the_end_of_another(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let shop = live(&team, "0.15.0").await?;
    let mut blog = live(&team, "0.15.0").await?;
    update!(blog {
        server_id: shop.server_id
    })
    .await?;
    let on =
        json!([{ "version": "8.4", "release": "8.4.14", "ready": true, "sites": [shop.id, blog.id], "in_use": true }]);
    // The order of the two is the same, so each of them is the damaged one once.
    for (memory, damaged) in [(256, 0), (512, 1)] {
        let mut changes = Vec::new();
        for site in [&shop, &blog] {
            choose(&app, &owner, site, json!({ "memory": memory }))
                .await
                .assert_redirect();
            changes.push(lost(&app).await?);
        }
        let settings: Vec<_> = [&shop, &blog]
            .map(|site| json!({ "site": site.id, "settings": { "memory": memory } }))
            .into();
        let status = json!({ "versions": on, "terminal": null, "suggested": null, "settings": settings }).to_string();
        // Without a connection there is no use in asking about the next one.
        let asked = look_with(&app, &shop, status.clone(), FakeResponse::exit(255)).await;
        assert_eq!(asked.iter().filter(|key| *key == "job.status").count(), 1);

        app.travel(5.minutes());
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.15.0 protocol 1 configured"),
        );
        runner.on_key("php.usage", FakeResponse::ok().stdout("[]"));
        runner.on_key("php.status", FakeResponse::ok().stdout(status));
        let bad = changes[damaged].job_id.unwrap().to_string();
        runner.on(
            move |command| command.key == "job.status" && command.script.contains(&bad),
            FakeResponse::exit(1).stderr("Error: Damaged job status"),
        );
        runner.on_key("job.status", job("change_php", "succeeded", "changing", json!({})));
        let server_id = shop.server_id;
        app.job(ServerUpkeep { server_id }).await.assert_succeeded();
        for (at, change) in changes.iter().enumerate() {
            let state = SitePhpChange::find_or_fail(change.id).await?.state;
            let ends = if at == damaged {
                PhpChangeState::Failed
            } else {
                PhpChangeState::Done
            };
            assert_eq!(state, ends, "{memory} {at}");
        }
    }
    Ok(())
}

/// The next change began before the job of the first one had an answer.
#[laravel::test]
async fn a_job_that_worked_settles_its_own_change_only(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    let on = json!([{ "version": "8.4", "release": "8.4.14", "ready": true, "sites": [site.id], "in_use": true }]);
    let settings = json!([{ "site": site.id, "settings": { "memory": 256 } }]);
    let status = json!({ "versions": on, "terminal": null, "suggested": null, "settings": settings }).to_string();
    choose(&app, &owner, &site, json!({ "memory": 256 }))
        .await
        .assert_redirect();
    let first = lost(&app).await?;
    look_with(&app, &site, status.clone(), FakeResponse::exit(255)).await;
    choose(&app, &owner, &site, json!({ "memory": 512 }))
        .await
        .assert_redirect();
    let second = newest().await?;

    look_with(
        &app,
        &site,
        status,
        job("change_php", "succeeded", "changing", json!({})),
    )
    .await;
    let first = SitePhpChange::find_or_fail(first.id).await?;
    assert_eq!(first.state, PhpChangeState::Done);
    assert_eq!(first.finished_at, first.sent_at.map(|sent| sent.plus(8.seconds())));
    let now = newest().await?;
    assert_eq!((now.id, now.state), (second.id, PhpChangeState::Queued));
    assert_eq!(Site::find_or_fail(site.id).await?.chosen_php().memory, Some(256));
    Ok(())
}

#[laravel::test]
async fn an_extension_that_ended_by_itself_is_no_failure(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    let without = extension_status(Some((site.id, &[])));
    for seen in [true, false] {
        knows(&site, &without).await?;
        app.travel(1.minute());
        extend(&app, &owner, &site, json!({ "add": ["xdebug"], "minutes": 1440 }))
            .await
            .assert_redirect();
        let until = lost(&app).await?.sent_at.unwrap().plus(24.hours());
        if seen {
            let mut status: Value = serde_json::from_str(&extension_status(Some((site.id, &["xdebug"])))).unwrap();
            status["site_extensions"][0]["until"] = json!(until.as_second());
            look_with(&app, &site, status.to_string(), FakeResponse::exit(255)).await;
            assert_eq!(
                Site::find_or_fail(site.id).await?.chosen_extensions().on,
                on(&["xdebug"])
            );
        }
        app.travel(20.hours());
        let answer = job("change_php", "succeeded", "changing", json!({}));
        look_with(&app, &site, without.clone(), answer).await;
        let change = newest().await?;
        assert_eq!(change.state, PhpChangeState::Done, "{seen}");
        assert_eq!(change.finished_at, change.sent_at.map(|sent| sent.plus(8.seconds())));
        assert!(Site::find_or_fail(site.id).await?.chosen_extensions().on.is_empty());
    }
    Ok(())
}

#[laravel::test]
async fn a_retry_waits_until_the_server_names_its_site_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut site = live(&team, "0.15.0").await?;
    has(&mut site, &["imagick"], None).await?;
    knows(&site, &broken(&site, &["imagick"], &["imagick"])).await?;
    app.travel(1.minute());
    extend(&app, &owner, &site, json!({ "again": ["imagick"] }))
        .await
        .assert_redirect();
    lost(&app).await?;
    let succeeded = || job("change_php", "succeeded", "changing", json!({}));
    look_with(&app, &site, extension_status(None), succeeded()).await;
    assert_eq!(newest().await?.state, PhpChangeState::Failed);
    look_with(
        &app,
        &site,
        extension_status(Some((site.id, &["imagick"]))),
        succeeded(),
    )
    .await;
    assert_eq!(newest().await?.state, PhpChangeState::Done);
    Ok(())
}

#[laravel::test]
async fn a_job_that_gave_no_end_is_asked_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut site = live(&team, "0.15.0").await?;
    has(&mut site, &["imagick"], None).await?;
    knows(&site, &broken(&site, &["imagick"], &["imagick"])).await?;
    app.travel(1.minute());
    extend(&app, &owner, &site, json!({ "again": ["imagick"] }))
        .await
        .assert_redirect();
    lost(&app).await?;
    let answer = |state: &str| job("change_php", state, "changing", json!({}));
    for (job, ends) in [
        (FakeResponse::exit(255), PhpChangeState::Failed),
        (answer("running"), PhpChangeState::Failed),
        (answer("succeeded"), PhpChangeState::Done),
    ] {
        look_with(&app, &site, extension_status(Some((site.id, &["imagick"]))), job).await;
        assert_eq!(newest().await?.state, ends);
    }
    Ok(())
}

/// Its registration is missing, so the answer says nothing about what a person chose.
#[laravel::test]
async fn a_site_that_the_server_does_not_have_keeps_its_extensions(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let mut site = live(&team, "0.15.0").await?;
    has(&mut site, &["gmp"], None).await?;
    look_with(&app, &site, extension_status(None), support::backups::unknown()).await;
    assert_eq!(Site::find_or_fail(site.id).await?.chosen_extensions().on, on(&["gmp"]));
    // It has the site, and leaves out one without extensions.
    let mut status: Value = serde_json::from_str(&extension_status(Some((site.id, &[])))).unwrap();
    status["site_extensions"] = json!([]);
    app.travel(1.hour());
    look_with(&app, &site, status.to_string(), support::backups::unknown()).await;
    assert!(Site::find_or_fail(site.id).await?.php_extensions.is_none());
    Ok(())
}

#[laravel::test]
async fn a_retry_that_the_server_finished_during_an_outage_is_no_failure(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut site = live(&team, "0.15.0").await?;
    has(&mut site, &["imagick"], None).await?;
    let works = extension_status(Some((site.id, &["imagick"])));
    let answer = |state: &str| job("change_php", state, "changing", json!({}));
    // One that really failed stays failed, also when an update of the server repairs the extension later.
    for (state, ends) in [("failed", PhpChangeState::Failed), ("succeeded", PhpChangeState::Done)] {
        knows(&site, &broken(&site, &["imagick"], &["imagick"])).await?;
        app.travel(1.minute());
        extend(&app, &owner, &site, json!({ "again": ["imagick"] }))
            .await
            .assert_redirect();
        lost(&app).await?;
        look_with(&app, &site, works.clone(), answer(state)).await;
        assert_eq!(newest().await?.state, ends);
    }
    app.get("/audit")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("entries.0.meta.again", "imagick")
        .equals("entries.0.result", "succeeded");

    // The same for a longer time.
    let soon = laravel::now().plus(20.hours()).timestamp();
    has(&mut site, &["imagick", "xdebug"], Some(soon)).await?;
    extend(&app, &owner, &site, json!({ "minutes": 1440 }))
        .await
        .assert_redirect();
    let until = lost(&app).await?.sent_at.unwrap().plus(24.hours());
    let mut status: Value = serde_json::from_str(&extension_status(Some((site.id, &["imagick", "xdebug"])))).unwrap();
    status["site_extensions"][0]["until"] = json!(until.as_second());
    look_with(&app, &site, status.to_string(), answer("succeeded")).await;
    assert_eq!(newest().await?.state, PhpChangeState::Done);
    let now = Site::find_or_fail(site.id).await?.chosen_extensions();
    assert_eq!(now.until.map(|until| until.as_second()), Some(until.as_second()));

    // Also for two minutes, which could be the clock of the server without the job.
    let before = laravel::now().plus(24.hours()).minus(2.minutes()).timestamp();
    has(&mut site, &["imagick", "xdebug"], Some(before)).await?;
    extend(&app, &owner, &site, json!({ "minutes": 1440 }))
        .await
        .assert_redirect();
    let until = lost(&app).await?.sent_at.unwrap().plus(24.hours());
    status["site_extensions"][0]["until"] = json!(until.as_second());
    look_with(&app, &site, status.to_string(), answer("succeeded")).await;
    assert_eq!(newest().await?.state, PhpChangeState::Done);
    let now = Site::find_or_fail(site.id).await?.chosen_extensions();
    assert_eq!(now.until.map(|until| until.as_second()), Some(until.as_second()));
    Ok(())
}

#[laravel::test]
async fn a_start_without_any_answer_counts_as_silence(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    ask(&app, &owner, &site, "8.5").await.assert_redirect();
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.15.0 protocol 1 configured"),
    );
    for key in ["job.start", "job.status"] {
        runner.on_key(key, FakeResponse::exit(255).stderr("Connection timed out"));
    }
    let change_id = newest().await?.id;
    app.job(ChangeSitePhp { change_id }).await.assert_succeeded();
    let asked = |key: &str| runner.keys().iter().filter(|one| *one == key).count();
    // One look to be sure, and then the worker is free.
    assert_eq!((asked("job.start"), asked("job.status")), (1, 2));
    assert_eq!(newest().await?.state, PhpChangeState::Running);

    // Nor is it an end when the server does not know the job yet, which can still be on its way.
    let other = live(&team, "0.15.0").await?;
    ask(&app, &owner, &other, "8.5").await.assert_redirect();
    let runner = support::backups::server("0.15.0");
    runner.on_key("job.start", FakeResponse::exit(255).stderr("Connection timed out"));
    runner.on_key("job.status", support::backups::unknown());
    let (change, again) = step(&newest().await?, &runner).await?;
    assert!(again && change.state == PhpChangeState::Running);
    app.travel(4.minutes());
    let (change, again) = step(&change, &runner).await?;
    assert!(!again && change.state == PhpChangeState::Failed);
    Ok(())
}

#[laravel::test]
async fn xdebug_ends_by_itself(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    extend(&app, &owner, &site, json!({ "add": ["gmp", "xdebug"], "minutes": 60 }))
        .await
        .assert_redirect();
    let (change, work) = start(extensions(None)).await?;
    let JobWork::ChangePhp { extensions: got, .. } = work else {
        panic!("another job")
    };
    assert_eq!(got.unwrap().minutes, Some(60));
    let began = change.sent_at.unwrap();
    finish(&change).await?;
    app.get("/audit")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("entries.0.meta.to", "gmp and xdebug for 1 hour");
    let now = Site::find_or_fail(site.id).await?.chosen_extensions();
    assert_eq!(now.on, on(&["gmp", "xdebug"]));
    assert_eq!(now.until.unwrap().as_second(), began.as_second() + 3600);

    // Another one does not change when it ends.
    app.travel(1.minute());
    extend(&app, &owner, &site, json!({ "add": ["soap"] }))
        .await
        .assert_redirect();
    let (change, work) = start(extensions(None)).await?;
    let JobWork::ChangePhp { extensions: got, .. } = work else {
        panic!("another job")
    };
    assert_eq!(got.unwrap().minutes, None);
    finish(&change).await?;
    let now = Site::find_or_fail(site.id).await?.chosen_extensions();
    assert_eq!(now.until.unwrap().as_second(), began.as_second() + 3600);

    // The server ended it, and no later change brings it back.
    app.travel(1.hour());
    let now = Site::find_or_fail(site.id).await?;
    assert_eq!(now.chosen_extensions().on, on(&["gmp", "soap"]));
    app.get(format!("/sites/{}/php", site.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .missing("php_extensions.until");
    Ok(())
}

#[laravel::test]
async fn a_failed_change_says_which_extension_and_keeps_the_old_ones(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut site = live(&team, "0.15.0").await?;
    let old = ChosenExtensions {
        on: on(&["gmp"]),
        until: None,
    };
    update!(site {
        php_extensions: laravel::db::Json(old)
    })
    .await?;
    for (problem, missing, words) in [
        (
            "extensions_unavailable",
            json!(["imagick"]),
            "The server cannot install imagick for PHP 8.4.",
        ),
        (
            "extensions_not_loaded",
            json!(["imagick"]),
            "In a trial, PHP started without imagick. The live site was not touched.",
        ),
        ("trial_failed", json!([]), "In a trial with the change of imagick,"),
        (
            "trial_not_started",
            json!([]),
            "The server could not start the trial. The live site was not touched.",
        ),
        (
            "php_undone",
            json!([]),
            "The site did not work after the change of imagick, so it has its old extensions again.",
        ),
        (
            "site_unhealthy",
            json!([]),
            "The site does not answer on its health page now.",
        ),
        ("missing_extensions", json!(["soap"]), "The live release needs soap,"),
    ] {
        app.travel(1.minute());
        extend(&app, &owner, &site, json!({ "add": ["imagick"] }))
            .await
            .assert_redirect();
        let (change, _) = start(extensions(Some((site.id, &["gmp"])))).await?;
        let runner = FakeRunner::new();
        runner.on_key("php.status", extensions(Some((site.id, &["gmp"]))));
        let failed = json!({ "problem": problem, "missing": missing });
        runner.on_key("job.status", job("change_php", "failed", "trying", failed));
        let (change, again) = step(&change, &runner).await?;
        assert!(!again && change.state == PhpChangeState::Failed && change.leftover.is_none());
        let error = change.error.unwrap();
        assert!(error.starts_with(words), "{problem}: {error}");
        assert_eq!(Site::find_or_fail(site.id).await?.chosen_extensions(), old);
    }
    Ok(())
}

#[laravel::test]
async fn the_server_says_which_extensions_it_has_when_the_job_was_cut_off(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    for (has, state) in [(&[][..], PhpChangeState::Failed), (&["gmp"][..], PhpChangeState::Done)] {
        app.travel(1.minute());
        extend(&app, &owner, &site, json!({ "add": ["gmp"] }))
            .await
            .assert_redirect();
        let (change, _) = start(extensions(None)).await?;
        let runner = FakeRunner::new();
        runner.on_key("php.status", extensions(Some((site.id, has))));
        let cut = json!({ "problem": "interrupted" });
        runner.on_key("job.status", job("change_php", "failed", "changing", cut));
        let (change, _) = step(&change, &runner).await?;
        assert_eq!(change.state, state, "{:?}", change.error);
        if state == PhpChangeState::Failed {
            let error = change.error.unwrap();
            assert!(error.contains("The site keeps its extensions. Try again."), "{error}");
        }
    }
    assert_eq!(Site::find_or_fail(site.id).await?.chosen_extensions().on, on(&["gmp"]));
    Ok(())
}

#[laravel::test]
async fn a_version_without_an_extension_of_the_site_cannot_start(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut site = live(&team, "0.15.0").await?;
    let chosen = ChosenExtensions {
        on: on(&["imagick"]),
        until: None,
    };
    update!(site {
        php_extensions: laravel::db::Json(chosen)
    })
    .await?;
    // Nothing is known yet, so the server decides, and says it before anything changes.
    ask(&app, &owner, &site, "8.6").await.assert_redirect();
    let runner = support::backups::server("0.15.0");
    runner.on_key("php.status", extensions(Some((site.id, &["imagick"]))));
    let (change, again) = step(&newest().await?, &runner).await?;
    assert!(!again && change.state == PhpChangeState::Failed);
    let error = change.error.unwrap();
    assert!(
        error.ends_with("has no imagick for PHP 8.6. Nothing was changed."),
        "{error}"
    );
    assert!(runner.history().iter().all(|command| command.key != "job.start"));

    // From then on the dialog knows it.
    app.travel(1.minute());
    let text = reason(&app, &owner, &site, "8.6").await;
    assert!(text.ends_with("has no imagick for PHP 8.6."), "{text}");
    let props = app
        .get(format!("/sites/{}/php", site.public_id))
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .page()
        .props
        .clone();
    let choices = props["php"]["choices"].as_array().unwrap();
    let lacks = |version: &str| {
        let choice = choices.iter().find(|choice| choice["version"] == version).unwrap();
        choice.get("lacks").cloned()
    };
    assert_eq!((lacks("8.5"), lacks("8.6")), (None, Some(json!(["imagick"]))));
    ask(&app, &owner, &site, "8.5").await.assert_redirect();
    Ok(())
}

#[laravel::test]
async fn the_page_lists_the_extensions_and_what_the_app_needs(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live(&team, "0.15.0").await?;
    let page = format!("/sites/{}/php", site.public_id);
    let shown = async || {
        let page = app.get(&page).acting_as(&owner).await;
        page.assert_ok().assert_inertia().page().props["php_extensions"].clone()
    };
    let row = |props: &Value, id: &str| {
        let list = props["list"].as_array().unwrap();
        list.iter().find(|one| one["id"] == id).unwrap().clone()
    };

    // Nothing is known, and nothing is made up.
    let props = shown().await;
    assert!(props["app"].is_null());
    assert_eq!(row(&props, "imagick")["available"], true);
    assert_eq!(
        (&row(&props, "gd")["on"], &row(&props, "gmp")["on"]),
        (&json!(true), &json!(false))
    );

    asks(
        &site,
        json!([
            { "name": "acme", "by": ["acme/bridge"], "more": 0 },
            { "name": "gd", "by": ["acme/pictures"], "more": 2 },
            { "name": "imagick", "by": ["composer.json"], "more": 0 },
        ]),
    )
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.15.0 protocol 1 configured"),
    );
    runner.on_key("php.usage", FakeResponse::ok().stdout("[]"));
    runner.on_key("php.status", extensions(None));
    let asked = || runner.keys().iter().filter(|key| *key == "php.status").count();
    let upkeep = || ServerUpkeep {
        server_id: site.server_id,
    };
    app.job(upkeep()).await.assert_succeeded();
    let once = asked();
    app.job(upkeep()).await.assert_succeeded();
    assert_eq!((once, asked()), (1, 1));
    app.travel(61.minutes());
    app.job(upkeep()).await.assert_succeeded();
    assert_eq!(asked(), 2);
    // An update can break one, so a site that has some of its own is asked about sooner.
    let mut site = Site::find_or_fail(site.id).await?;
    update!(site {
        php_extensions: Some(laravel::db::Json(ChosenExtensions {
            on: on(&["gmp"]),
            until: None
        }))
    })
    .await?;
    for (minutes, expected) in [(9, 2), (2, 3), (9, 3)] {
        app.travel(minutes.minutes());
        app.job(upkeep()).await.assert_succeeded();
        assert_eq!(asked(), expected);
    }

    let props = shown().await;
    assert_eq!(
        props["app"]["missing"],
        json!([
            { "id": null, "name": "acme", "by": "acme/bridge" },
            { "id": "imagick", "name": "imagick", "by": "composer.json" },
        ])
    );
    assert_eq!(props["app"]["live"], true);
    let gd = row(&props, "gd");
    assert_eq!(
        (&gd["needed_by"], &gd["needed_more"]),
        (&json!(["acme/pictures"]), &json!(2))
    );
    assert_eq!(row(&props, "ssh2")["available"], false);
    assert_eq!(row(&props, "imagick")["available"], true);

    // The site's other pages say it in one line, until it has it.
    let news = async || {
        let page = app.get(format!("/sites/{}", site.public_id)).acting_as(&owner).await;
        page.assert_ok().assert_inertia().page().props["app_news"]["extensions"].clone()
    };
    assert_eq!(news().await[1]["id"], "imagick");
    app.travel(1.minute());
    extend(&app, &owner, &site, json!({ "add": ["imagick"] }))
        .await
        .assert_redirect();
    let (change, _) = start(extensions(None)).await?;
    finish(&change).await?;
    assert_eq!(news().await.as_array().unwrap().len(), 1);
    Ok(())
}

/// The site has these, and PHP does not load `failing`.
fn broken(site: &Site, has: &[&str], failing: &[&str]) -> String {
    let mut status: Value = serde_json::from_str(&extension_status(Some((site.id, has)))).unwrap();
    status["site_extensions"][0]["failing"] = json!(failing);
    status.to_string()
}

async fn has(site: &mut Site, ids: &[&str], until: Option<Timestamp>) -> laravel::Result<()> {
    let chosen = ChosenExtensions { on: on(ids), until };
    update!(site {
        php_extensions: laravel::db::Json(chosen)
    })
    .await?;
    Ok(())
}

async fn knows(site: &Site, status: &str) -> laravel::Result<()> {
    php_extensions::remember(site.server_id, &PhpStatus::parse(status).unwrap()).await
}

#[laravel::test]
async fn an_extension_that_php_does_not_load_is_tried_again_with_one_press(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut site = live(&team, "0.15.0").await?;
    has(&mut site, &["gmp", "imagick"], None).await?;
    asks(
        &site,
        json!([{ "name": "imagick", "by": ["composer.json"], "more": 0 }, { "name": "gmp", "by": [], "more": 0 }]),
    )
    .await?;
    knows(&site, &extension_status(Some((site.id, &["gmp", "imagick"])))).await?;
    let page = async |tab: &str| {
        let page = app
            .get(format!("/sites/{}{tab}", site.public_id))
            .acting_as(&owner)
            .await;
        page.assert_ok().assert_inertia().page().props.clone()
    };
    assert!(page("").await["app_news"].is_null(), "PHP loads all of them");

    let again = |ids: &[&str]| json!({ "again": ids });
    for (ask, says) in [
        (again(&["imagick"]), "PHP loads imagick on "),
        (again(&["soap"]), "does not have soap."),
        (again(&["redis"]), "Sokmo does not offer one of these extensions."),
        (
            json!({ "again": ["imagick"], "add": ["soap"] }),
            "Try an extension again first, and change the others after that.",
        ),
        (
            json!({ "again": ["imagick"], "minutes": 60 }),
            "Try an extension again first, and change the others after that.",
        ),
    ] {
        let text = not_now(&app, &owner, &site, ask.clone()).await;
        assert!(text.contains(says), "{ask}: {text}");
    }

    // The page of the site names it, and nobody has to look for it.
    knows(&site, &broken(&site, &["gmp", "imagick"], &["imagick"])).await?;
    let news = page("").await["app_news"].clone();
    assert_eq!(
        (&news["failing"], &news["extensions"]),
        (
            &json!([{ "id": "imagick", "name": "imagick", "by": "composer.json" }]),
            &json!([])
        )
    );

    extend(&app, &owner, &site, again(&["imagick"])).await.assert_redirect();
    let change = page("/php").await["php"]["change"]["extensions"].clone();
    assert_eq!(change, json!({ "added": [], "removed": [], "again": ["imagick"] }));
    let (change, work) = start(FakeResponse::ok().stdout(broken(&site, &["gmp", "imagick"], &["imagick"]))).await?;
    let JobWork::ChangePhp { extensions: got, .. } = work else {
        panic!("another job")
    };
    let wanted = ExtensionChoice {
        on: on(&["gmp", "imagick"]),
        minutes: None,
        again: on(&["imagick"]),
    };
    assert_eq!(got, Some(wanted));
    let runner = FakeRunner::new();
    runner.on_key("job.status", job("change_php", "running", "installing", json!({})));
    let (change, _) = step(&change, &runner).await?;
    let text = |change: &SitePhpChange| change.log.last().unwrap().text.clone();
    assert_eq!(text(&change), "Installing the newest imagick for PHP 8.4");

    // The page has another problem too. That is told, and it is no failure.
    let runner = FakeRunner::new();
    runner.on_key(
        "job.status",
        job("change_php", "succeeded", "changing", json!({ "health": 500 })),
    );
    runner.on_key("php.status", extensions(Some((site.id, &["gmp", "imagick"]))));
    let (change, _) = step(&change, &runner).await?;
    assert_eq!((change.state, change.error.clone()), (PhpChangeState::Done, None));
    assert_eq!(
        text(&change),
        "PHP loads imagick again, but /up still answers 500. The site has another problem too."
    );
    assert!(page("/php").await["php"]["note"].is_null(), "the site is up by now");
    let mut down = Site::find_or_fail(site.id).await?;
    update!(down {
        status: app::models::SiteStatus::Down
    })
    .await?;
    assert_eq!(page("/php").await["php"]["note"], text(&change));
    // The server's new answer counts at once, and the choice is the same.
    assert!(page("").await["app_news"].is_null());
    let now = Site::find_or_fail(site.id).await?.chosen_extensions();
    assert_eq!(now.on, on(&["gmp", "imagick"]));
    app.get("/audit")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("entries.0.meta.again", "imagick")
        .missing("entries.0.meta.to")
        .equals("entries.1.result", "started");
    Ok(())
}

#[laravel::test]
async fn a_retry_that_does_not_help_says_why_and_changes_nothing(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut site = live(&team, "0.15.0").await?;
    has(&mut site, &["imagick"], None).await?;
    knows(&site, &broken(&site, &["imagick"], &["imagick"])).await?;
    for (problem, words) in [
        (
            "extensions_unavailable",
            "The server cannot install imagick for PHP 8.4: ",
        ),
        (
            "extensions_not_loaded",
            "PHP 8.4 does not load the newest imagick either, so the package does not work on this server.",
        ),
        (
            "trial_failed",
            "PHP loads imagick again, but in a trial with it the health page got worse, so the live site was not \
             touched. It answered 503.",
        ),
        (
            "php_undone",
            "The site got worse with imagick, so it runs without it again",
        ),
        ("php_not_restored", "The site got worse with imagick, and going back"),
    ] {
        app.travel(1.minute());
        extend(&app, &owner, &site, json!({ "again": ["imagick"] }))
            .await
            .assert_redirect();
        let (change, _) = start(FakeResponse::ok().stdout(broken(&site, &["imagick"], &["imagick"]))).await?;
        let runner = FakeRunner::new();
        // The choice is the same, so only what PHP loads tells how it ended.
        runner.on_key(
            "php.status",
            FakeResponse::ok().stdout(broken(&site, &["imagick"], &["imagick"])),
        );
        let failed = json!({ "problem": problem, "missing": ["imagick"], "health": 503 });
        runner.on_key("job.status", job("change_php", "failed", "trying", failed));
        let (change, _) = step(&change, &runner).await?;
        assert_eq!(change.state, PhpChangeState::Failed);
        let error = change.error.unwrap();
        assert!(error.starts_with(words), "{problem}: {error}");
    }

    // The job was cut off after its work was done.
    app.travel(1.minute());
    extend(&app, &owner, &site, json!({ "again": ["imagick"] }))
        .await
        .assert_redirect();
    let (change, _) = start(FakeResponse::ok().stdout(broken(&site, &["imagick"], &["imagick"]))).await?;
    let runner = FakeRunner::new();
    runner.on_key("php.status", extensions(Some((site.id, &["imagick"]))));
    let cut = json!({ "problem": "interrupted" });
    runner.on_key("job.status", job("change_php", "failed", "changing", cut));
    assert_eq!(step(&change, &runner).await?.0.state, PhpChangeState::Done);
    Ok(())
}

#[laravel::test]
async fn a_running_time_can_be_made_longer(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut site = live(&team, "0.15.0").await?;
    let longer = |minutes: u32| json!({ "minutes": minutes });
    has(&mut site, &["gmp"], None).await?;
    assert_eq!(
        not_now(&app, &owner, &site, longer(60)).await,
        "Choose an extension first."
    );
    let soon = laravel::now().plus(30.minutes()).timestamp();
    has(&mut site, &["gmp", "xdebug"], Some(soon)).await?;
    assert_eq!(
        not_now(&app, &owner, &site, longer(15)).await,
        "That ends before the time it has now. Choose a longer one."
    );
    extend(&app, &owner, &site, longer(240)).await.assert_redirect();
    let status = |until: Timestamp| {
        let mut status: Value = serde_json::from_str(&extension_status(Some((site.id, &["gmp", "xdebug"])))).unwrap();
        status["site_extensions"][0]["until"] = json!(until.as_second());
        FakeResponse::ok().stdout(status.to_string())
    };
    let (change, work) = start(status(soon)).await?;
    let JobWork::ChangePhp { extensions: got, .. } = work else {
        panic!("another job")
    };
    assert_eq!(
        got.map(|got| (got.on, got.minutes)),
        Some((on(&["gmp", "xdebug"]), Some(240)))
    );
    assert!(
        change.log[0]
            .text
            .ends_with("asked to keep xdebug for 4 hours from now"),
        "{:?}",
        change.log[0]
    );
    app.get(format!("/sites/{}/php", site.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("php.change.extensions.longer", json!(["xdebug"]));
    finish(&change).await?;
    let until = change.sent_at.unwrap().plus(4.hours());
    let now = Site::find_or_fail(site.id).await?.chosen_extensions();
    assert_eq!((now.on, now.until), (on(&["gmp", "xdebug"]), Some(until)));
    app.get("/audit")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("entries.0.meta", json!({ "longer": "xdebug for 4 hours" }));

    // When the job was cut off, the time on the server tells how it ended.
    for (end, state) in [
        (until, PhpChangeState::Failed),
        (until.plus(20.hours()), PhpChangeState::Done),
    ] {
        app.travel(1.minute());
        extend(&app, &owner, &site, longer(1440)).await.assert_redirect();
        let (change, _) = start(status(until)).await?;
        let runner = FakeRunner::new();
        runner.on_key("php.status", status(end));
        let cut = json!({ "problem": "interrupted" });
        runner.on_key("job.status", job("change_php", "failed", "installing", cut));
        assert_eq!(step(&change, &runner).await?.0.state, state);
    }
    Ok(())
}

#[laravel::test]
async fn the_diary_says_once_that_xdebug_ended_by_itself(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut site = live(&team, "0.15.0").await?;
    let server_id = site.server_id;
    let upkeep = async |status: FakeResponse| {
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.15.0 protocol 1 configured"),
        );
        runner.on_key("php.usage", FakeResponse::ok().stdout("[]"));
        runner.on_key("php.status", status);
        app.job(ServerUpkeep { server_id }).await.assert_succeeded();
    };
    let ended = async || {
        let all = AuditLog::query()
            .filter(AuditLog::action.eq("site.php_extensions"))
            .get()
            .await?;
        let ended = all
            .into_iter()
            .filter_map(|entry| entry.meta?["ended"].as_str().map(str::to_owned));
        laravel::Result::<Vec<String>>::Ok(ended.collect())
    };
    let until = laravel::now().plus(30.minutes()).timestamp();
    has(&mut site, &["gmp", "pcov", "xdebug"], Some(until)).await?;
    let both: &[&str] = &["gmp", "pcov", "xdebug"];
    upkeep(extensions(Some((site.id, both)))).await;
    assert!(ended().await?.is_empty());

    // Its time is over. Within the hour the panel asks again, and a deploy still keeps it on there.
    app.travel(31.minutes());
    let mut still: Value = serde_json::from_str(&extension_status(Some((site.id, both)))).unwrap();
    still["site_extensions"][0]["until"] = json!(until.as_second());
    upkeep(FakeResponse::ok().stdout(still.to_string())).await;
    assert!(ended().await?.is_empty());
    app.travel(5.minutes());
    upkeep(extensions(Some((site.id, &["gmp"])))).await;
    app.travel(5.minutes());
    upkeep(extensions(Some((site.id, &["gmp"])))).await;
    assert_eq!(ended().await?, ["xdebug and pcov"]);
    let now = Site::find_or_fail(site.id).await?;
    let gmp = ChosenExtensions {
        on: on(&["gmp"]),
        until: None,
    };
    assert_eq!(now.php_extensions.map(|chosen| chosen.0), Some(gmp));
    app.get("/audit")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("entries.0.actor_name", "Sokmo")
        .equals("entries.0.meta", json!({ "ended": "xdebug and pcov" }));

    // A change that comes first does not hide it.
    let mut site = Site::find_or_fail(site.id).await?;
    let until = laravel::now().plus(5.minutes()).timestamp();
    has(&mut site, &["gmp", "xdebug"], Some(until)).await?;
    app.travel(6.minutes());
    extend(&app, &owner, &site, json!({ "add": ["soap"] }))
        .await
        .assert_redirect();
    let (change, _) = start(extensions(Some((site.id, &["gmp"])))).await?;
    finish(&change).await?;
    assert_eq!(ended().await?.len(), 2);
    upkeep(extensions(Some((site.id, &["gmp", "soap"])))).await;
    assert_eq!(ended().await?.len(), 2);

    // Somebody who removes it before its time is no end by itself.
    let mut site = Site::find_or_fail(site.id).await?;
    let until = laravel::now().plus(5.hours()).timestamp();
    has(&mut site, &["xdebug"], Some(until)).await?;
    app.travel(61.minutes());
    upkeep(extensions(Some((site.id, &[])))).await;
    assert_eq!(ended().await?.len(), 2);
    assert!(Site::find_or_fail(site.id).await?.php_extensions.is_none());
    Ok(())
}

#[laravel::test]
async fn the_sites_are_found_by_what_somebody_chose_for_their_php(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-24T12:00:00Z".parse::<Timestamp>()?);
    let (owner, team) = support::owner().await?;
    let sites = async |address: &str| {
        let page = app.get(format!("/sites{address}")).acting_as(&owner).await;
        json!(page.assert_ok().assert_inertia().page().props)
    };
    let names = |props: &Value| {
        let rows = props["sites"].as_array().unwrap().iter();
        rows.map(|row| row["name"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };

    // Without a PHP site there is nothing to choose, and a filter finds nothing.
    Site::factory().recycle(&team).create().name("rust").await?;
    let props = sites("").await;
    assert_eq!(
        (&props["php_filter"], &props["php_choices"]),
        (&Value::Null, &Value::Null)
    );
    let props = sites("?php=standard").await;
    assert_eq!((names(&props).len(), &props["php_choices"]), (0, &Value::Null));

    let mut shops = Vec::new();
    for (name, extensions, settings) in [
        ("a", &["imagick", "xdebug"][..], json!({ "memory": 256 })),
        ("b", &["imagick"], Value::Null),
        (
            "c",
            &[],
            json!({ "upload": 200, "more": { "default_socket_timeout": 90 } }),
        ),
        ("d", &[], Value::Null),
    ] {
        let mut site = live(&team, "0.15.0").await?;
        update!(site {
            name,
            domain: format!("{name}.example.com")
        })
        .await?;
        if !extensions.is_empty() {
            let until = extensions
                .contains(&"xdebug")
                .then(|| laravel::now().plus(4.hours()).timestamp());
            has(&mut site, extensions, until).await?;
        }
        if !settings.is_null() {
            let settings: PhpSettings = serde_json::from_value(settings).unwrap();
            update!(site {
                php_settings: laravel::db::Json(settings)
            })
            .await?;
        }
        shops.push(site);
    }
    // Another team has the same.
    let (_, other) = support::owner().await?;
    has(&mut live(&other, "0.15.0").await?, &["imagick"], None).await?;

    let everything = sites("").await;
    assert_eq!(names(&everything).len(), 5);
    assert!(everything["sites"][0].get("php_changed").is_none());
    let choices = &everything["php_choices"];
    let counted = |choices: &Value| {
        let all = choices["extensions"].as_array().unwrap().iter();
        all.map(|one| format!("{} {}", one["id"].as_str().unwrap(), one["sites"]))
            .collect::<Vec<_>>()
    };
    assert_eq!(counted(choices), ["imagick 2", "xdebug 1"]);
    assert_eq!((&choices["changed"], &choices["standard"]), (&json!(2), &json!(2)));

    for (address, expected) in [
        ("?extension=imagick", &["a", "b"][..]),
        ("?extension=xdebug", &["a"]),
        ("?php=changed", &["a", "c"]),
        ("?php=standard", &["b", "d"]),
        ("?extension=imagick&php=standard", &["b"]),
        ("?extension=gmp", &[]),
    ] {
        let props = sites(address).await;
        assert_eq!(names(&props), expected, "{address}");
        assert_eq!(props["sites_total"], expected.len(), "{address}");
        // The choices do not shrink with the list, or nobody could change from one to another.
        assert_eq!(&props["php_choices"], choices, "{address}");
    }
    let props = sites("?php=changed").await;
    assert_eq!(props["sites"][0]["php_changed"], json!(["memory"]));
    assert_eq!(
        props["sites"][1]["php_changed"],
        json!(["upload", "wait for another server"])
    );
    // What nobody can add is no filter, as an unknown project is none.
    for address in ["?extension=mbstring", "?extension=nothing", "?php=nothing"] {
        let props = sites(address).await;
        assert_eq!(
            (names(&props).len(), &props["php_filter"]),
            (5, &Value::Null),
            "{address}"
        );
    }

    // Xdebug goes off by itself, before anything has written that down.
    app.travel_to("2026-12-24T16:00:01Z".parse::<Timestamp>()?);
    let props = sites("?extension=xdebug").await;
    assert_eq!((names(&props).len(), &props["sites_total"]), (0, &json!(0)));
    assert_eq!(counted(&props["php_choices"]), ["imagick 2"]);
    assert_eq!(names(&sites("?extension=imagick").await), ["a", "b"]);

    // Only a list in one project counts that project.
    let shop = create!(Project {
        team: &team,
        name: "Shop"
    })
    .await?;
    update!(shops[1] { project_id: shop.id }).await?;
    let props = sites(&format!("?extension=imagick&project={}", shop.public_id)).await;
    assert_eq!(names(&props), ["b"]);
    assert_eq!(counted(&props["php_choices"]), ["imagick 1"]);
    Ok(())
}

#[laravel::test]
async fn an_extension_says_how_many_others_on_the_server_have_it(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let mut site = live(&team, "0.15.0").await?;
    has(&mut site, &["imagick", "gmp"], None).await?;
    let beside = async |port: i32, server_id: u64, ids: &[&str], until: Option<Timestamp>| {
        let mut other = Site::factory()
            .recycle(&team)
            .create()
            .server_id(server_id)
            .port(port)
            .runtime(Runtime::Php)
            .await?;
        has(&mut other, ids, until).await
    };
    beside(9101, site.server_id, &["imagick"], None).await?;
    beside(9102, site.server_id, &["imagick", "soap"], None).await?;
    let past = laravel::now().timestamp() - 1.hour();
    beside(9103, site.server_id, &["soap", "xdebug"], Some(past)).await?;
    let (elsewhere, _) = support::site_with_releases(&team, 1).await?;
    beside(9104, elsewhere.server_id, &["gmp"], None).await?;

    let page = app
        .get(format!("/sites/{}/php", site.public_id))
        .acting_as(&owner)
        .await;
    let props = page.assert_ok().assert_inertia().page().props["php_extensions"].clone();
    let others = |id: &str| {
        let list = props["list"].as_array().unwrap();
        list.iter().find(|one| one["id"] == id).unwrap()["others"].clone()
    };
    for (id, expected) in [("imagick", 2), ("soap", 2), ("gmp", 0), ("xdebug", 0)] {
        assert_eq!(others(id), expected, "{id}");
    }
    Ok(())
}

#[laravel::test]
async fn the_live_release_with_changed_settings_needs_a_new_agent(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    for (agent, saved, deploys) in [("0.14.0", false, true), ("0.14.0", true, false), ("0.15.0", true, true)] {
        let mut site = live(&team, agent).await?;
        if saved {
            update!(site {
                environment_id: laravel::str::uuid()
            })
            .await?;
        }
        let release = Release::find_or_fail(site.current_release_id.or_abort(500)?).await?;
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout(format!("sokmo-agent {agent} protocol 1 configured")),
        );
        runner.on_key("deploy.cached", FakeResponse::ok().stdout("cached"));
        runner.on_key("site.answer", FakeResponse::ok().stdout("200"));
        support::switch_from(&runner, &release.sha);
        let deployment = deployments::deploy(&site, &release, Trigger::Manual, Actor::GitHub).await?;
        app.job(RunDeployment {
            deployment: deployment.clone(),
        })
        .await
        .assert_succeeded();

        let ended = Deployment::find_or_fail(deployment.id).await?;
        assert_eq!(ended.status == DeploymentStatus::Succeeded, deploys, "{agent} {saved}");
        assert_eq!(
            runner.keys().contains(&"deploy.migrate".to_owned()),
            deploys,
            "{agent} {saved}"
        );
        if !deploys {
            assert!(
                runner.keys().contains(&"agent.update".to_owned()),
                "it tries to update first"
            );
            let steps = deployment.steps().get().await?;
            assert!(
                steps
                    .iter()
                    .any(|step| step.output.contains("Its migrations would still use the old ones"))
            );
            assert_eq!(Site::find_or_fail(site.id).await?.status, SiteStatus::Up);
        }
    }
    Ok(())
}

/// Another deploy was cut off, so the panel does not know that this build is the live one.
#[laravel::test]
async fn an_unknown_live_release_is_looked_up_before_its_migrations(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    for (current, deploys) in [("same", false), ("other", true), ("no answer", false)] {
        let mut site = live(&team, "0.14.0").await?;
        let release = Release::find_or_fail(site.current_release_id.or_abort(500)?).await?;
        let (_, others) = support::site_with_releases(&team, 1).await?;
        update!(Release::query().filter(Release::id.eq(others[0].id)) { site_id: site.id }).await?;
        update!(site {
            environment_id: laravel::str::uuid(),
            current_release_id: None::<u64>,
            status: SiteStatus::Down,
        })
        .await?;
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.14.0 protocol 1 configured"),
        );
        runner.on_key("deploy.cached", FakeResponse::ok().stdout("cached"));
        runner.on_key(
            "site.current",
            match current {
                "same" => FakeResponse::ok().stdout(format!("releases/{}", release.sha)),
                "other" => FakeResponse::ok().stdout(format!("releases/{}", others[0].sha)),
                _ => FakeResponse::exit(1),
            },
        );
        support::switch_from(&runner, &others[0].sha);
        let deployment = deployments::deploy(&site, &release, Trigger::Manual, Actor::GitHub).await?;
        app.job(RunDeployment {
            deployment: deployment.clone(),
        })
        .await
        .assert_succeeded();
        assert_eq!(
            runner.keys().contains(&"deploy.migrate".to_owned()),
            deploys,
            "{current}"
        );
        let ended = Deployment::find_or_fail(deployment.id).await?;
        assert_eq!(ended.status == DeploymentStatus::Succeeded, deploys, "{current}");
    }
    Ok(())
}
