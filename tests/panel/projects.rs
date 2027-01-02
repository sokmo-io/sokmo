use crate::support;

use app::models::{
    AuditLog, Deployment, DeploymentStatus, Membership, Project, Server, ServerRole, ServerStatus, Site, SiteDatabase,
    SiteStatus, Team, TeamRole, User,
};
use laravel::model::{create, joined, update};
use laravel::str::Uuid;
use laravel::testing::TestRequest;
use laravel::testing::prelude::*;
use serde_json::Value;

#[path = "../../database/migrations/2026_12_22_000134_create_projects.rs"]
mod migration;
#[path = "../../database/migrations/2026_12_22_000200_give_sites_a_project.rs"]
mod site_migration;

/// Moves through the app, as the pages do. `kind` is `servers` or `sites`.
fn move_to(app: &Application, user: &User, kind: &str, ids: &[Uuid], project: &Project) -> TestRequest {
    app.put(format!("/{}-projects", kind.trim_end_matches('s')))
        .acting_as(user)
        .json(json!({ kind: ids, "project_id": project.public_id }))
}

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
            "ALTER TABLE sites DROP COLUMN project_id",
            "ALTER TABLE team_user DROP COLUMN projects_hint_hidden_at",
            "ALTER TABLE servers DROP COLUMN project_id",
            "DROP TABLE projects",
        ] {
            tx.query(statement).statement().await?;
        }
        migration::migrate(tx).await?;
        site_migration::migrate(tx).await?;
        let default = Project::resolve(team.id, None).await?;
        assert_eq!(default.name, "Default");
        assert_eq!(Project::for_team(team.id).count().await?, 1);
        assert_eq!(Project::resolve(empty.id, None).await?.name, "Default");
        assert_eq!(Server::find_or_fail(site.server_id).await?.project_id, default.id);
        assert_eq!(Server::find_or_fail(host.id).await?.project_id, default.id);
        let saved = Site::find_or_fail(site.id).await?;
        assert_eq!(saved.project_id, default.id);
        assert_eq!(saved.database_server_id, Some(host.id));
        assert_eq!(saved.database_network.as_deref(), Some("private"));
        assert_eq!(saved.databases().first_or_fail().await?.id, database.id);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn the_diary_links_to_a_site_for_every_access_with_an_ssh_key(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let site = Site::factory()
        .recycle(&team)
        .create()
        .domain("shop.example.com")
        .await?;
    for action in [
        "ssh_access.grant",
        "ssh_access.revoke",
        "ssh_key.delete",
        "ssh_key.create",
    ] {
        AuditLog::user(&user, action, &site.domain, "succeeded", None).await?;
    }
    let page = format!("/sites/{}", site.public_id);
    app.get("/audit")
        .acting_as(&user)
        .await
        .assert_inertia()
        // The target of this one is the name of the key.
        .equals("entries.0.action", "ssh_key.create")
        .equals("entries.0.target_url", Value::Null)
        .equals("entries.1.target_url", &page)
        .equals("entries.2.target_url", &page)
        .equals("entries.3.target_url", &page)
        .etc();
    Ok(())
}

#[laravel::test]
async fn a_project_named_like_a_site_does_not_link_to_it_in_the_diary(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let site = Site::factory()
        .recycle(&team)
        .create()
        .domain("shop.example.com")
        .await?;
    let deploy = Deployment::factory().recycle(&team).recycle(&site).create().await?;
    AuditLog::user(
        &user,
        "deploy",
        &site.domain,
        "succeeded",
        Some(json!({ "deployment_id": deploy.id })),
    )
    .await?;
    deploy.delete().await?;
    app.post("/projects")
        .acting_as(&user)
        .form([("name", site.domain.as_str())])
        .await
        .assert_redirect();

    app.get("/audit")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("entries.0.action", "project.created")
        .equals("entries.0.target", &site.domain)
        .equals("entries.0.target_url", Value::Null)
        .equals("entries.1.action", "deploy")
        .equals("entries.1.target_url", format!("/sites/{}", site.public_id))
        .etc();

    Ok(())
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
        let created = app.post("/projects").acting_as(&user).form([("name", " Shop ")]).await;
        let shop = Project::for_team(team.id)
            .filter(Project::name.eq("Shop"))
            .first_or_fail()
            .await?;
        let path = format!("/projects/{}", shop.public_id);
        created.assert_redirect_to(&path);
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
        move_to(&app, &user, "servers", &[server.public_id], &shop)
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
        app.delete(&original).acting_as(&user).await.assert_redirect();
        let entries = AuditLog::query()
            .filter(AuditLog::team_id.eq(team.id))
            .order_by(AuditLog::id)
            .get()
            .await?;
        assert_eq!(
            entries.iter().map(|e| e.action.as_str()).collect::<Vec<_>>(),
            ["project.created", "project.renamed", "server.moved", "project.deleted"]
        );
        let diary = app::http::resources::DiaryEntry::for_team(team.id, entries, true).await?;
        assert_eq!(diary[0].text, "created the project Shop.");
        assert_eq!(diary[1].text, "renamed the project Shop to Store.");
        assert_eq!(diary[2].text, "moved the server web and 1 site to Store.");
        assert_eq!(diary[3].text, "deleted the project Default.");
    }
    Ok(())
}

