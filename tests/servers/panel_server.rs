//! The machine that runs the panel belongs to one team, but the whole panel depends on it.

use crate::support::{self, SignsIn as _};
use app::actions::server_removal;
use app::models::{Runtime, Server, ServerMetric, Site, SiteDatabase};
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::prelude::*;

#[laravel::test]
async fn only_one_server_in_all_teams_can_run_the_panel(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    app.post("/servers")
        .acting_as(&owner)
        .json(json!({"name":"web-1","ip_address":"203.0.113.7","provider":"custom","runs_panel":true}))
        .await
        .assert_redirect();
    let mut first = Server::first_where(Server::name.eq("web-1")).await?.unwrap();
    let mut other = Server::factory().create().await?;
    assert_ne!(first.team_id, other.team_id);
    assert!(!first.runs_panel && !other.runs_panel);
    assert!(serde_json::to_value(&first)?.get("runs_panel").is_none());
    update!(first { runs_panel: true }).await?;
    let result = db::transaction(async |_| update!(other { runs_panel: true }).await).await;
    assert!(result.is_err_and(|error| db::is_unique_violation(&error)));
    Ok(())
}

#[laravel::test]
async fn the_panel_server_stays_even_when_empty_or_unreachable(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let mut server = Server::factory().recycle(&team).create().runs_panel(true).await?;
    for failures in [0, 2] {
        update!(server {
            metrics_failures: failures,
            metrics_failed_at: laravel::now().timestamp()
        })
        .await?;
        let reply = app
            .delete(format!("/servers/{}", server.public_id))
            .signed_in_as(&owner)
            .json(json!({"confirmation": server.name}))
            .await;
        reply.assert_status(422).assert_invalid(&["server"]);
        assert!(reply.text().contains("runs the Sokmo panel"), "{}", reply.text());
        app.assert_model_exists(&server).await;
    }
    Ok(())
}

#[laravel::test]
async fn removal_checks_the_locked_server_even_if_it_was_marked_later(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let mut current = server.clone();
    update!(current { runs_panel: true }).await?;
    let error = server_removal::remove(&owner, &server, None, None).await.unwrap_err();
    assert!(error.to_string().contains("runs the Sokmo panel"), "{error}");
    app.assert_model_exists(&server).await;
    Ok(())
}

#[laravel::test(app = super::found_programs::panel)]
async fn the_panel_server_is_never_reused_or_expired_as_a_draft(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    let (mut server, _) = super::found_programs::draft(&app, &owner, "app", "caddy").await?;
    update!(server { runs_panel: true }).await?;
    let (other, _) = super::found_programs::draft(&app, &owner, "app", "caddy").await?;
    assert_ne!(server.id, other.id);
    app.travel(26.hours());
    app::actions::connect::expire_drafts().await?;
    app.assert_model_exists(&server).await;
    app.assert_model_missing(&other).await;
    Ok(())
}

#[laravel::test]
async fn deleting_the_panel_server_directly_returns_the_same_refusal(_app: Application) -> laravel::Result<()> {
    let server = Server::factory().create().runs_panel(true).await?;
    let error = server.delete().await.unwrap_err();
    assert!(error.to_string().contains("cannot be removed."), "{error}");
    Ok(())
}

#[laravel::test]
async fn tuning_and_php_keep_the_same_memory_for_the_panel(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = Server::factory()
        .recycle(&team)
        .create()
        .runs_panel(true)
        .host_key(Some("ssh-ed25519 AAAAexample".to_owned()))
        .ssh_user("sokmo")
        .agent_version(Some("0.23.0".to_owned()))
        .await?;
    create!(ServerMetric {
        server_id: server.id,
        captured_at: laravel::now(),
        mem_total_bytes: Some(1963 * 1024 * 1024),
    })
    .await?;
    let site = Site::factory()
        .recycle(&team)
        .recycle(&server)
        .create()
        .runtime(Runtime::Php)
        .php_version(Some("8.5".to_owned()))
        .await?;

    create!(SiteDatabase {
        site: &site,
        name: "shop",
        username: "shop"
    })
    .await?;
    app.get(format!("/servers/{}/databases", server.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("database_programs.memory.kept", 856)
        .equals("database_programs.memory.panel", json!(null));
    app.get(format!("/servers/{}/tuning", server.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals(
            "tuning.memory",
            json!({
                "total": 1963, "system": 384, "panel": 256, "databases": 256, "two": false, "sites": 1067
            }),
        )
        .equals("tuning.values.database_memory", 256);
    app.get(format!("/sites/{}/php", site.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("php_values.memory.kept", 896)
        .equals("php_values.memory.panel", true);
    Ok(())
}
