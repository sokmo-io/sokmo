use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use sokmo_engine::php::extensions::PhpExtensions;

use super::loader_tests::{KEY, live, refused};
use super::{Eligibility, load};
use crate::models::{ChosenExtensions, RedisChangeKind, RedisPlaces, RedisStep, SiteRedisChange, Team};

#[laravel::test(app = crate::testing::create)]
async fn the_local_database_must_be_confirmed(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    for environment in [
        "",
        "REPORTS_URL=postgres://db.example.com/orders\nDB_URL=\"${REPORTS_URL}\"\n",
        "DB_HOST=127.0.0.1\nDB_DATABASE=shop\nDB_URL=\"${DATABASE_URL}\"\n",
        "DATABASE_URL=postgres://db.example.com/orders\n",
        "DATABASE_URL=postgres://db.example.com/orders\nDB_URL=postgres://127.0.0.1/shop\n",
        "DATABASE_URL=${REPORTS_URL}\nDB_URL=postgres://127.0.0.1/shop\n",
    ] {
        update!(site { environment }).await?;
        refused(&site, "check the database settings first").await?;
    }
    update!(site {
        environment: format!("{KEY}\nDATABASE_URL=postgres://127.0.0.1/shop\nDB_URL=\"${{DATABASE_URL}}\"\n")
    })
    .await?;
    assert!(matches!(load(&site).await?.site, Eligibility::AskOwner { .. }));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn db_url_cannot_hide_another_or_uncertain_database(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    let url = "DB_URL=postgres://127.0.0.1/shop\nDB_CONNECTION=pgsql\n";
    let reason = "shop may use another database. Please check the database settings first.";
    for parts in [
        "DB_HOST=db.example.com\nDB_DATABASE=orders",
        "DATABASE_URL=postgres://127.0.0.1/shop\nDB_HOST=db.example.com\nDB_DATABASE=shop",
        "DB_HOST=127.0.0.1\nDB_DATABASE=orders",
        "DB_PORT=invalid\nDB_DATABASE=shop",
        "DB_HOST=127.0.0.1",
    ] {
        update!(site {
            environment: format!("{KEY}\n{url}{parts}\n")
        })
        .await?;
        refused(&site, reason).await?;
    }
    for settings in [
        "DB_HOST=localhost\nDB_DATABASE=shop",
        "DATABASE_URL=postgres://127.0.0.1/shop",
    ] {
        update!(site {
            environment: format!("{KEY}\n{url}{settings}\n")
        })
        .await?;
        assert!(matches!(load(&site).await?.site, Eligibility::AskOwner { .. }));
    }
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_failed_environment_change_blocks_a_move(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    update!(site {
        environment_error: "The server did not answer. Try again."
    })
    .await?;
    refused(&site, "Environment").await
}

#[laravel::test(app = crate::testing::create)]
async fn even_a_change_of_app_name_must_reach_the_running_app(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    update!(site {
        environment_changes: vec!["APP_NAME".to_owned()]
    })
    .await?;
    refused(&site, "Restart").await
}

#[laravel::test(app = crate::testing::create)]
async fn saved_settings_before_the_first_release_need_a_deploy(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    update!(site {
        current_release_id: None::<u64>,
        environment_changes: vec!["APP_NAME".to_owned()]
    })
    .await?;
    refused(&site, "Deploy shop on web-1 first so it has a live release.").await
}

#[laravel::test(app = crate::testing::create)]
async fn a_failed_deletion_must_be_known_not_to_have_started(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    update!(site {
        removal_error: "The server did not answer. Check the site."
    })
    .await?;
    refused(&site, "deletion").await?;
    update!(site { removal_begun: false }).await?;
    assert!(matches!(load(&site).await?.site, Eligibility::AskOwner { .. }));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_shared_account_still_matters_after_the_other_site_is_gone(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    update!(site {
        shared_with: laravel::str::Uuid::new_v4()
    })
    .await?;
    refused(&site, "shared account").await
}

#[laravel::test(app = crate::testing::create)]
async fn extra_php_extensions_cannot_move(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let mut site = live(&team).await?;
    let chosen = ChosenExtensions {
        on: PhpExtensions::of(["imagick"]).unwrap(),
        until: None,
    };
    update!(site {
        php_extensions: Json(chosen)
    })
    .await?;
    refused(&site, "PHP extensions").await
}

#[laravel::test(app = crate::testing::create)]
async fn redis_waiting_for_setup_blocks_a_move(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let site = live(&team).await?;
    let mut change = create!(SiteRedisChange {
        site_id: site.id,
        actor: "Owner",
        kind: RedisChangeKind::Add,
        limit_mb: 64,
        places: Json(RedisPlaces::default()),
        replaces: Json(Vec::new()),
        step: RedisStep::Setup,
    })
    .await?;
    refused(&site, "Redis").await?;
    update!(change {
        step: RedisStep::Server
    })
    .await?;
    refused(&site, "Redis").await
}

#[laravel::test(app = crate::testing::create)]
async fn deletion_started_after_the_caller_read_the_site(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let site = live(&team).await?;
    let mut current = site.clone();
    update!(current {
        removing_at: laravel::now()
    })
    .await?;
    refused(&site, "finish").await
}

#[laravel::test(app = crate::testing::create)]
async fn a_site_that_disappeared_needs_a_reload(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let site = live(&team).await?;
    site.clone().delete().await?;
    assert!(load(&site).await.unwrap_err().to_string().contains("Reload the site"));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_build_place_that_only_a_newer_panel_knows_blocks_a_move(_app: Application) -> laravel::Result<()> {
    let team = Team::factory().create().await?;
    let site = live(&team).await?;
    let id = i64::try_from(site.id)?;
    db::query!("UPDATE sites SET builds_on = 'cloud' WHERE id = {id}")
        .update()
        .await?;
    refused(&site, "Update the panel").await
}
