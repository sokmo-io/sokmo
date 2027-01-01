//! The last 14 nights on the Backups pages: what happened, and what nobody can know.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::support::backups::World;
use crate::support::s3::local_storage;
use app::actions::backup_coverage::SiteCoverage;
use app::actions::backups;
use app::models::{
    Backup, BackupEvery, BackupKind, BackupPlan, BackupRestore, BackupStatus, BackupTrigger, RestoreStatus, Server,
    ServerMetric, ServerRole, Site, SiteDatabase, Team,
};
use app::services::public_http::Resolver;
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;
use sokmo_engine::job::JobProblem;

const ZONE: &str = "Asia/Kuala_Lumpur";

/// A moment in December 2026 in Kuala Lumpur.
fn at(day: i64, time: &str) -> Timestamp {
    format!("2026-12-{day:02}T{time}:00+08:00").parse().expect("a time")
}

async fn planned(team: &Team, site: &Site, on: Timestamp, keep_days: i16) -> laravel::Result<BackupPlan> {
    create!(BackupPlan {
        team_id: team.id,
        site_id: site.id,
        every: BackupEvery::Daily,
        keep_days,
        time_zone: ZONE,
        turned_on_at: Some(on),
        next_run_at: Some(at(28, "01:00")),
    })
    .await
}

async fn backup(site: &Site, at: Timestamp, status: BackupStatus, error: Option<&str>) -> laravel::Result<Backup> {
    let ended = !status.active();
    create!(Backup {
        team_id: site.team_id,
        site_id: Some(site.id),
        server_id: Some(site.server_id),
        kind: BackupKind::Database,
        site_name: &site.name,
        domain: &site.domain,
        database_name: "shop",
        actor: "The schedule",
        status,
        trigger: BackupTrigger::Schedule,
        public_key: "age1example",
        bytes: Some(6_000_000),
        error: error.map(str::to_owned),
        started_at: Some(at),
        finished_at: ended.then(|| at.plus(40.seconds())),
        created_at: at,
    })
    .await
}

async fn tested(site: &Site, backup: &mut Backup, at: Timestamp) -> laravel::Result<()> {
    update!(backup {
        restore_tested_at: Some(at)
    })
    .await?;
    create!(BackupRestore {
        team_id: site.team_id,
        backup_id: Some(backup.id),
        site_id: Some(site.id),
        server_id: Some(site.server_id),
        site_name: &site.name,
        domain: &site.domain,
        database_name: "shop",
        restored_name: "shop_restored",
        actor: "Ada",
        status: RestoreStatus::Removed,
        backup_at: at,
        backup_bytes: 6_000_000_i64,
        tables: Some(64),
        rows: Some(1200),
        live_bytes: Some(900_000_000_i64),
        ready_at: Some(at),
    })
    .await?;
    Ok(())
}

async fn page(world: &World, path: &str) -> Value {
    let page = world.app.get(path).acting_as(&world.owner).await;
    page.assert_ok();
    json!(page.assert_inertia().page().props)
}

async fn tab(world: &World) -> Value {
    page(world, &format!("/sites/{}/backups", world.site.public_id)).await["backups"].clone()
}

fn states(tab: &Value) -> Vec<&str> {
    let nights = tab["nights"].as_array().expect("nights");
    nights.iter().map(|night| night["state"].as_str().unwrap()).collect()
}

