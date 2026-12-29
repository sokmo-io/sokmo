//! Every kept answer of an agent, through the code of the panel that asks for it. The server gives each part a line of
//! its own, so whoever reads one line of it only knows nothing.

use crate::site_changes::{OLD, Shop, shop_with_agent};
use crate::support::in_lines;

use std::path::{Path, PathBuf};

use app::actions::{
    database_answers, database_programs, php_extensions, php_usage, protection_seen, protection_sums, security,
    site_look::WhereItStops, site_redis, updates,
};
use app::models::{DatabaseMonitor, ProtectionMode, Runtime, Server, SetupStatus, Site, SiteStatus, WebServer};
use app::notifications::SiteMonitor;
use app::services::jobs;
use app::services::remote::Remote;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::{Dates, ToSpan};
use sokmo_engine::FakeHealth;
use sokmo_engine::database::DatabaseKind;

/// Who reads the answer of a command in the panel, and whether it understood this one.
async fn understands(app: &Application, shop: &Shop, command: &str, text: &str) -> laravel::Result<bool> {
    let (site, server) = (shop.fresh().await?, Server::find_or_fail(shop.server.id).await?);
    let remote = laravel::resolve::<dyn Remote>().await?;
    let connection = remote.connect(&server).await?;
    let id = "0197f3a2-0000-7000-8000-000000000001";
    match command {
        "redis-status" => site_redis::status(&*remote, &site, &server).await.map(drop)?,
        "updates-status" => updates::refresh(&connection, &server).await?,
        "database-start" => database_answers::start(&*remote, &server, DatabaseKind::Mysql)
            .await
            .map(drop)?,
        "database-exists" => {
            return Ok(app::actions::kept_databases::exists(
                &*connection.runner,
                site.database_program(),
                &site.database_name(),
            )
            .await
            .is_some());
        }
        "database-status" => database_programs::refresh(&connection, &server).await?,
        "php-status" => php_extensions::refresh(&connection, &server).await?,
        "php-usage" => php_usage::refresh(&connection, &server).await?,
        "protection-sums" => protection_sums::refresh(&connection, &server).await?,
        "protection-seen" => return Ok(protection_seen::ask(&*remote, &server, site.id).await.is_some()),
        "security-look" => security::look(&connection, &server, true).await?,
        "build-log" => jobs::build_log(&connection, id, 0).await.map(drop)?,
        "build-start" | "build-status" | "build-stop" => jobs::build_status(&connection, id).await.map(drop)?,
        "job-start" | "job-status" | "job-stop" => jobs::status(&connection, id).await.map(drop)?,
        "site-removal" => {
            let version = (0, 21, 0);
            let connection = connection.of_site(Some(version), &site);
            return Ok(
                app::jobs::RemoveSite::removal_begun(&*connection.runner, version, &site)
                    .await
                    .is_some(),
            );
        }
        "site-look" => {
            let stops = serde_json::to_value(WhereItStops::load(&site).await?)?;
            return Ok(stops["parts"].is_array() && stops["silence"].is_null());
        }
        "certificates-why" => {
            let page = app
                .get(shop.path(&format!("/domains?name={OLD}")))
                .acting_as(&shop.owner);
            return Ok(page.await.assert_ok().json()[0]["certificate"].is_object());
        }
        // One that takes connections has no row, and any other one has the word of systemd.
        "database-answers" => {
            let now = laravel::now().timestamp();
            create!(DatabaseMonitor {
                server_id: server.id,
                kind: "mysql",
                failing_since: now,
                checked_at: now,
            })
            .await?;
            database_answers::ask_all(&*remote).await?;
            let monitor = DatabaseMonitor::query().first().await?;
            DatabaseMonitor::query().delete().await?;
            return Ok(match monitor {
                None => !text.contains("\"answers\":false"),
                Some(monitor) => monitor.unit_state.is_some(),
            });
        }
        // The deploy reads this one in the engine, and nothing in the panel asks for the other one yet.
        "site-try" | "db-failures" => return Ok(true),
        _ => panic!("{command}: say here who reads it"),
    }
    Ok(true)
}

fn kept() -> Vec<PathBuf> {
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/sokmo-engine/tests/agent-answers");
    let inside = |folder: PathBuf| std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path());
    let mut files: Vec<_> = inside(all).filter(|path| path.is_dir()).flat_map(inside).collect();
    files.sort();
    files
}