#[laravel::test]
async fn members_can_look_but_cannot_manage(app: Application) -> laravel::Result<()> {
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
        move_to(&app, &user, "servers", &[host.public_id], &shop)
            .await
            .assert_forbidden();
        let site = Site::factory()
            .recycle(&team)
            .for_(Site::server, &host)
            .create()
            .await?;
        move_to(&app, &user, "sites", &[site.public_id], &shop)
            .await
            .assert_forbidden();
        app.get(&path)
            .acting_as(&user)
            .await
            .assert_inertia()
            .component("Projects/Show")
            .equals("project.name", "Shop");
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
    app.get(&path).acting_as(&user).await.assert_not_found();
    let site = Site::factory()
        .recycle(&team)
        .for_(Site::server, &mine)
        .create()
        .await?;
    let their_site = Site::factory().create().await?;
    for (kind, mine, foreign) in [
        ("servers", mine.public_id, foreign.public_id),
        ("sites", site.public_id, their_site.public_id),
    ] {
        // The same answer as for a project or a server that does not exist.
        let unknown = Uuid::max();
        let missing = app
            .put(format!("/{}-projects", kind.trim_end_matches('s')))
            .acting_as(&user)
            .json(json!({ kind: [mine], "project_id": unknown }))
            .await;
        let hidden = move_to(&app, &user, kind, &[mine], &theirs).await;
        hidden.assert_invalid(&["project_id"]);
        assert_eq!(hidden.json(), missing.json());
        move_to(&app, &user, kind, &[mine, foreign], &own)
            .await
            .assert_not_found();
        move_to(&app, &user, kind, &[unknown], &own).await.assert_not_found();
        move_to(&app, &user, kind, &[], &own).await.assert_invalid(&[kind]);
    }
    assert_eq!(
        Site::find_or_fail(their_site.id).await?.project_id,
        their_site.project_id
    );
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
    move_to(&app, &user, "servers", &[db.public_id], &default)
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
        for (server, linked) in [(&web, &db), (&db, &web)] {
            let response = move_to(&app, &user, "servers", &[server.public_id], &shop).await;
            response.assert_invalid(&["servers"]);
            assert!(
                response
                    .json()
                    .to_string()
                    .contains(&format!("Move {} too.", linked.name))
            );
            assert_eq!(Server::find_or_fail(server.id).await?.project_id, default.id);
        }
    }
    move_to(&app, &user, "servers", &[db.public_id], &default)
        .await
        .assert_redirect();
    move_to(&app, &user, "servers", &[web.public_id, db.public_id], &shop)
        .await
        .assert_redirect();
    for server in [&web, &db] {
        assert_eq!(Server::find_or_fail(server.id).await?.project_id, shop.id);
    }
    assert_eq!(Site::find_or_fail(site.id).await?.project_id, shop.id);
    Ok(())
}

