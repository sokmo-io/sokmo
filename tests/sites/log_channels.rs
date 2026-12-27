//! Where an app writes its log: a pasted `.env` must not take it away, and the Logs tab says when it is elsewhere.

use crate::support;

use crate::support::SignsIn as _;
use app::actions::environments;
use app::jobs::ServerUpkeep;
use app::models::{Runtime, Server, SetupStatus, Site, Team, TeamRole, User};
use laravel::model::update;
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::FakeResponse;

/// What `.env.example` of Laravel sets, without the lines that have no value.
const EXAMPLE: &str = "APP_NAME=Laravel\nAPP_ENV=local\nAPP_DEBUG=true\nAPP_URL=http://localhost\nAPP_LOCALE=en\n\
    APP_MAINTENANCE_DRIVER=file\nBCRYPT_ROUNDS=12\nLOG_CHANNEL=stack\nLOG_STACK=single\n\
    LOG_DEPRECATIONS_CHANNEL=null\nLOG_LEVEL=debug\nDB_CONNECTION=sqlite\nSESSION_DRIVER=database\n\
    SESSION_LIFETIME=120\nBROADCAST_CONNECTION=log\nFILESYSTEM_DISK=local\nQUEUE_CONNECTION=database\n\
    CACHE_STORE=database\nREDIS_CLIENT=phpredis\nREDIS_HOST=127.0.0.1\nREDIS_PORT=6379\nMAIL_MAILER=log\n\
    MAIL_HOST=127.0.0.1\nMAIL_PORT=2525\nMAIL_FROM_ADDRESS=hello@example.com\nAWS_DEFAULT_REGION=us-east-1";

async fn live(team: &Team, runtime: Runtime) -> laravel::Result<Site> {
    let (mut site, _) = support::site_with_releases(team, 1).await?;
    update!(site {
        runtime,
        setup_status: SetupStatus::Ok,
    })
    .await?;
    let address = "postgres://shop:one@127.0.0.1:5432/shop";
    let written = environments::with_missing(
        "APP_KEY=base64:kept\n",
        &app::actions::baseline::values(&site, Some(address)),
    );
    update!(site { environment: written }).await?;
    Ok(site)
}

fn entries(text: &str) -> Vec<Value> {
    text.lines()
        .map(|line| line.split_once('=').unwrap())
        .map(|(key, value)| json!({ "key": key, "value": value, "expand": false }))
        .collect()
}

/// Why each key is held back, for those that are.
async fn held(app: &Application, user: &User, site: &Site, text: &str) -> Value {
    let answer = app
        .post(format!("/sites/{}/environment/import/preview", site.public_id))
        .acting_as(user)
        .json(json!({ "entries": entries(text) }))
        .await;
    let keys = answer.assert_ok().json()["keys"].as_array().unwrap().clone();
    let held = keys.into_iter().filter(|key| key["hold"].is_string());
    Value::Object(
        held.map(|key| (key["key"].as_str().unwrap().to_owned(), key["hold"].clone()))
            .collect(),
    )
}

async fn paste(app: &Application, user: &User, site: &Site, text: &str) {
    app.post(format!("/sites/{}/environment/import", site.public_id))
        .signed_in_as(user)
        .json(json!({ "entries": entries(text) }))
        .await
        .assert_redirect();
}

async fn has(site: &mut Site, text: &str) -> laravel::Result<()> {
    update!(site {
        environment: format!("APP_KEY=base64:kept\n{text}\n")
    })
    .await
}

async fn output(app: &Application, user: &User, site: &Site) -> Value {
    let page = app.get(format!("/sites/{}/logs", site.public_id)).acting_as(user).await;
    page.assert_ok().assert_inertia().page().props["app_output"].clone()
}

#[laravel::test]
async fn laravels_example_file_takes_neither_the_log_nor_the_database_away(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::member(TeamRole::Admin).await?;
    let site = live(&team, Runtime::Php).await?;
    let held = held(&app, &user, &site, EXAMPLE).await;
    assert_eq!(held["LOG_CHANNEL"], "With this, errors do not show in the Logs tab.");
    let database = held["DB_CONNECTION"].as_str().unwrap();
    assert!(
        database.starts_with("Sokmo sets this for the site’s own database"),
        "{database}"
    );

    // The page ticks every key that is not held back.
    let rest: Vec<&str> = EXAMPLE
        .lines()
        .filter(|line| held[line.split_once('=').unwrap().0].is_null())
        .collect();
    paste(&app, &user, &site, &rest.join("\n")).await;
    let saved = Site::find_or_fail(site.id).await?;
    let text = saved.environment.as_deref().cloned().unwrap_or_default();
    for line in [
        "LOG_CHANNEL=stderr",
        "DB_CONNECTION=pgsql",
        "APP_ENV=production",
        "LOG_STACK=single",
    ] {
        assert!(text.lines().any(|found| found == line), "{line} is missing");
    }
    assert_eq!(
        output(&app, &user, &site).await,
        json!({ "log": null, "size": null, "mail": "log", "waiting": true })
    );
    Ok(())
}

