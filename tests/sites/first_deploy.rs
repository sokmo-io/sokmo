//! What the page of a site says about its settings before the first deploy.

use app::actions::{baseline, environments};
use app::models::{Runtime, Site, TeamRole};
use laravel::model::update;
use laravel::testing::prelude::*;
use serde_json::Value;

use crate::support;

async fn first_deploy(app: &Application, user: &app::models::User, site: &Site) -> Value {
    let response = app.get(format!("/sites/{}", site.public_id)).acting_as(user).await;
    response
        .assert_inertia()
        .prop("first_deploy")
        .cloned()
        .unwrap_or(Value::Null)
}

#[laravel::test]
async fn only_the_values_from_sokmo_are_called_filled_in(app: Application) -> laravel::Result<()> {
    let (user, team) = support::member(TeamRole::Owner).await?;
    let mut site = Site::factory().recycle(&team).create().runtime(Runtime::Php).await?;
    let environment = environments::add_baseline(&mut site).await?;
    let all: Vec<&str> = baseline::values(&site, None).into_iter().map(|(key, _)| key).collect();

    let seen = first_deploy(&app, &user, &site).await;
    assert_eq!(seen["filled"], json!(all));
    assert_eq!(seen["app_key"], json!(false));
    assert_eq!(seen["first_site"], json!(true));
    assert_eq!(seen["in_database"], json!(true));

    // The login from Sokmo counts, and another one for the same database does not.
    let name = site.database_name();
    for (login, ours) in [("a1".repeat(16), true), ("typed-by-hand".to_owned(), false)] {
        let address = format!("DATABASE_URL=postgres://{name}:{login}@127.0.0.1:5432/{name}\n");
        update!(site {
            environment: format!("{environment}{address}")
        })
        .await?;
        let seen = first_deploy(&app, &user, &site).await;
        let known = seen["filled"].as_array().unwrap().contains(&json!("DATABASE_URL"));
        assert_eq!(known, ours, "{login}");
    }

    let changed = environment.replace("APP_DEBUG=false", "APP_DEBUG=true") + "APP_KEY=base64:a2V5\n";
    update!(site { environment: changed }).await?;
    let seen = first_deploy(&app, &user, &site).await;
    assert!(!seen["filled"].as_array().unwrap().contains(&json!("APP_DEBUG")));
    assert_eq!(seen["filled"].as_array().unwrap().len(), all.len() - 1);
    assert_eq!(seen["app_key"], json!(true));
    Ok(())
}

#[laravel::test]
async fn a_live_site_of_the_same_team_makes_this_a_later_one(app: Application) -> laravel::Result<()> {
    let (user, team) = support::member(TeamRole::Owner).await?;
    let site = Site::factory().recycle(&team).create().await?;
    let (_, other) = support::member(TeamRole::Owner).await?;
    support::site_with_releases(&other, 1).await?;
    assert_eq!(first_deploy(&app, &user, &site).await["first_site"], json!(true));

    let (live, _) = support::site_with_releases(&team, 1).await?;
    assert_eq!(first_deploy(&app, &user, &site).await["first_site"], json!(false));
    assert_eq!(first_deploy(&app, &user, &live).await, Value::Null);
    Ok(())
}
