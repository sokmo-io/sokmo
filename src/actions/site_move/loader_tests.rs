use laravel::model::{create, update};
use laravel::testing::prelude::*;

use super::{Eligibility, State, load};
use crate::models::{Release, Runtime, Server, ServerMetric, Site, SiteDatabase, SitePhpChange, Team};

pub(super) const KEY: &str = "APP_KEY=base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
const LOCAL: &str = "APP_KEY=base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\nDB_URL=postgres://127.0.0.1/shop\n";

pub(super) async fn server(team: &Team, number: u8) -> laravel::Result<Server> {
    let mut server = Server::factory()
        .recycle(team)
        .create()
        .name(format!("web-{number}"))
        .ip_address(std::net::IpAddr::from([192, 0, 2, number]))
        .await?;
    update!(server {
        ssh_user: sokmo_engine::agent::USER,
        agent_version: "0.14.0",
        host_key: "ssh-ed25519 AAAA",
        postgres_version: 18_i16,
    })
    .await?;
    Ok(server)
}

pub(super) async fn live(team: &Team) -> laravel::Result<Site> {
    let source = server(team, 1).await?;
    let mut site = Site::factory().recycle(team).recycle(&source).create().await?;
    let release = Release::factory().for_(Release::site, &site).create().await?;
    update!(site {
        name: "shop",
        runtime: Runtime::Php,
        php_version: "8.4",
        current_release: &release,
        database: "local",
        database_role: "shop",
        environment: LOCAL,
        database_kind: "postgresql",
    })
    .await?;
    create!(SiteDatabase {
        site_id: site.id,
        name: "shop",
        username: "shop",
        bytes: 100_i64,
        measured_at: laravel::now(),
    })
    .await?;
    Ok(site)
}

pub(super) async fn measure(server: &Server, disk: i64) -> laravel::Result<()> {
    create!(ServerMetric {
        server_id: server.id,
        captured_at: laravel::now(),
        mem_total_bytes: 957_i64 << 20,
        mem_available_bytes: 512_i64 << 20,
        root_free_bytes: disk,
    })
    .await?;
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn installed_php_and_the_new_site_memory_limit_count(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let team = Team::factory().create().await?;
    let site = live(&team).await?;
    let server = server(&team, 2).await?;
    measure(&server, 4_i64 << 30).await?;
    for n in 1..=6 {
        let mut other = Site::factory().recycle(&team).recycle(&server).create().await?;
        update!(other {
            runtime: Runtime::Php,
            php_version: "8.4"
        })
        .await?;
        let answer = load(&site).await?;
        let expected = if n == 6 { State::DoesNotFit } else { State::Fits };
        assert_eq!(answer.servers[0].state, expected);
    }
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn unfinished_changes_and_other_sites_using_the_same_account_block_the_site(
    _app: Application,
) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let site = live(&team).await?;
    create!(SitePhpChange {
        site_id: site.id,
        actor: "Owner",
        from_version: "8.4",
        to_version: "8.5",
    })
    .await?;
    let answer = load(&site).await?;
    assert!(matches!(answer.site, Eligibility::Refused { reason } if reason.contains("finish")));
    let server = Server::find_or_fail(site.server_id).await?;
    let mut neighbour = Site::factory().recycle(&team).recycle(&server).create().await?;
    update!(neighbour {
        user_name: site.unix_user()
    })
    .await?;
    let answer = load(&site).await?;
    assert!(matches!(answer.site, Eligibility::Refused { reason } if reason.contains("shares")));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn the_panel_needs_the_app_key_of_the_server(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    let database = "DB_URL=postgres://127.0.0.1/shop\n";
    update!(site { environment: database }).await?;
    refused(&site, "only on").await?;
    update!(site {
        environment: format!("APP_KEY=${{OTHER}}\n{database}")
    })
    .await?;
    refused(&site, "which app key").await?;
    // The panel took the key of the server, so both have the same.
    update!(site {
        environment: LOCAL,
        app_key_kept_at: laravel::now()
    })
    .await?;
    assert!(matches!(load(&site).await?.site, Eligibility::AskOwner { .. }));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn redis_in_the_sites_settings_also_counts(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    update!(site {
        environment: format!("{LOCAL}QUEUE_CONNECTION=redis\n")
    })
    .await?;
    let answer = load(&site).await?;
    assert!(matches!(answer.site, Eligibility::Refused { reason } if reason.contains("Redis")));
    Ok(())
}

pub(super) async fn refused(site: &Site, why: &str) -> laravel::Result<()> {
    let answer = load(site).await?;
    assert!(answer.servers.is_empty());
    let Eligibility::Refused { reason } = answer.site else {
        panic!("Expected a refusal about {why}");
    };
    assert!(reason.contains(why), "{reason}");
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn the_app_uses_another_database(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    update!(site {
        environment: "DB_URL=postgres://db.example.com/shop\n"
    })
    .await?;
    refused(&site, "another database").await?;
    update!(site { database: "none" }).await?;
    refused(&site, "no database managed by Sokmo").await
}

#[laravel::test(app = crate::testing::create)]
async fn deletion_must_finish_even_without_a_live_release(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    update!(site { removal_begun: true }).await?;
    refused(&site, "Retry deletion").await?;
    update!(site {
        current_release_id: None::<u64>
    })
    .await?;
    refused(&site, "Retry deletion").await
}

#[laravel::test(app = crate::testing::create)]
async fn own_redis_counts_but_laravels_example_does_not(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    update!(site {
        environment: format!("{LOCAL}REDIS_HOST=redis.example.com\n")
    })
    .await?;
    refused(&site, "Redis").await?;
    update!(site {
        environment: format!("{LOCAL}REDIS_HOST=127.0.0.1\nREDIS_PORT=6379\n")
    })
    .await?;
    assert!(matches!(load(&site).await?.site, Eligibility::AskOwner { .. }));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn the_current_server_must_be_understood_and_answer(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let site = live(&team).await?;
    let target = server(&team, 2).await?;
    measure(&target, 4_i64 << 30).await?;
    let mut source = Server::find_or_fail(site.server_id).await?;
    update!(source {
        agent_protocol: i32::try_from(sokmo_engine::agent::PROTOCOL)? + 1
    })
    .await?;
    refused(&site, "panel").await?;
    update!(source {
        agent_protocol: None::<i32>,
        switching_agent: true
    })
    .await?;
    refused(&site, "web-1 is ready").await?;
    update!(source {
        switching_agent: false,
        metrics_failures: 2,
        metrics_failed_at: laravel::now()
    })
    .await?;
    refused(&site, "web-1 does not answer").await?;
    update!(source {
        web_server: crate::models::WebServer::Unknown
    })
    .await?;
    refused(&site, "panel").await
}

#[laravel::test(app = crate::testing::create)]
async fn setup_and_password_repairs_can_wait_without_a_lock(_app: Application) -> laravel::Result<()> {
    use crate::models::{PasswordChangeState, SitePasswordChange};

    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    update!(site {
        setup_waiting_at: laravel::now()
    })
    .await?;
    refused(&site, "setup").await?;
    update!(site {
        setup_waiting_at: None::<laravel::time::Timestamp>
    })
    .await?;
    let mut change = create!(SitePasswordChange {
        site_id: site.id,
        state: PasswordChangeState::Undoing,
        holds_site: false,
        seen_at: laravel::now(),
        error: "Could not change the password.\nCheck the database login."
    })
    .await?;
    refused(&site, "Check the database login").await?;
    update!(change {
        state: PasswordChangeState::Unknown
    })
    .await?;
    refused(&site, "password").await
}