#[laravel::test]
async fn a_person_who_ticks_the_log_channel_gets_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::member(TeamRole::Admin).await?;
    let site = live(&team, Runtime::Php).await?;
    paste(&app, &user, &site, "LOG_CHANNEL=stack").await;
    let saved = Site::find_or_fail(site.id).await?;
    let text = saved.environment.as_deref().cloned().unwrap_or_default();
    assert!(text.lines().any(|line| line == "LOG_CHANNEL=stack"));
    assert_eq!(output(&app, &user, &site).await["log"], "file");

    // The way back is never held.
    assert_eq!(held(&app, &user, &saved, "LOG_CHANNEL=stderr").await, json!({}));
    Ok(())
}

#[laravel::test]
async fn a_channel_is_held_back_only_when_the_log_goes_away_with_it(app: Application) -> laravel::Result<()> {
    let away = "With this, errors do not show in the Logs tab.";
    let unsure = "With this, errors may not show in the Logs tab.";
    let unknown = "The app does not start with this log channel.";
    for (runtime, has_now, pasted, reason) in [
        (Runtime::Php, "LOG_CHANNEL=stderr", "LOG_CHANNEL=stderr", None),
        (Runtime::Php, "LOG_CHANNEL=stderr", "LOG_CHANNEL=daily", Some(away)),
        (Runtime::Php, "LOG_CHANNEL=stderr", "LOG_CHANNEL=null", Some(away)),
        (Runtime::Php, "LOG_CHANNEL=stderr", "LOG_CHANNEL=errorlog", None),
        (Runtime::Php, "LOG_CHANNEL=stderr", "LOG_CHANNEL=audit", Some(unsure)),
        // A stack can hold the channel that shows.
        (
            Runtime::Php,
            "LOG_CHANNEL=stderr",
            "LOG_CHANNEL=stack\nLOG_STACK=daily,stderr",
            None,
        ),
        (
            Runtime::Php,
            "LOG_CHANNEL=stderr\nLOG_STACK=stderr",
            "LOG_CHANNEL=stack",
            None,
        ),
        // Behind "null" nothing in a stack gets the error.
        (
            Runtime::Php,
            "LOG_CHANNEL=stderr",
            "LOG_CHANNEL=stack\nLOG_STACK=null,stderr",
            Some(away),
        ),
        // Setup did not write it, and it goes away all the same.
        (Runtime::Php, "APP_ENV=production", "LOG_CHANNEL=single", Some(away)),
        (Runtime::Rust, "LOG_CHANNEL=stderr", "LOG_CHANNEL=daily,stderr", None),
        (Runtime::Rust, "LOG_CHANNEL=stderr", "LOG_CHANNEL=daily", Some(away)),
        (Runtime::Rust, "LOG_CHANNEL=stderr", "LOG_CHANNEL=stack", Some(unknown)),
        (
            Runtime::Rust,
            "LOG_CHANNEL=stderr",
            "LOG_CHANNEL=stderr,STDERR",
            Some(unknown),
        ),
        (Runtime::Rust, "LOG_CHANNEL=daily", "LOG_CHANNEL=(null)", None),
        (Runtime::Go, "LOG_CHANNEL=stderr", "LOG_CHANNEL=stack", Some(unsure)),
    ] {
        // One person may compare only so often in a minute.
        let (user, team) = support::member(TeamRole::Admin).await?;
        let mut site = live(&team, runtime).await?;
        has(&mut site, has_now).await?;
        let held = held(&app, &user, &site, pasted).await;
        assert_eq!(held["LOG_CHANNEL"], json!(reason), "{runtime:?} {has_now} {pasted}");
    }

    // The stack of a site whose log is a stack.
    let (user, team) = support::member(TeamRole::Admin).await?;
    let mut site = live(&team, Runtime::Php).await?;
    has(&mut site, "LOG_CHANNEL=stack\nLOG_STACK=stderr").await?;
    assert_eq!(held(&app, &user, &site, "LOG_STACK=single").await["LOG_STACK"], away);
    // Nobody knows where it goes now, and with this it does go away.
    has(&mut site, "LOG_CHANNEL=stack\nLOG_STACK=\"${DEST}\"").await?;
    assert_eq!(held(&app, &user, &site, "LOG_STACK=single").await["LOG_STACK"], away);
    has(&mut site, "LOG_CHANNEL=stderr\nLOG_STACK=stderr").await?;
    assert_eq!(held(&app, &user, &site, "LOG_STACK=single").await, json!({}));
    Ok(())
}

