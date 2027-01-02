//! The machine that runs the panel belongs to one team, but the whole panel depends on it.

use crate::support::{self, SignsIn as _};
use app::actions::server_removal;
use app::models::{AuditLog, Runtime, Server, ServerMetric, ServerRole, Site, SiteDatabase, TeamRole};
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

#[laravel::test]
async fn new_sites_can_be_turned_off_and_back_on_without_changing_a_site(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = support::server_with_site(&team, true).await?;
    let site = server.sites().first_or_fail().await?;
    let url = format!("/servers/{}", server.public_id);
    let queue = laravel::queue::fake();
    assert!(server.allow_new_sites);
    for allowed in [false, true] {
        for _ in 0..2 {
            app.put(format!("{url}/new-sites"))
                .acting_as(&owner)
                .json(json!({"allowed":allowed}))
                .await
                .assert_redirect_to(format!("{url}/settings"));
        }
        assert_eq!(Server::find_or_fail(server.id).await?.allow_new_sites, allowed);
        app.get(&url)
            .acting_as(&owner)
            .await
            .assert_inertia()
            .equals("server.new_sites", allowed)
            .equals("sites.0.id", site.public_id);
        let kept = Site::find_or_fail(site.id).await?;
        assert_eq!((kept.server_id, kept.updated_at), (server.id, site.updated_at));
    }
    let logs = AuditLog::query()
        .filter(AuditLog::action.eq("server.update"))
        .order_by(AuditLog::id)
        .get()
        .await?;
    assert_eq!(logs.len(), 2);
    for (entry, allowed) in logs.iter().zip([false, true]) {
        assert_eq!(entry.meta, Some(json!({"server_id": server.id, "new_sites": allowed})));
    }
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test]
async fn only_managers_can_change_new_sites_and_only_on_the_panel_server(app: Application) -> laravel::Result<()> {
    let (admin, team) = support::member(TeamRole::Admin).await?;
    let mut other = Server::factory().recycle(&team).create().await?;
    assert!(other.allow_new_sites);
    for allowed in [false, true] {
        app.put(format!("/servers/{}/new-sites", other.public_id))
            .acting_as(&admin)
            .json(json!({"allowed":allowed}))
            .await
            .assert_status(422)
            .assert_invalid(&["allowed"]);
    }
    let invalid = db::transaction(async |_| update!(other { allow_new_sites: false }).await).await;
    assert!(invalid.is_err());

    let (deployer, another) = support::member(TeamRole::Deployer).await?;
    let mut panel = Server::factory().recycle(&another).create().runs_panel(true).await?;
    let url = format!("/servers/{}/new-sites", panel.public_id);
    let off = json!({"allowed":false});
    app.put(&url).await.assert_redirect_to("/login");
    app.put(&url)
        .acting_as(&admin)
        .json(off.clone())
        .await
        .assert_not_found();
    app.put(&url)
        .acting_as(&deployer)
        .json(off.clone())
        .await
        .assert_forbidden();
    assert!(Server::find_or_fail(panel.id).await?.allow_new_sites);
    update!(panel { runs_panel: false }).await?;
    let own = Server::factory().recycle(&team).create().runs_panel(true).await?;
    let url = format!("/servers/{}/new-sites", own.public_id);
    app.put(&url)
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_invalid(&["allowed"]);
    app.put(&url).acting_as(&admin).json(off).await.assert_redirect();
    assert!(!Server::find_or_fail(own.id).await?.allow_new_sites);
    Ok(())
}

#[laravel::test]
async fn an_open_form_cannot_put_a_site_on_a_server_that_stopped_taking_them(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let mut panel = Server::factory().recycle(&team).create().runs_panel(true).await?;
    let form = || app.get("/sites/create").acting_as(&user);
    form().await.assert_inertia().equals("servers.0.id", panel.public_id);
    update!(panel { allow_new_sites: false }).await?;
    form()
        .await
        .assert_inertia()
        .equals("servers", json!([]))
        .equals("database_servers", json!([]))
        .equals("closed_panel_server", panel.public_id);
    let other = Server::factory().recycle(&team).create().await?;
    form()
        .await
        .assert_inertia()
        .equals("servers.0.id", other.public_id)
        .missing("servers.1");
    let input = json!({
        "server_id":panel.public_id,"name":"shop","domain":"shop.example.com",
        "repository":"acme/shop","branch":"main","runtime":"rust","binary_name":"shop"
    });
    let reply = app.post("/sites").acting_as(&user).json(input.clone()).await;
    reply.assert_status(422).assert_invalid(&["server_id"]);
    assert!(reply.text().contains("New sites are turned off on this server."));
    assert_eq!(Site::query().count().await?, 0);
    queue.assert_nothing_pushed();
    update!(panel { allow_new_sites: true }).await?;
    app.post("/sites").acting_as(&user).json(input).await.assert_redirect();
    assert_eq!(Site::query().first_or_fail().await?.server_id, panel.id);
    Ok(())
}

#[laravel::test]
async fn existing_sites_can_still_deploy_and_change_settings(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        runs_panel: true,
        allow_new_sites: false
    })
    .await?;
    let url = format!("/sites/{}", site.public_id);
    let sha = &releases[0].sha;
    app.post(format!("{url}/deploy"))
        .acting_as(&owner)
        .form([("sha", sha), ("live_sha", sha), ("branch", &site.branch)])
        .await
        .assert_redirect();
    queue.assert_pushed_times::<app::jobs::RunDeployment>(1);
    app.put(format!("{url}/branch"))
        .acting_as(&owner)
        .json(json!({"branch":"next"}))
        .await
        .assert_redirect();
    assert_eq!(Site::find_or_fail(site.id).await?.branch, "next");
    Ok(())
}

#[laravel::test]
async fn existing_sites_can_still_start_backups(app: Application) -> laravel::Result<()> {
    let world = support::backups::World::ready(app).await?;
    let mut server = Server::find_or_fail(world.site.server_id).await?;
    update!(server {
        runs_panel: true,
        allow_new_sites: false
    })
    .await?;
    let backup = world.request().await?;
    assert_eq!(backup.server_id, Some(server.id));
    Ok(())
}

#[laravel::test]
async fn a_closed_servers_sites_still_reserve_names_on_their_database_host(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let panel = Server::factory()
        .recycle(&team)
        .create()
        .runs_panel(true)
        .allow_new_sites(false)
        .await?;
    let host = Server::factory()
        .recycle(&team)
        .for_(Server::project, &panel.project().first_or_fail().await?)
        .create()
        .role(ServerRole::Database)
        .await?;
    let mut site = Site::factory().recycle(&team).recycle(&panel).create().await?;
    update!(site {
        database: "server",
        database_server_id: Some(host.id),
        database_network: Some("private"),
    })
    .await?;
    app.get("/sites/create")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("servers", json!([]))
        .equals("database_servers.0.taken_names", [site.database_name()]);
    Ok(())
}
