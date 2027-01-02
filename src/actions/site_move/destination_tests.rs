use laravel::db::Json;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

use super::loader_tests::{KEY, live, measure, refused, server};
use super::{Destination, Eligibility, State, load};
use crate::models::{
    BuildsOn, FoundFrontend, KeptDatabase, LoginAccess, Server, ServerMetric, SetupStatus, Site, SiteDatabaseLogin,
    Team, WebServer,
};
use crate::services::recognise::Library;

async fn destination(site: &Site) -> laravel::Result<Destination> {
    let mut answer = load(site).await?;
    assert_eq!(answer.servers.len(), 1, "{answer:?}");
    Ok(answer.servers.pop().unwrap())
}

async fn blocked(site: &Site, why: &str) -> laravel::Result<()> {
    let row = destination(site).await?;
    assert_eq!(row.state, State::DoesNotFit, "{row:?}");
    assert!(!row.suggested);
    assert!(
        row.reason.as_ref().is_some_and(|reason| reason.contains(why)),
        "{row:?}"
    );
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn database_size_needs_a_time_at_most_two_days_ago(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let team = Team::factory().create().await?;
    let site = live(&team).await?;
    let target = server(&team, 2).await?;
    measure(&target, 4_i64 << 30).await?;
    let mut database = site.databases().first_or_fail().await?;
    let boundary = laravel::now().minus(48.hours());
    update!(database {
        measured_at: boundary.timestamp()
    })
    .await?;
    assert!(destination(&site).await?.suggested);
    for measured_at in [Some(boundary.minus(1.seconds()).timestamp()), None::<Timestamp>] {
        update!(database { measured_at }).await?;
        let row = destination(&site).await?;
        assert_eq!(row.state, State::Unknown);
        assert!(!row.suggested);
        assert!(row.reason.unwrap().contains("database size"));
    }
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn the_least_free_space_counts_on_separate_disks(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let site = live(&team).await?;
    let target = server(&team, 2).await?;
    let mut metric = create!(ServerMetric {
        server_id: target.id,
        captured_at: laravel::now(),
        mem_total_bytes: 957_i64 << 20,
        mem_available_bytes: 512_i64 << 20,
        home_same_fs: false,
        root_free_bytes: 2_i64 << 30,
        root_used_percent: 80_i16,
        home_free_bytes: 100_i64 << 30,
        home_used_percent: 90_i16,
    })
    .await?;
    blocked(&site, "disk").await?;
    assert_eq!(destination(&site).await?.free_disk_bytes, Some(2_i64 << 30));
    update!(metric {
        root_free_bytes: 8_i64 << 30,
        home_free_bytes: 1_i64 << 30
    })
    .await?;
    blocked(&site, "disk").await?;
    update!(metric {
        home_free_bytes: None::<i64>
    })
    .await?;
    assert_eq!(destination(&site).await?.state, State::Unknown);
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn the_folder_and_the_accounts_must_be_free_but_not_the_port(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let site = live(&team).await?;
    let target = server(&team, 2).await?;
    measure(&target, 4_i64 << 30).await?;
    let mut other = Site::factory().recycle(&team).recycle(&target).create().await?;
    update!(other {
        name: "archive",
        slug: &site.slug
    })
    .await?;
    blocked(&site, "folder").await?;
    update!(other {
        slug: "archive",
        user_name: site.unix_user()
    })
    .await?;
    blocked(&site, "system user").await?;
    update!(other {
        user_name: "archive",
        database_role: site.database_name()
    })
    .await?;
    blocked(&site, "database name").await?;
    update!(other {
        database_role: site.unix_user()
    })
    .await?;
    blocked(&site, "system user").await?;
    update!(other {
        database_role: "archive",
        port: site.port
    })
    .await?;
    // The first site of every server has the same one.
    assert_ne!(destination(&site).await?.state, State::DoesNotFit);
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn the_agent_must_cover_the_server_the_site_and_the_current_version(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    let mut target = server(&team, 2).await?;
    measure(&target, 4_i64 << 30).await?;
    update!(target {
        web_server: WebServer::Nginx
    })
    .await?;
    blocked(&site, "agent").await?;
    update!(target {
        agent_version: "0.15.0"
    })
    .await?;
    assert!(destination(&site).await?.suggested);
    update!(site {
        queues: vec!["a".repeat(80)]
    })
    .await?;
    blocked(&site, "agent").await?;
    update!(target {
        agent_version: "0.17.0"
    })
    .await?;
    assert!(destination(&site).await?.suggested);
    let mut source = Server::find_or_fail(site.server_id).await?;
    update!(source {
        agent_version: "0.17.1"
    })
    .await?;
    blocked(&site, "agent").await?;
    update!(target {
        agent_version: "0.17.1",
        runs_panel: true
    })
    .await?;
    blocked(&site, "agent").await?;
    update!(target {
        agent_version: "0.23.0"
    })
    .await?;
    assert!(destination(&site).await?.suggested);
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn kept_databases_and_personal_logins_reserve_names_on_their_server(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    let target = server(&team, 2).await?;
    measure(&target, 4_i64 << 30).await?;
    let other = Site::factory().recycle(&team).recycle(&target).create().await?;
    create!(KeptDatabase {
        server_id: target.id,
        name: site.database_name(),
        kind: "postgresql",
        domain: "old.example.com",
    })
    .await?;
    blocked(&site, "database name").await?;
    update!(site {
        database_role: "available",
        environment: format!("{KEY}\nDB_URL=postgres://127.0.0.1/available\n")
    })
    .await?;
    assert!(destination(&site).await?.suggested);
    create!(SiteDatabaseLogin {
        site_id: other.id,
        label: "Reports",
        username: site.unix_user(),
        access: LoginAccess::Read,
    })
    .await?;
    blocked(&site, "system user").await
}

async fn silence(server: &mut Server) -> laravel::Result<()> {
    let mut alerts = server.metric_alerts;
    let now = laravel::now().timestamp();
    for minutes in [60, 30, 0] {
        alerts.missed_agent(now.minus(minutes.minutes()));
    }
    update!(server { metric_alerts: alerts }).await?;
    assert!(server.agent_silent());
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_silent_agent_on_either_server_blocks_the_move(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let site = live(&team).await?;
    let mut target = server(&team, 2).await?;
    measure(&target, 4_i64 << 30).await?;
    silence(&mut target).await?;
    blocked(&site, "Access").await?;
    let mut source = Server::find_or_fail(site.server_id).await?;
    silence(&mut source).await?;
    super::loader_tests::refused(&site, "Access").await
}

#[laravel::test(app = crate::testing::create)]
async fn one_good_ssh_check_does_not_end_an_outage_on_either_server(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let site = live(&team).await?;
    let mut target = server(&team, 2).await?;
    measure(&target, 4_i64 << 30).await?;
    silence(&mut target).await?;
    update!(target {
        down_alerted_at: laravel::now(),
        metrics_failures: 0
    })
    .await?;
    blocked(&site, "Access").await?;
    let mut source = Server::find_or_fail(site.server_id).await?;
    update!(source {
        down_alerted_at: laravel::now(),
        metrics_failures: 0
    })
    .await?;
    super::loader_tests::refused(&site, "recover").await
}

#[laravel::test(app = crate::testing::create)]
async fn restored_copies_reserve_both_possible_names_until_the_switch_is_known(
    _app: Application,
) -> laravel::Result<()> {
    use crate::models::{BackupRestore, RestoreStatus};

    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    let target = server(&team, 2).await?;
    measure(&target, 4_i64 << 30).await?;
    let other = Site::factory().recycle(&team).recycle(&target).create().await?;
    let restored = "shop_restored_20270102_120000";
    let kept = "shop_before_20270102_130000";
    update!(site {
        database_role: restored,
        environment: format!("{KEY}\nDB_URL=postgres://127.0.0.1/{restored}\n")
    })
    .await?;
    let mut restore = create!(BackupRestore {
        team_id: team.id,
        site_id: other.id,
        server_id: target.id,
        site_name: &other.name,
        domain: &other.domain,
        database_name: "shop",
        restored_name: restored,
        actor: "Owner",
        status: RestoreStatus::Ready,
        ready_at: laravel::now(),
        backup_at: laravel::now(),
        backup_bytes: 100_i64,
    })
    .await?;
    blocked(&site, "database name").await?;
    update!(restore {
        status: RestoreStatus::Switching,
        kept_name: kept,
        unsure_since: laravel::now(),
        finished_at: laravel::now()
    })
    .await?;
    blocked(&site, "database name").await?;
    update!(site {
        database_role: kept,
        environment: format!("{KEY}\nDB_URL=postgres://127.0.0.1/{kept}\n")
    })
    .await?;
    blocked(&site, "database name").await?;
    update!(restore {
        status: RestoreStatus::Removed,
        unsure_since: None::<Timestamp>
    })
    .await?;
    assert!(destination(&site).await?.suggested);
    Ok(())
}

/// Nobody can confirm a host key or update an agent during a move, and a key that is taken away has to reach the site.
#[laravel::test(app = crate::testing::create)]
async fn both_servers_must_be_able_to_take_ssh_access_away(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    let mut target = server(&team, 2).await?;
    measure(&target, 20_i64 << 30).await?;
    let mut source = Server::find_or_fail(site.server_id).await?;
    let key = source.host_key.clone();
    assert!(key.is_some());

    update!(source {
        host_key: None::<String>
    })
    .await?;
    refused(&site, "is not confirmed").await?;
    update!(source { host_key: key.clone() }).await?;
    update!(target {
        host_key: None::<String>
    })
    .await?;
    blocked(&site, "is not confirmed").await?;
    update!(target { host_key: key }).await?;

    update!(site {
        setup_status: SetupStatus::Failed
    })
    .await?;
    update!(source {
        agent_version: "0.14.0"
    })
    .await?;
    refused(&site, "did not finish").await?;
    update!(source {
        agent_version: "0.17.0"
    })
    .await?;
    update!(target {
        agent_version: "0.17.0"
    })
    .await?;
    assert!(matches!(load(&site).await?.site, Eligibility::AskOwner { .. }));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn turning_off_new_sites_only_rules_out_the_destination(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let site = live(&team).await?;
    let mut target = server(&team, 2).await?;
    measure(&target, 4_i64 << 30).await?;
    update!(target {
        runs_panel: true,
        agent_version: "0.23.0",
        allow_new_sites: false
    })
    .await?;
    assert!(load(&site).await?.servers.is_empty());
    update!(target { allow_new_sites: true }).await?;
    assert!(destination(&site).await?.suggested);
    update!(target { runs_panel: false }).await?;
    let mut source = Server::find_or_fail(site.server_id).await?;
    update!(source {
        runs_panel: true,
        agent_version: "0.23.0",
        allow_new_sites: false
    })
    .await?;
    assert!(destination(&site).await?.suggested);
    Ok(())
}

fn frontend(library: Library) -> Option<Json<FoundFrontend>> {
    Some(Json(FoundFrontend {
        builds: true,
        library: Some(library),
        ..FoundFrontend::default()
    }))
}

#[laravel::test(app = crate::testing::create)]
async fn the_agent_must_build_a_site_that_its_server_builds(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    let mut target = server(&team, 2).await?;
    measure(&target, 4_i64 << 30).await?;
    update!(site {
        frontend_found: frontend(Library::React)
    })
    .await?;
    assert!(destination(&site).await?.suggested, "GitHub Actions builds it");
    update!(site {
        builds_on: BuildsOn::Server
    })
    .await?;
    blocked(&site, "too old").await?;
    update!(target {
        agent_version: "0.17.0"
    })
    .await?;
    blocked(&site, "too old").await?;
    update!(site {
        frontend_found: Some(Json(FoundFrontend::default()))
    })
    .await?;
    assert!(destination(&site).await?.suggested, "It needs no Node.js");
    update!(site {
        frontend_found: frontend(Library::React)
    })
    .await?;
    update!(target {
        agent_version: "0.19.0"
    })
    .await?;
    assert!(destination(&site).await?.suggested);
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn the_server_needs_the_memory_to_build_the_site(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    let mut target = server(&team, 2).await?;
    measure(&target, 4_i64 << 30).await?;
    update!(target {
        agent_version: "0.19.0"
    })
    .await?;
    update!(site {
        frontend_found: frontend(Library::Vue),
        build_memory_mib: 1024
    })
    .await?;
    assert!(destination(&site).await?.suggested, "GitHub Actions builds it");
    update!(site {
        builds_on: BuildsOn::Server
    })
    .await?;
    blocked(&site, "web-2 can give a build at most 957 MB.").await?;
    // Somebody chose what the server can give.
    update!(site { build_memory_mib: 957 }).await?;
    assert!(destination(&site).await?.suggested);
    update!(site {
        build_memory_mib: None::<i32>
    })
    .await?;
    assert!(destination(&site).await?.suggested, "Nobody knows the memory of web-1");
    for (ago, mib, fits) in [
        (4, None, true),
        (3, Some(957_i64), true),
        (2, Some(990), true),
        (1, Some(1440), false),
        (0, Some(1967), false),
    ] {
        create!(ServerMetric {
            server_id: site.server_id,
            captured_at: laravel::now().minus(ago.minutes()),
            mem_total_bytes: mib.map(|mib| mib << 20),
        })
        .await?;
        if fits {
            assert!(destination(&site).await?.suggested, "{mib:?}");
        } else {
            blocked(&site, "web-2 needs more memory to build shop.").await?;
        }
    }
    for found in [frontend(Library::React), Some(Json(FoundFrontend::default())), None] {
        update!(site { frontend_found: found }).await?;
        assert!(destination(&site).await?.suggested);
    }
    Ok(())
}