#[laravel::test]
async fn the_logs_tab_says_where_the_log_and_the_mail_go(app: Application) -> laravel::Result<()> {
    let (user, team) = support::member(TeamRole::Viewer).await?;
    for (runtime, environment, log, mail) in [
        (Runtime::Php, "LOG_CHANNEL=stderr\nMAIL_MAILER=smtp", None, None),
        (
            Runtime::Php,
            "LOG_CHANNEL=stack\nMAIL_MAILER=log",
            Some("file"),
            Some("log"),
        ),
        // Laravel's own choice, when nothing is set.
        (Runtime::Php, "APP_ENV=production", Some("file"), Some("unset")),
        (
            Runtime::Php,
            "LOG_CHANNEL=daily\nMAIL_MAILER=resend",
            Some("days"),
            None,
        ),
        (
            Runtime::Php,
            "LOG_CHANNEL=slack\nMAIL_MAILER=resend",
            Some("elsewhere"),
            None,
        ),
        // Nobody knows where a channel of the app itself writes.
        (Runtime::Php, "LOG_CHANNEL=audit\nMAIL_MAILER=\"${OTHER}\"", None, None),
        (Runtime::Rust, "APP_ENV=production", None, Some("unset")),
        (Runtime::Rust, "LOG_CHANNEL=daily\nMAIL_MAILER=ses", Some("days"), None),
        (
            Runtime::Rust,
            "LOG_CHANNEL=stack\nMAIL_MAILER=ses",
            Some("unknown"),
            None,
        ),
        // Nobody reads the stack there.
        (
            Runtime::Rust,
            "LOG_CHANNEL=stack\nLOG_STACK=\"${DEST}\"\nMAIL_MAILER=ses",
            Some("unknown"),
            None,
        ),
        (
            Runtime::Php,
            "LOG_CHANNEL=single\nLOG_STACK=\"${DEST}\"\nMAIL_MAILER=ses",
            Some("file"),
            None,
        ),
        (Runtime::Rust, "LOG_CHANNEL=null\nMAIL_MAILER=null", None, Some("unset")),
        // It has no names of its own for these.
        (Runtime::Go, "LOG_CHANNEL=stack", None, None),
        (Runtime::Go, "MAIL_MAILER=log", None, Some("log")),
    ] {
        let mut site = live(&team, runtime).await?;
        has(&mut site, environment).await?;
        assert_eq!(
            output(&app, &user, &site).await,
            json!({ "log": log, "size": null, "mail": mail, "waiting": false }),
            "{runtime:?} {environment}"
        );
    }

    // Setup writes the settings, so before it there is nothing to say. The other tabs do not ask.
    let mut site = live(&team, Runtime::Php).await?;
    has(&mut site, "LOG_CHANNEL=stack").await?;
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("app_output", ());
    update!(site {
        setup_status: SetupStatus::Pending
    })
    .await?;
    assert_eq!(output(&app, &user, &site).await, Value::Null);
    Ok(())
}

#[laravel::test]
async fn the_server_says_how_large_the_file_is(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::member(TeamRole::Admin).await?;
    let mut site = live(&team, Runtime::Php).await?;
    has(&mut site, "LOG_CHANNEL=stack\nMAIL_MAILER=smtp").await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: app::services::ssh_keys::generate("sokmo@test")?.private_key,
        agent_version: "0.17.0",
    })
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.17.0 protocol 1 configured"),
    );
    let report = json!([{ "site": site.id, "read_at": 10_000_000, "since": 9_990_000, "requests": 9, "log_file": 1_200_000_000_u64 }]);
    runner.on_key("php.usage", FakeResponse::ok().stdout(report.to_string()));
    app.job(ServerUpkeep {
        server_id: site.server_id,
    })
    .await
    .assert_succeeded();
    assert_eq!(
        output(&app, &user, &site).await,
        json!({ "log": "file", "size": 1_200_000_000_u64, "mail": null, "waiting": false })
    );
    // The number is about this one file, and an old one says nothing about today.
    has(&mut site, "LOG_CHANNEL=daily\nMAIL_MAILER=smtp").await?;
    assert_eq!(output(&app, &user, &site).await["size"], Value::Null);
    has(&mut site, "LOG_CHANNEL=single\nMAIL_MAILER=smtp").await?;
    app.travel(2.hours());
    assert_eq!(output(&app, &user, &site).await["size"], Value::Null);
    Ok(())
}

#[laravel::test]
async fn the_logs_tab_waits_until_the_app_uses_the_new_channel(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::member(TeamRole::Admin).await?;
    let mut site = live(&team, Runtime::Php).await?;
    has(&mut site, "LOG_CHANNEL=single\nMAIL_MAILER=smtp").await?;
    app.post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(&user)
        .json(json!({ "key": "LOG_CHANNEL", "value": "stderr", "restart": false }))
        .await
        .assert_redirect();
    // Saved is not used: the app writes to the file until it starts again.
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(
        output(&app, &user, &site).await,
        json!({ "log": null, "size": null, "mail": null, "waiting": true })
    );
    drop(queue);
    Ok(())
}