#[laravel::test(app = local_storage)]
async fn each_night_says_what_happened_or_that_nobody_knows(app: Application) -> laravel::Result<()> {
    use BackupStatus::{Failed, Running, Stopped, Succeeded};
    app.travel_to(at(23, "10:00"));
    let world = World::new(app).await?;
    let site = &world.site;
    let mut plan = planned(&world.team, site, at(14, "12:00"), 30).await?;

    // By hand, before there was a schedule. It is the 12th in Kuala Lumpur and the 11th in UTC.
    backup(site, at(12, "02:00"), Succeeded, None).await?;
    let mut good = backup(site, at(15, "01:13"), Succeeded, None).await?;
    tested(site, &mut good, at(16, "09:00")).await?;
    backup(site, at(16, "01:13"), Failed, Some("First.")).await?;
    backup(site, at(16, "01:24"), Failed, Some("Second.")).await?;
    backup(site, at(18, "01:13"), Failed, Some("First.")).await?;
    backup(site, at(18, "01:24"), Succeeded, None).await?;
    backup(site, at(19, "01:13"), Stopped, Some("A person stopped it.")).await?;
    let gone = backup(site, at(20, "01:13"), Succeeded, None).await?;
    let removed = backups::remove(&world.owner, &Resolver::default(), &gone, true).await?;
    assert!(removed.is_ok());
    backup(site, at(22, "01:13"), Succeeded, None).await?;
    backup(site, at(23, "09:59"), Running, None).await?;

    let shown = tab(&world).await;
    assert_eq!(
        states(&shown),
        [
            "unknown", "unknown", "saved", "unknown", "unknown", "tested", "failed", "missed", "saved", "missed",
            "unknown", "missed", "saved", "running"
        ]
    );
    let nights = &shown["nights"];
    assert_eq!(nights[0]["date"], "2026-12-10");
    assert_eq!(nights[5]["bytes"], 6_000_000);
    assert_eq!(nights[5]["seconds"], 40);
    assert_eq!(
        (&nights[6]["reason"], &nights[6]["failed"]),
        (&json!("Second."), &json!(2))
    );
    assert_eq!((&nights[8]["copies"], &nights[8]["failed"]), (&json!(1), &json!(1)));
    assert_eq!(nights[9]["reason"], "A person stopped it.");
    assert_eq!(nights[10]["reason"], "Someone deleted this copy.");
    assert_eq!(nights[11]["reason"], Value::Null);
    assert_eq!(shown["tests"]["passed"]["at"], json!(at(16, "09:00")));

    // Midnight has passed, and the run of this night is still to come.
    world.app.travel_to(at(24, "00:30"));
    let shown = tab(&world).await;
    assert_eq!(states(&shown)[13], "due");
    assert!(shown["nights"][13]["at"].is_string());

    // The usual time has passed, but the plan itself still has a time for this night.
    world.app.travel_to(at(24, "06:00"));
    update!(plan {
        next_run_at: Some(at(24, "07:00"))
    })
    .await?;
    let shown = tab(&world).await;
    assert_eq!(states(&shown)[13], "due");
    assert_eq!(shown["nights"][13]["at"], json!(at(24, "07:00")));
    update!(plan {
        next_run_at: Some(at(28, "01:00"))
    })
    .await?;
    assert_eq!(states(&tab(&world).await)[13], "missed");

    // What is older than the days to keep was deleted on purpose.
    world.app.travel_to(at(23, "10:00"));
    update!(plan {
        turned_on_at: Some(at(1, "12:00")),
        keep_days: 7_i16
    })
    .await?;
    let shown = tab(&world).await;
    assert_eq!(
        states(&shown)[..5],
        ["unknown", "unknown", "saved", "unknown", "unknown"]
    );
    assert_eq!(shown["nights"][0]["reason"], "Copies this old are not kept.");

    // Without a schedule nothing can be missed.
    update!(plan {
        every: BackupEvery::Off
    })
    .await?;
    assert_eq!(states(&tab(&world).await)[11], "unknown");

    // The team's page says the same in one letter each.
    update!(plan {
        every: BackupEvery::Daily,
        turned_on_at: Some(at(14, "12:00")),
        keep_days: 30_i16
    })
    .await?;
    let team = page(&world, "/backups").await;
    assert_eq!(team["sites"][0]["nights"], "uusuutfmsmumsr");
    assert_eq!(team["nights"]["dates"][13], "2026-12-23");
    assert_eq!(team["nights"]["reasons"], json!(["Second.", "A person stopped it."]));
    assert_eq!(team["sites"][0]["night_reasons"], json!([[6, 0], [9, 1]]));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_copy_says_how_far_it_came_and_what_a_restore_needs(app: Application) -> laravel::Result<()> {
    use BackupStatus::{Failed, Succeeded};
    app.travel_to(at(23, "10:00"));
    let world = World::new(app).await?;
    let site = &world.site;
    let part = async |error: &str| -> laravel::Result<Value> {
        backup(site, at(22, "01:13"), Failed, Some(error)).await?;
        Ok(tab(&world).await["rows"][0]["stopped_at"].clone())
    };
    for (error, expected) in [
        (JobProblem::DumpFailed.message(), json!("database")),
        (JobProblem::TableLocked.message(), json!("database")),
        (JobProblem::UploadRefused.message(), json!("bucket")),
        (JobProblem::UploadFailed.message(), json!("bucket")),
        (JobProblem::TooLarge.message(), json!("bucket")),
        ("The storage connection was removed during the backup.", json!("bucket")),
        (JobProblem::NotStarted.message(), json!("server")),
        (JobProblem::MemoryLimit.message(), Value::Null),
        (JobProblem::Interrupted.message(), Value::Null),
    ] {
        assert_eq!(part(error).await?, expected, "{error}");
    }

    let mut good = backup(site, at(23, "01:13"), Succeeded, None).await?;
    let shown = tab(&world).await;
    assert_eq!(shown["disk"], Value::Null);
    // Four times the file, as much again for PostgreSQL's log, and half a GiB.
    assert_eq!(shown["rows"][0]["room_needed"], 48_000_000 + 512 * 1024 * 1024);

    tested(site, &mut good, at(23, "09:00")).await?;
    // Only the newest reading counts.
    for (time, free) in [
        ("09:53", 50_000_000_000_i64),
        ("09:58", 30_000_000_000),
        ("09:48", 70_000_000_000),
    ] {
        create!(ServerMetric {
            server_id: site.server_id,
            captured_at: at(23, time),
            root_total_bytes: Some(80_000_000_000_i64),
            root_free_bytes: Some(free),
        })
        .await?;
    }
    let shown = tab(&world).await;
    let row = &shown["rows"][0];
    assert_eq!((&row["tested_tables"], &row["tested_rows"]), (&json!(64), &json!(1200)));
    // A restore has seen that the database is larger.
    assert_eq!(row["room_needed"], 1_800_000_000_i64 + 512 * 1024 * 1024);
    assert_eq!(shown["last_good"]["room_needed"], row["room_needed"]);
    assert_eq!(
        (&shown["disk"]["free"], &shown["disk"]["old"]),
        (&json!(30_000_000_000_i64), &json!(false))
    );
    world.app.travel(1.hour());
    assert_eq!(tab(&world).await["disk"]["old"], true);
    Ok(())
}

/// A restore would only end with "Could not connect", so the page says it before.
#[laravel::test(app = local_storage)]
async fn a_copy_names_the_server_that_does_not_answer(app: Application) -> laravel::Result<()> {
    app.travel_to(at(23, "10:00"));
    let world = World::new(app).await?;
    let mut site = Site::find_or_fail(world.site.id).await?;
    backup(&site, at(23, "01:13"), BackupStatus::Succeeded, None).await?;
    let named = async || {
        let tab = tab(&world).await;
        let team = page(&world, "/backups?view=history").await;
        let of = |row: &Value| row["silent_server"].clone();
        [of(&tab["rows"][0]), of(&tab["last_good"]), of(&team["backups"][0])]
    };
    let nobody = [Value::Null, Value::Null, Value::Null];
    assert_eq!(named().await, nobody);

    let mut app_server = Server::find_or_fail(site.server_id).await?;
    let failed_at = laravel::now().timestamp();
    // One reading that did not come says nothing yet.
    for (failures, expected) in [(1, Value::Null), (2, json!(app_server.name))] {
        update!(app_server {
            metrics_failed_at: Some(failed_at),
            metrics_failures: failures
        })
        .await?;
        assert_eq!(named().await, [expected.clone(), expected.clone(), expected]);
    }

    // A restore goes to the server of the database.
    let host = Server::factory()
        .recycle(&world.team)
        .create()
        .role(ServerRole::Database)
        .await?;
    update!(site {
        database: "server",
        database_server_id: Some(host.id)
    })
    .await?;
    assert_eq!(named().await, nobody);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn four_hundred_sites_need_no_more_queries_than_five(app: Application) -> laravel::Result<()> {
    app.travel_to(at(23, "10:00"));
    let world = World::new(app).await?;
    let server = Server::find_or_fail(world.site.server_id).await?;
    let add = async |count: i32| -> laravel::Result<()> {
        let taken = i32::try_from(Site::query().count().await?)?;
        for number in taken..taken + count {
            let site = Site::factory()
                .recycle(&world.team)
                .recycle(&server)
                .create()
                .name(format!("s{number}"))
                .slug(format!("s{number}"))
                .domain(format!("s{number}.example.com"))
                .port(9000 + number)
                .await?;
            create!(SiteDatabase {
                site: &site,
                name: format!("s{number}"),
                username: format!("s{number}")
            })
            .await?;
            planned(&world.team, &site, at(1, "12:00"), 14).await?;
        }
        let (from, to) = (at(9, "12:00"), at(23, "10:00"));
        db::query!(
            "INSERT INTO backups(team_id, site_id, server_id, kind, site_name, domain, database_name, actor, status, trigger, attempt, public_key, bytes, error, started_at, finished_at, created_at, updated_at)
             SELECT team_id, id, server_id, 'database', name, domain, name, 'The schedule', CASE WHEN id % 7 = 0 THEN 'failed' ELSE 'succeeded' END, 'schedule', 1, 'age1example', 5000000,
                CASE WHEN id % 7 = 0 THEN 'The disk is full.' END, night, night, night, night
             FROM sites, generate_series({from}::timestamptz + interval '13 hours', {to}::timestamptz, interval '1 day') night
             WHERE NOT EXISTS (SELECT 1 FROM backups WHERE site_id = sites.id)"
        )
        .statement()
        .await?;
        Ok(())
    };
    let count = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&count);
    db::listen(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    let queries = async |path: &str| {
        let before = count.load(Ordering::SeqCst);
        let props = page(&world, path).await;
        (count.load(Ordering::SeqCst) - before, props)
    };
    let site = format!("/sites/{}/backups", world.site.public_id);

    add(4).await?;
    // The first visit also notes when they were last active.
    page(&world, "/backups").await;
    let (few, _) = queries("/backups").await;
    let (few_on_site, _) = queries(&site).await;
    add(395).await?;
    let (many, props) = queries("/backups").await;
    assert_eq!(many, few);
    assert_eq!(props["sites"].as_array().unwrap().len(), 400);
    assert_eq!(props["nights"]["reasons"], json!(["The disk is full."]));
    let size = props.to_string().len();
    assert!(size < 400_000, "{size} bytes of props");
    assert_eq!(queries(&site).await.0, few_on_site);
    Ok(())
}

/// What the open Backups page asks for while a backup runs.
async fn again(world: &World, since: Timestamp, zone: &str) -> Value {
    let first = world.app.get("/backups").acting_as(&world.owner).await;
    let first = first.assert_inertia().page().clone();
    let answer = world
        .app
        .get("/backups")
        .acting_as(&world.owner)
        .header("x-inertia", "true")
        .header("x-inertia-version", first.version.as_str())
        .header("x-inertia-partial-component", first.component.as_str())
        .header("x-inertia-partial-data", "sites,sites_total,read_at,nights,summary")
        .header("x-sokmo-since", since.to_string())
        .header("x-sokmo-zone", zone)
        .await;
    answer.assert_ok();
    answer.json()
}

#[laravel::test]
async fn a_backup_of_a_removed_site_does_not_stop_the_open_page(app: Application) -> laravel::Result<()> {
    app.travel_to(at(23, "10:00"));
    let world = World::new(app).await?;
    planned(&world.team, &world.site, at(1, "12:00"), 14).await?;
    backup(&world.site, at(22, "01:00"), BackupStatus::Succeeded, None).await?;
    let removed = Site::factory()
        .recycle(&world.team)
        .create()
        .name("removed")
        .domain("removed.example.com")
        .await?;
    let mut left = backup(&removed, at(22, "02:00"), BackupStatus::Failed, None).await?;

    world.app.travel_to(at(23, "11:00"));
    backup(&world.site, at(23, "11:00"), BackupStatus::Running, None).await?;
    // Its row stays without a site, and changes when its storage goes.
    update!(left { site_id: None::<u64> }).await?;
    let props = &again(&world, at(23, "10:59"), ZONE).await["props"];
    assert_eq!(props["sites"].as_array().unwrap().len(), 1);
    assert_eq!(props["sites"][0]["active"], "running");
    Ok(())
}

#[laravel::test]
async fn an_open_page_gets_only_the_sites_with_news(app: Application) -> laravel::Result<()> {
    app.travel_to(at(23, "10:00"));
    let world = World::new(app).await?;
    let quiet = Site::factory()
        .recycle(&world.team)
        .create()
        .name("quiet")
        .domain("quiet.example.com")
        .await?;
    create!(SiteDatabase {
        site: &quiet,
        name: "quiet",
        username: "quiet"
    })
    .await?;
    for site in [&world.site, &quiet] {
        planned(&world.team, site, at(1, "12:00"), 14).await?;
        backup(site, at(22, "01:00"), BackupStatus::Succeeded, None).await?;
    }
    let whole = page(&world, "/backups").await;
    assert_eq!(
        (&whole["nights"]["zone"], &whole["sites_total"]),
        (&json!(ZONE), &json!(2))
    );

    world.app.travel_to(at(23, "11:00"));
    let since = at(23, "10:59");
    let none = again(&world, since, ZONE).await;
    assert_eq!(none["props"]["sites"], json!([]));

    let mut running = backup(&world.site, at(23, "11:00"), BackupStatus::Running, None).await?;
    let one = again(&world, since, ZONE).await;
    let props = &one["props"];
    assert_eq!(props["sites"].as_array().unwrap().len(), 1);
    assert_eq!(props["sites"][0]["id"], json!(world.site.public_id));
    assert_eq!(props["sites"][0]["active"], "running");
    assert!(props["sites"][0]["nights"].as_str().unwrap().ends_with("sr"));
    // The rest stays as the page has it.
    assert_eq!((&props["sites_total"], props.get("nights")), (&json!(2), None));
    assert_eq!(props["summary"], json!({ "next_run_at": at(28, "01:00") }));
    assert_eq!(one["matchPropsOn"], json!(["sites.id"]));

    // An end changes what is in storage, and a reason comes in words.
    update!(running {
        status: BackupStatus::Failed,
        error: Some("The disk is full.".to_owned()),
        finished_at: Some(at(23, "11:00"))
    })
    .await?;
    let ended = again(&world, since, ZONE).await["props"].clone();
    assert_eq!(ended["sites"][0]["night_reasons"], json!([[13, "The disk is full."]]));
    assert_eq!(ended["summary"]["stored_bytes"], whole["summary"]["stored_bytes"]);

    // Every night moves by one when a day begins, so the page gets the whole list.
    world.app.travel_to(at(24, "00:01"));
    let next_day = again(&world, at(23, "23:59"), ZONE).await;
    assert_eq!(next_day["props"]["sites"].as_array().unwrap().len(), 2);
    assert_eq!(next_day["props"]["nights"]["dates"][13], "2026-12-24");
    assert!(next_day.get("mergeProps").is_none());
    Ok(())
}

/// A row that is gone cannot say that it changed.
#[laravel::test]
async fn an_open_page_hears_that_a_backup_was_deleted(app: Application) -> laravel::Result<()> {
    app.travel_to(at(23, "10:00"));
    let world = World::new(app).await?;
    planned(&world.team, &world.site, at(1, "12:00"), 14).await?;
    let mut copy = backup(&world.site, at(22, "01:00"), BackupStatus::Succeeded, None).await?;
    update!(copy {
        storage_connection_id: Some(world.connection.id)
    })
    .await?;
    let whole = page(&world, "/backups").await;
    assert_eq!(whole["summary"]["stored_bytes"], 6_000_000);

    world.app.travel_to(at(23, "11:00"));
    let removed = backups::remove(&world.owner, &Resolver::default(), &copy, true).await?;
    assert!(removed.is_ok());
    let news = again(&world, at(23, "10:59"), ZONE).await["props"].clone();
    assert_eq!(news["sites"][0]["id"], json!(world.site.public_id));
    assert_eq!(news["sites"][0]["last_good_at"], Value::Null);
    assert_eq!(news["summary"]["stored_bytes"], 0);

    world.app.travel_to(at(23, "11:01"));
    let later = again(&world, at(23, "11:01"), ZONE).await["props"].clone();
    assert_eq!(later["sites"], json!([]));
    Ok(())
}

/// Only the time makes a run late: no row changes, also when the scheduler does not run.
#[laravel::test]
async fn an_open_page_hears_that_a_run_did_not_come(app: Application) -> laravel::Result<()> {
    app.travel_to(at(23, "10:00"));
    let world = World::new(app).await?;
    let mut plan = planned(&world.team, &world.site, at(1, "12:00"), 14).await?;
    backup(&world.site, at(23, "01:00"), BackupStatus::Succeeded, None).await?;
    let due = BackupPlan::next_run(BackupEvery::Daily, ZONE, world.site.public_id, at(24, "00:00"))?.unwrap();

    // The scheduler stopped, or it went on to the next night without a backup.
    for (saved, next_run_at) in [(due.minus(1.hour()), due), (due.plus(20.seconds()), at(28, "01:00"))] {
        world.app.travel_to(saved);
        update!(plan {
            next_run_at: Some(next_run_at)
        })
        .await?;
        let ask = async |seconds: i64| {
            let now = due.plus(seconds.seconds());
            world.app.travel_to(now);
            again(&world, now.minus(4.seconds()), ZONE).await["props"]["sites"].clone()
        };
        assert_eq!(ask(14 * 60).await, json!([]));
        let late = ask(15 * 60 + 2).await;
        assert!(late[0]["nights"].as_str().unwrap().ends_with("sm"), "{late}");
        assert_eq!(ask(20 * 60).await, json!([]));
    }
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_site_of_a_newer_version_promises_no_next_copy(app: Application) -> laravel::Result<()> {
    app.travel_to(at(23, "00:10"));
    let world = World::new(app).await?;
    let mut plan = planned(&world.team, &world.site, at(14, "12:00"), 30).await?;
    update!(plan {
        next_run_at: Some(at(23, "01:00"))
    })
    .await?;
    let shown = async || page(&world, "/backups?view=sites").await;
    let before = shown().await;
    assert!(before["sites"][0]["next_run_at"].is_string());
    assert!(before["sites"][0]["nights"].as_str().unwrap().ends_with('d'));
    let late = laravel::now().timestamp();
    let count = async || SiteCoverage::count(world.team.id, late).await;
    assert!(count().await?.next_run_at.is_some());

    let id = world.site.id.cast_signed();
    db::query!("UPDATE sites SET runtime = 'future' WHERE id = {id}")
        .update()
        .await?;
    let after = shown().await;
    assert_eq!(after["sites"][0]["next_run_at"], Value::Null);
    assert!(after["sites"][0]["nights"].as_str().unwrap().ends_with('u'));
    assert!(count().await?.next_run_at.is_none());
    Ok(())
}