#[laravel::test]
async fn a_move_names_every_linked_server_that_is_missing(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let shop = project(&team).await?;
    let mut servers = Vec::new();
    for (name, role) in [
        ("web-1", ServerRole::App),
        ("web-2", ServerRole::App),
        ("db-1", ServerRole::Database),
        ("db-2", ServerRole::Database),
        ("alone", ServerRole::AppDatabase),
    ] {
        servers.push(Server::factory().recycle(&team).create().name(name).role(role).await?);
    }
    // web-1 needs db-1, which web-2 uses too, and web-2 needs db-2.
    for (web, db) in [(0, 2), (1, 2), (1, 3)] {
        Site::factory()
            .recycle(&team)
            .for_(Site::server, &servers[web])
            .create()
            .database("server")
            .database_server_id(servers[db].id)
            .await?;
    }
    app.put("/server-projects")
        .acting_as(&user)
        .from("/servers")
        .form([
            ("servers[0]", servers[0].public_id.to_string()),
            ("project_id", shop.public_id.to_string()),
        ])
        .follow_redirects()
        .await
        .assert_inertia()
        .component("Servers/Index")
        .equals(
            "errors.servers",
            "Sites and their databases stay in one project. Move db-1, db-2, web-2 too.",
        )
        .flash(
            "linked_servers",
            json!([
                { "id": servers[2].public_id, "name": "db-1" },
                { "id": servers[3].public_id, "name": "db-2" },
                { "id": servers[1].public_id, "name": "web-2" },
            ]),
        );

    let all: Vec<_> = servers[..4].iter().map(|server| server.public_id).collect();
    move_to(&app, &user, "servers", &all, &shop).await.assert_redirect();
    assert_eq!(Server::in_project(team.id, Some(shop.id)).count().await?, 4);
    assert_eq!(Site::in_project(team.id, Some(shop.id)).count().await?, 3);

    let entry = AuditLog::first_where(AuditLog::action.eq("server.moved"))
        .await?
        .or_abort(404)?;
    assert_eq!(entry.target, "4 servers");
    let diary = app::http::resources::DiaryEntry::for_team(team.id, vec![entry], true).await?;
    assert_eq!(diary[0].text, "moved 4 servers and 3 sites to Shop.");
    app.get("/audit?q=web-2")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("entries", 1)
        .equals("entries.0.meta.project", "Shop")
        .has_count("entries.0.meta.names", 4);
    Ok(())
}

