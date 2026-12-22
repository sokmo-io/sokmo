mod support;

use app::models::{
    AuditLog, Deployment, DeploymentStatus, Membership, Project, Server, ServerRole, Site, SiteDatabase, SiteStatus,
    Team, TeamRole, User,
};
use laravel::model::{create, joined, update};
use laravel::testing::prelude::*;

#[path = "../database/migrations/2026_12_22_000134_create_projects.rs"]
mod migration;

async fn project(team: &Team) -> laravel::Result<Project> {
    create!(Project { team, name: "Shop" }).await
}

#[laravel::test]
async fn existing_teams_and_remote_databases_survive_migration(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let empty = Team::factory().create().await?;
    let host = Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::Database)
        .await?;
    let site = Site::factory()
        .recycle(&team)
        .create()
        .database("server")
        .database_server_id(host.id)
        .database_network("private")
        .await?;
    let database = create!(SiteDatabase {
        site: &site,
        name: "store",
        username: "shop"
    })
    .await?;
    laravel::db::transaction(async |tx| {
        for statement in [
            "DROP TRIGGER default_project ON teams",
            "DROP FUNCTION sokmo_default_project()",
            "ALTER TABLE users DROP COLUMN current_project_id",
            "ALTER TABLE servers DROP COLUMN project_id",
            "DROP TABLE projects",
        ] {
            tx.query(statement).statement().await?;
        }
        migration::migrate(tx).await?;
        let default = Project::resolve(team.id, None).await?;
        assert_eq!(default.name, "Default");
        assert_eq!(Project::for_team(team.id).count().await?, 1);
        assert_eq!(Project::resolve(empty.id, None).await?.name, "Default");
        assert_eq!(Server::find_or_fail(site.server_id).await?.project_id, default.id);
        assert_eq!(Server::find_or_fail(host.id).await?.project_id, default.id);
        let saved = Site::find_or_fail(site.id).await?;
        assert_eq!(saved.database_server_id, Some(host.id));
        assert_eq!(saved.database_network.as_deref(), Some("private"));
        assert_eq!(saved.databases().first_or_fail().await?.id, database.id);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn owners_and_admins_manage_projects_and_record_the_changes(app: Application) -> laravel::Result<()> {
    for role in [TeamRole::Owner, TeamRole::Admin] {
        let (user, team) = support::member(role).await?;
        let default = Project::resolve(team.id, None).await?;
        let original = format!("/projects/{}", default.public_id);
        app.delete(&original)
            .acting_as(&user)
            .json(json!({}))
            .await
            .assert_invalid(&["project"]);
        for name in ["   ", " DEFAULT ", &"a".repeat(61)] {
            app.post("/projects")
                .acting_as(&user)
                .json(json!({"name":name}))
                .await
                .assert_invalid(&["name"]);
        }
        app.post("/projects")
            .acting_as(&user)
            .form([("name", " Shop ")])
            .await
            .assert_redirect_to("/projects");
        let shop = Project::for_team(team.id)
            .filter(Project::name.eq("Shop"))
            .first_or_fail()
            .await?;
        let path = format!("/projects/{}", shop.public_id);
        app.put(&path)
            .acting_as(&user)
            .form([("name", "default")])
            .await
            .assert_invalid(&["name"]);
        app.put(&path)
            .acting_as(&user)
            .form([("name", "Store")])
            .await
            .assert_redirect();
        let server = Server::factory().recycle(&team).create().name("web").await?;
        let site = Site::factory()
            .recycle(&team)
            .for_(Site::server, &server)
            .create()
            .await?;
        create!(SiteDatabase {
            site: &site,
            name: "store",
            username: "shop"
        })
        .await?;
        app.delete(&original)
            .acting_as(&user)
            .json(json!({}))
            .await
            .assert_invalid(&["project"]);
        app.put(format!("/servers/{}/project", server.public_id))
            .acting_as(&user)
            .json(json!({"project_id":shop.public_id}))
            .await
            .assert_redirect();
        assert_eq!(Server::find_or_fail(server.id).await?.project_id, shop.id);
        app.get("/projects")
            .acting_as(&user)
            .await
            .assert_inertia()
            .component("Projects/Index")
            .equals("can_manage", true)
            .has_count("rows", 2)
            .equals("rows.1.name", "Store")
            .equals("rows.1.servers.0.name", "web")
            .equals("rows.1.servers.0.role", "app_database")
            .equals("rows.1.sites", 1)
            .equals("rows.1.databases", 1);
        app.put("/project-switch")
            .acting_as(&user)
            .json(json!({"project_id":default.public_id}))
            .await
            .assert_redirect();
        app.delete(&original).acting_as(&user).await.assert_redirect();
        assert_eq!(User::find_or_fail(user.id).await?.current_project_id, None);
        let entries = AuditLog::query()
            .filter(AuditLog::team_id.eq(team.id))
            .order_by(AuditLog::id)
            .get()
            .await?;
        assert_eq!(
            entries.iter().map(|e| e.action.as_str()).collect::<Vec<_>>(),
            ["project.created", "project.renamed", "server.moved", "project.deleted"]
        );
        let diary = app::http::resources::DiaryEntry::for_team(team.id, entries).await?;
        assert_eq!(diary[0].text, "created the project Shop.");
        assert_eq!(diary[1].text, "renamed the project Shop to Store.");
        assert_eq!(diary[2].text, "moved the server web to Store.");
        assert_eq!(diary[3].text, "deleted the project Default.");
    }
    Ok(())
}

#[laravel::test]
async fn members_can_filter_but_cannot_manage(app: Application) -> laravel::Result<()> {
    for role in [TeamRole::Viewer, TeamRole::Deployer] {
        let (user, team) = support::member(role).await?;
        let shop = project(&team).await?;
        let host = Server::factory().recycle(&team).create().await?;
        let path = format!("/projects/{}", shop.public_id);
        app.get("/projects")
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("can_manage", false)
            .has_count("rows", 2);
        app.post("/projects")
            .acting_as(&user)
            .form([("name", "New")])
            .await
            .assert_forbidden();
        app.put(&path)
            .acting_as(&user)
            .form([("name", "New")])
            .await
            .assert_forbidden();
        app.delete(&path).acting_as(&user).await.assert_forbidden();
        app.put(format!("/servers/{}/project", host.public_id))
            .acting_as(&user)
            .json(json!({"project_id":shop.public_id}))
            .await
            .assert_forbidden();
        app.put("/project-switch")
            .acting_as(&user)
            .json(json!({"project_id":shop.public_id}))
            .await
            .assert_redirect();
        let updated = User::find_or_fail(user.id).await?;
        assert_eq!(updated.current_project_id, Some(shop.id));
        let other = Team::factory().create().await?;
        user.teams().attach((other.id, joined!(Membership { role }))).await?;
        app.post(format!("/teams/{}/switch", other.public_id))
            .acting_as(&updated)
            .await
            .assert_redirect();
        assert_eq!(User::find_or_fail(user.id).await?.current_project_id, None);
    }
    Ok(())
}

#[laravel::test]
async fn projects_and_servers_from_another_team_are_hidden(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let mine = Server::factory().recycle(&team).create().await?;
    let foreign = Server::factory().create().await?;
    let theirs = Project::find_or_fail(foreign.project_id).await?;
    let own = Project::find_or_fail(mine.project_id).await?;
    let path = format!("/projects/{}", theirs.public_id);
    app.put(&path)
        .acting_as(&user)
        .form([("name", "New")])
        .await
        .assert_not_found();
    app.delete(&path).acting_as(&user).await.assert_not_found();
    app.put("/project-switch")
        .acting_as(&user)
        .json(json!({"project_id":theirs.public_id}))
        .await
        .assert_not_found();
    for (server, target) in [(&mine, &theirs), (&foreign, &own)] {
        app.put(format!("/servers/{}/project", server.public_id))
            .acting_as(&user)
            .json(json!({"project_id":target.public_id}))
            .await
            .assert_not_found();
    }
    app.post("/servers")
        .acting_as(&user)
        .json(json!({"name":"web","provider":"custom","ip_address":"203.0.113.10","project_id":theirs.public_id}))
        .await
        .assert_not_found();
    Ok(())
}

#[laravel::test]
async fn a_remote_site_never_crosses_projects_even_during_setup_or_removal(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let shop = project(&team).await?;
    let web = Server::factory().recycle(&team).create().role(ServerRole::App).await?;
    let db = Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::Database)
        .project_id(shop.id)
        .await?;
    let web_id = web.public_id.to_string();
    let db_id = db.public_id.to_string();
    let fields = [
        ("server_id", web_id.as_str()),
        ("database", "server"),
        ("database_server_id", db_id.as_str()),
        ("name", "shop"),
        ("domain", "shop.test"),
        ("repository", "acme/shop"),
        ("branch", "main"),
        ("runtime", "rust"),
        ("binary_name", "shop"),
    ];
    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form(fields)
        .await
        .assert_redirect_back_with_errors(&["database_server_id"]);
    let invalid = app
        .post("/sites")
        .acting_as(&user)
        .json(json!({
            "server_id": web.public_id, "database": "server", "database_server_id": db.public_id,
            "name": "shop", "domain": "shop.test", "repository": "acme/shop", "branch": "main",
            "runtime": "rust", "binary_name": "shop"
        }))
        .await;
    invalid.assert_invalid(&["database_server_id"]);
    assert!(
        invalid
            .json()
            .to_string()
            .contains("Choose a database server in the same project.")
    );
    let default = Project::find_or_fail(web.project_id).await?;
    app.put(format!("/servers/{}/project", db.public_id))
        .acting_as(&user)
        .json(json!({"project_id":default.public_id}))
        .await
        .assert_redirect();
    app.post("/sites").acting_as(&user).form(fields).await.assert_redirect();
    let mut site = Site::first_where(Site::domain.eq("shop.test")).await?.or_abort(404)?;
    assert_eq!(site.database_server_id, Some(db.id));
    assert_eq!(site.database_network, None);
    for phase in 0..3 {
        if phase == 1 {
            update!(site {
                database_network: Some("private")
            })
            .await?;
        }
        if phase == 2 {
            update!(site {
                removing_at: laravel::now()
            })
            .await?;
        }
        for server in [&web, &db] {
            let path = format!("/servers/{}/project", server.public_id);
            let response = app
                .put(&path)
                .acting_as(&user)
                .json(json!({"project_id":shop.public_id}))
                .await;
            response.assert_invalid(&["project_id"]);
            assert!(response.json().to_string().contains("shop"));
            assert_eq!(Server::find_or_fail(server.id).await?.project_id, default.id);
        }
    }
    for i in 1..=4 {
        Site::factory()
            .recycle(&team)
            .for_(Site::server, &web)
            .create()
            .name(format!("store-{i}"))
            .port(8100 + i)
            .database("server")
            .database_server_id(db.id)
            .await?;
    }
    let path = format!("/servers/{}/project", db.public_id);
    let response = app
        .put(&path)
        .acting_as(&user)
        .json(json!({"project_id":shop.public_id}))
        .await;
    assert!(
        response
            .json()
            .to_string()
            .contains("shop, store-1, store-2 and 2 others")
    );
    app.put(&path)
        .acting_as(&user)
        .json(json!({"project_id":default.public_id}))
        .await
        .assert_redirect();
    Ok(())
}

#[laravel::test]
async fn a_selection_filters_lists_and_counts_but_not_the_header_or_details(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let shop = project(&team).await?;
    let web = Server::factory().recycle(&team).create().project_id(shop.id).await?;
    let site = Site::factory().recycle(&team).for_(Site::server, &web).create().await?;
    let other = Site::factory().recycle(&team).create().status(SiteStatus::Down).await?;
    for site in [&site, &other] {
        Deployment::factory()
            .recycle(&team)
            .recycle(site)
            .create()
            .status(DeploymentStatus::Succeeded)
            .await?;
    }
    Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::Database)
        .await?;
    app.put("/project-switch")
        .acting_as(&user)
        .json(json!({"project_id":shop.public_id}))
        .await
        .assert_redirect();
    let current = User::find_or_fail(user.id).await?;
    app.get("/")
        .acting_as(&current)
        .await
        .assert_inertia()
        .equals("current_project", shop.public_id)
        .has_count("projects", 2)
        .equals("summary.servers_total", 1)
        .equals("summary.sites_total", 1)
        .equals("summary.deploys_today", 1)
        .equals("deploys_per_day.13.succeeded", 1)
        .equals("counts.sites_down", 0)
        .equals("fleet.counts.sites_down", 1)
        .has_count("servers", 1);
    app.get("/servers")
        .acting_as(&current)
        .await
        .assert_inertia()
        .has_count("servers", 1)
        .equals("servers.0.id", web.public_id);
    app.get("/sites")
        .acting_as(&current)
        .await
        .assert_inertia()
        .has_count("sites", 1)
        .equals("sites.0.id", site.public_id);
    app.get("/sites/create")
        .acting_as(&current)
        .await
        .assert_inertia()
        .has_count("servers", 1)
        .has_count("database_servers", 0);
    app.get("/servers/create")
        .acting_as(&current)
        .await
        .assert_inertia()
        .equals("current_project", shop.public_id);
    app.get(format!("/deployments?site={}", other.public_id))
        .acting_as(&current)
        .await
        .assert_inertia()
        .has_count("deployments", 1)
        .equals("deployments.0.site.id", other.public_id)
        .equals("filters.site", other.public_id);
    app.get("/deployments")
        .acting_as(&current)
        .await
        .assert_inertia()
        .has_count("deployments", 1)
        .equals("deployments.0.site.id", site.public_id);
    app.get(format!("/sites/{}", other.public_id))
        .acting_as(&current)
        .await
        .assert_ok();
    app.get(format!(
        "/servers/{}",
        support::server_public_id(other.server_id).await?
    ))
    .acting_as(&current)
    .await
    .assert_ok();
    app.put("/project-switch")
        .acting_as(&current)
        .json(json!({"project_id":null}))
        .await
        .assert_redirect();
    assert_eq!(User::find_or_fail(user.id).await?.current_project_id, None);
    Ok(())
}