/// Down, in PHP, protected and with MySQL on its server, so that the panel asks everything about it.
async fn shop(app: &Application) -> laravel::Result<Shop> {
    let shop = Box::pin(shop_with_agent(
        app,
        vec![FakeHealth::Error("no certificate".into()); 9],
        "0.19.0",
    ))
    .await?;
    let now = laravel::now().timestamp();
    update!(Server::query().filter(Server::id.eq(shop.server.id)) {
        agent_version: Some("0.19.0"),
        web_server: WebServer::Nginx,
    })
    .await?;
    update!(Site::query().filter(Site::id.eq(shop.site.id)) {
        runtime: Runtime::Php,
        database: "local",
        database_kind: "mysql",
        status: SiteStatus::Down,
        protection_mode: ProtectionMode::On,
        protection_since: Some(now),
    })
    .await?;
    create!(SiteMonitor {
        site_id: shop.site.id,
        consecutive_failures: 6,
        failing_since: now,
    })
    .await?;
    Ok(shop)
}

#[laravel::test]
async fn the_panel_reads_every_kept_answer_in_the_lines_of_the_server(app: Application) -> laravel::Result<()> {
    let shop = shop(&app).await?;
    let mut lost = Vec::new();
    for file in kept() {
        let text = std::fs::read_to_string(&file)?;
        let name = file.file_stem().unwrap().to_str().unwrap();
        let command = name.split('.').next().unwrap();
        shop.runner
            .forget_answers()
            .on_script("sokmo-agent", in_lines::lines(&text));
        // Some answers are kept for an hour.
        app.travel(2.hours());
        update!(SiteMonitor::query() { failing_since: laravel::now().minus(5.minutes()).timestamp() }).await?;
        let asked = shop.runner.keys().len();
        let read = Box::pin(understands(&app, &shop, command, &text)).await;
        let unasked = shop.runner.keys().len() == asked && !matches!(command, "site-try" | "db-failures");
        if unasked || !matches!(read, Ok(true)) {
            lost.push(format!("{}: {read:?}, asked: {}", file.display(), !unasked));
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
    Ok(())
}

#[laravel::test]
async fn only_a_successful_whole_answer_says_whether_removal_began(_app: Application) -> laravel::Result<()> {
    use app::jobs::RemoveSite;
    use sokmo_engine::{FakeResponse, FakeRunner};

    let runner = FakeRunner::new();
    let mut site = Site::factory().create().await?;
    update!(site {
        setup_status: SetupStatus::Failed
    })
    .await?;
    assert_eq!(RemoveSite::removal_begun(&runner, (0, 20, 0), &site).await, None);
    assert!(runner.keys().is_empty());
    for (response, expected) in [
        (FakeResponse::exit(1).stdout(r#"{"begun":false}"#), None),
        (FakeResponse::exit(255).stdout(r#"{"begun":true}"#), None),
        (FakeResponse::ok(), None),
        (FakeResponse::ok().stdout("{}"), None),
        (FakeResponse::ok().stdout("[true]"), None),
        (FakeResponse::ok().stdout(r#"{"begun":"false"}"#), None),
        (FakeResponse::ok().stdout(r#"{"begun":true"#), None),
        (FakeResponse::ok().stderr(r#"{"begun":true}"#), None),
        (FakeResponse::ok().stdout(r#"{"begun":false}"#), None),
        (
            FakeResponse::ok().stdout(r#"{"begun":false,"registered":true}"#),
            Some(false),
        ),
        // Its setup never got to the server, so nothing can be gone from there.
        (
            FakeResponse::ok().stdout(r#"{"begun":false,"registered":false}"#),
            Some(false),
        ),
        (
            FakeResponse::ok()
                .stdout("{")
                .stdout(r#""begun":true,"registered":true}"#),
            Some(true),
        ),
    ] {
        runner.forget_answers().on_key("site.removal", response);
        assert_eq!(RemoveSite::removal_begun(&runner, (0, 21, 0), &site).await, expected);
    }

    // An older agent refused the setup because of the removal, and that was known before.
    let gone = r#"{"begun":false,"registered":false}"#;
    runner
        .forget_answers()
        .on_key("site.removal", FakeResponse::ok().stdout(gone));
    update!(site {
        removal_begun: Some(true)
    })
    .await?;
    assert_eq!(RemoveSite::removal_begun(&runner, (0, 21, 0), &site).await, Some(true));

    // The server removed all of it, and only the answer of that was lost.
    update!(site {
        setup_status: SetupStatus::Ok,
        removal_begun: None::<bool>
    })
    .await?;
    assert_eq!(RemoveSite::removal_begun(&runner, (0, 21, 0), &site).await, Some(true));
    Ok(())
}