#[laravel::test]
async fn sites_follow_their_server_unless_they_have_their_own_project(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let shop = project(&team).await?;
    let web = Server::factory().recycle(&team).create().name("web").await?;
    let default = Project::find_or_fail(web.project_id).await?;
    let follows = Site::factory().recycle(&team).for_(Site::server, &web).create().await?;
    let stays = Site::factory()
        .recycle(&team)
        .for_(Site::server, &web)
        .create()
        .domain("client.example.com")
        .await?;
    assert_eq!(follows.project_id, default.id);

    // A new project made by the move itself.
    app.put("/site-projects")
        .acting_as(&user)
        .json(json!({"sites": [stays.public_id], "project_name": "shop"}))
        .await
        .assert_invalid(&["project_name"]);
    app.put("/site-projects")
        .acting_as(&user)
        .json(json!({"sites": [stays.public_id]}))
        .await
        .assert_invalid(&["project_name"]);
    app.put("/site-projects")
        .acting_as(&user)
        .json(json!({"sites": [stays.public_id, stays.public_id], "project_name": " Client "}))
        .await
        .assert_redirect();
    let client = Project::for_team(team.id)
        .filter(Project::name.eq("Client"))
        .first_or_fail()
        .await?;
    assert_eq!(Site::find_or_fail(stays.id).await?.project_id, client.id);
    assert_eq!(Server::find_or_fail(web.id).await?.project_id, default.id);

    move_to(&app, &user, "servers", &[web.public_id], &shop)
        .await
        .assert_redirect();
    assert_eq!(Site::find_or_fail(follows.id).await?.project_id, shop.id);
    assert_eq!(Site::find_or_fail(stays.id).await?.project_id, client.id);

    // Nothing to do is not a line in the diary.
    move_to(&app, &user, "sites", &[stays.public_id], &client)
        .await
        .assert_redirect();
    let entries = AuditLog::query().order_by(AuditLog::id).get().await?;
    let diary = app::http::resources::DiaryEntry::for_team(team.id, entries, true).await?;
    assert_eq!(
        diary.iter().map(|entry| entry.text.as_str()).collect::<Vec<_>>(),
        [
            "created the project Client.",
            "moved the site client.example.com to Client.",
            "moved the server web and 1 site to Shop.",
        ]
    );

    // A project with only sites cannot be deleted either.
    app.delete(format!("/projects/{}", client.public_id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid(&["project"]);
    move_to(&app, &user, "sites", &[stays.public_id], &shop)
        .await
        .assert_redirect();
    app.delete(format!("/projects/{}", client.public_id))
        .acting_as(&user)
        .await
        .assert_redirect_to("/projects");
    Ok(())
}

#[laravel::test]
async fn a_new_site_takes_its_servers_project_or_the_chosen_one(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let shop = project(&team).await?;
    let web = Server::factory().recycle(&team).create().project_id(shop.id).await?;
    let default = Project::for_team(team.id)
        .filter(Project::name.eq("Default"))
        .first_or_fail()
        .await?;
    let theirs = Project::resolve(Team::factory().create().await?.id, None).await?;
    let fields = |name: &str, project: Option<Uuid>| {
        json!({
            "server_id": web.public_id, "name": name, "domain": format!("{name}.example.com"),
            "repository": "acme/shop", "branch": "main", "runtime": "rust", "binary_name": "shop", "project_id": project
        })
    };
    for (name, chosen, expected) in [("one", None, shop.id), ("two", Some(default.public_id), default.id)] {
        app.post("/sites")
            .acting_as(&user)
            .json(fields(name, chosen))
            .await
            .assert_redirect();
        let site = Site::first_where(Site::name.eq(name)).await?.or_abort(404)?;
        assert_eq!(site.project_id, expected);
    }
    app.post("/sites")
        .acting_as(&user)
        .json(fields("three", Some(theirs.public_id)))
        .await
        .assert_invalid(&["project_id"]);

    let site = Site::first_where(Site::name.eq("one")).await?.or_abort(404)?;
    let path = format!("/sites/{}", site.public_id);
    app.get(&path)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("site.project_id", shop.public_id);
    app.put(&path)
        .acting_as(&user)
        .json(json!({"project_id": theirs.public_id}))
        .await
        .assert_invalid(&["project_id"]);
    app.put(&path)
        .acting_as(&user)
        .json(json!({"project_id": default.public_id}))
        .await
        .assert_redirect();
    assert_eq!(Site::find_or_fail(site.id).await?.project_id, default.id);
    assert_eq!(
        AuditLog::query()
            .filter(AuditLog::action.eq("site.moved"))
            .count()
            .await?,
        1
    );
    Ok(())
}

/// Two servers and three sites: `shared` runs on Shop's server but is for Default.
#[laravel::test]
async fn the_address_filters_pages_by_the_sites_own_project(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let shop = project(&team).await?;
    let web = Server::factory().recycle(&team).create().project_id(shop.id).await?;
    let site = Site::factory().recycle(&team).for_(Site::server, &web).create().await?;
    let other = Site::factory().recycle(&team).create().status(SiteStatus::Down).await?;
    let default = Project::find_or_fail(other.project_id).await?;
    let shared = Site::factory()
        .recycle(&team)
        .for_(Site::server, &web)
        .create()
        .project_id(default.id)
        .await?;
    for site in [&site, &other, &shared] {
        Deployment::factory()
            .recycle(&team)
            .recycle(site)
            .create()
            .status(DeploymentStatus::Succeeded)
            .await?;
    }
    let get = |path: String| app.get(path).acting_as(&user);
    let shop_id = shop.public_id;

    get(format!("/?project={shop_id}"))
        .await
        .assert_inertia()
        .equals("project.name", "Shop")
        .equals("summary.servers.total", 1)
        .equals("summary.sites.up", 1)
        .equals("deploys_per_day.13.succeeded", 1)
        .equals("summary.sites.down", 0)
        .equals("fleet.counts.sites_down", 1)
        .has_count("servers", 1)
        .has_count("sites", 1);
    // Default's own server, and the one that also runs a site of it.
    get(format!("/?project={}", default.public_id))
        .await
        .assert_inertia()
        .equals("summary.servers.total", 2)
        .equals("summary.sites.up", 1)
        .equals("summary.sites.down", 1)
        .equals("deploys_per_day.13.succeeded", 2);
    get(format!("/servers?project={shop_id}"))
        .await
        .assert_inertia()
        .has_count("servers", 1)
        .equals("servers.0.id", web.public_id)
        .equals("sites_total", 2)
        .has_count("sites", 2);
    get(format!("/sites?project={shop_id}"))
        .await
        .assert_inertia()
        .equals("project.id", shop_id)
        .has_count("sites", 1)
        .equals("sites.0.id", site.public_id);
    get(format!("/projects/{shop_id}"))
        .await
        .assert_inertia()
        .equals("deployments.0.repository", site.repository.as_str())
        .missing("deployments.0.serving");
    let deploy = Deployment::first_where(Deployment::site_id.eq(site.id))
        .await?
        .or_abort(404)?;
    let mut served = site.clone();
    update!(served {
        current_release_id: deploy.release_id
    })
    .await?;
    get(format!("/projects/{shop_id}"))
        .await
        .assert_inertia()
        .equals("deployments.0.serving", true);
    get(format!("/deployments?project={shop_id}"))
        .await
        .assert_inertia()
        .equals("project.id", shop_id)
        .has_count("deployments", 1)
        .equals("deployments.0.site.id", site.public_id);
    // The site wins over a project it is not in.
    get(format!("/deployments?project={shop_id}&site={}", other.public_id))
        .await
        .assert_inertia()
        .equals("project", Value::Null)
        .has_count("deployments", 1)
        .equals("deployments.0.site.id", other.public_id);

    let theirs = Project::resolve(Team::factory().create().await?.id, None).await?;
    for unknown in [theirs.public_id.to_string(), Uuid::max().to_string(), "shop".into()] {
        for (path, list, count) in [
            ("/sites", "sites", 3),
            ("/servers", "servers", 2),
            ("/", "servers", 2),
            ("/deployments", "deployments", 3),
        ] {
            get(format!("{path}?project={unknown}"))
                .await
                .assert_inertia()
                .equals("project", Value::Null)
                .has_count(list, count);
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_project_page_puts_its_problems_first(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let shop = project(&team).await?;
    let own = Server::factory()
        .recycle(&team)
        .create()
        .name("own")
        .project_id(shop.id)
        .await?;
    let shared = Server::factory().recycle(&team).create().name("shared").await?;
    let sites = [
        ("fine", &own, SiteStatus::Up),
        ("broken", &own, SiteStatus::Down),
        ("lost-1", &shared, SiteStatus::Down),
        ("lost-2", &shared, SiteStatus::Up),
    ];
    for (name, server, status) in sites {
        Site::factory()
            .recycle(&team)
            .for_(Site::server, server)
            .create()
            .name(name)
            .status(status)
            .project_id(shop.id)
            .await?;
    }
    Site::factory()
        .recycle(&team)
        .for_(Site::server, &shared)
        .create()
        .await?;
    let path = format!("/projects/{}", shop.public_id);
    let page = app.get(&path).acting_as(&user).await;
    page.assert_inertia()
        .equals("counts.sites_down", 2)
        .has_count("servers", 2)
        .equals("servers.0.name", "own")
        .missing("servers.0.project")
        .equals("servers.1.project", "Default")
        .equals("servers.1.sites", 2)
        .has_count("sites", 4)
        .equals("sites.0.name", "broken")
        .has_count("site_problems", 2)
        .equals("site_problems_total", 2);

    let mut shared = shared;
    update!(shared {
        metrics_failures: 3,
        metrics_failed_at: laravel::now(),
        status: ServerStatus::Ready
    })
    .await?;
    app.get(&path)
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("site_problems", 1)
        .equals("site_problems.0.name", "broken");
    Ok(())
}

#[laravel::test]
async fn the_hint_about_projects_waits_for_a_long_list_and_closes_for_good(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let web = Server::factory().recycle(&team).create().await?;
    let site = async |n| {
        Site::factory()
            .recycle(&team)
            .for_(Site::server, &web)
            .create()
            .port(8001 + n)
            .await
    };
    let hint = async |user: &User, path: &str, shown: bool| {
        app.get(path)
            .acting_as(user)
            .await
            .assert_inertia()
            .equals("projects_hint", shown);
    };
    for port in 0..10 {
        site(port).await?;
    }
    hint(&user, "/sites", false).await;
    site(10).await?;
    hint(&user, "/sites", true).await;
    let default = Project::find_or_fail(web.project_id).await?;
    hint(&user, &format!("/sites?project={}", default.public_id), false).await;

    let viewer = User::factory().create().current_team_id(team.id).await?;
    viewer
        .teams()
        .attach((
            team.id,
            joined!(Membership {
                role: TeamRole::Deployer
            }),
        ))
        .await?;
    hint(&viewer, "/sites", false).await;

    app.delete("/project-hint").acting_as(&user).await.assert_redirect();
    hint(&user, "/sites", false).await;
    Ok(())
}
