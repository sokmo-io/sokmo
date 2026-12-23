mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use app::actions::deployments::{Actor, SiteBusy};
use app::actions::{deployments, environments, php_versions};
use app::jobs::SetUpSite;
use app::models::{
    AccessToken, AuditLog, Membership, PHP_PROGRAM, PhpChangeState, Release, Runtime, Server, SetupStatus, Site,
    SitePhpChange, Team, TeamRole, TokenScope, Trigger, User,
};
use app::services::github::GitHub;
use app::services::ssh_keys;
use laravel::model::{joined, update};
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::job::{JobRequest, JobWork};
use sokmo_engine::php::PhpVersion;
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
async fn live(team: &Team, agent: &str) -> laravel::Result<Site> {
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

fn versions(installed: &[&str], site: Option<(u64, &str)>) -> FakeResponse {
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
        "branch": "main", "runtime": "php", "php_version": "8.4"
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

    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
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
    // The site works now, so the page shows no output of the setup.
    assert!(php_versions::install_output(&site).await.is_empty());
    support::assert_page_hides(&app, &user, &format!("/sites/{}", site.public_id), &["postgres://"]).await;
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

    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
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
    let values = environments::baseline(&site, None);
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

async fn ask(app: &Application, user: &User, site: &Site, version: &str) -> laravel::testing::TestResponse {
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

async fn step(change: &SitePhpChange, runner: &FakeRunner) -> laravel::Result<(SitePhpChange, bool)> {
    let remote = support::backups::remote(runner);
    let again = Box::pin(php_versions::advance(&remote, change.id)).await?;
    Ok((SitePhpChange::find_or_fail(change.id).await?, again))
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
            "branch": "main", "runtime": "php"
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
