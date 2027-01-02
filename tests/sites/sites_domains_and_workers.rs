use crate::support;

use app::jobs::SetUpSite;
use app::models::{
    AuditLog, Deployment, DeploymentStatus, Project, Release, Server, ServerPair, ServerRole, ServerStatus,
    SetupStatus, Site, Team, TeamRole, User,
};
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::TestRequest;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;

#[laravel::test]
async fn a_new_site_takes_aliases_a_www_redirect_workers_and_queues(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;

    app.post("/sites")
        .acting_as(&user)
        .json(json!({
            "server_id": server.public_id,
            "name": "shop",
            "domain": "shop.example.com",
            "repository": "acme/shop",
            "branch": "main",
            "runtime": "rust",
            "binary_name": "shop",
            "aliases": ["Shop.Example.net", "store.example.org"],
            "www_redirect": true,
            "workers": 3,
            "queues": ["high", "default"],
        }))
        .await
        .assert_redirect();

    let site = Site::first_where(Site::domain.eq("shop.example.com"))
        .await?
        .or_abort(404)?;
    assert_eq!(site.aliases.0, ["shop.example.net", "store.example.org"]);
    assert!(site.www_redirect);
    assert_eq!(site.workers, 3);
    assert_eq!(site.queues.0, ["high", "default"]);
    assert_eq!(
        site.hostnames(),
        [
            "shop.example.com",
            "shop.example.net",
            "store.example.org",
            "www.shop.example.com"
        ]
    );
    let target = site.target()?;
    assert_eq!(target.worker_units().len(), 3);

    Ok(())
}

#[laravel::test]
async fn a_site_without_the_new_fields_gets_one_worker_and_no_aliases(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;

    app.post("/sites")
        .acting_as(&user)
        .form([
            ("server_id", server.public_id.to_string().as_str()),
            ("name", "blog"),
            ("domain", "blog.example.com"),
            ("repository", "acme/blog"),
            ("branch", "main"),
            ("runtime", "go"),
            ("binary_name", "blog"),
        ])
        .await
        .assert_redirect();

    let site = Site::first_where(Site::domain.eq("blog.example.com"))
        .await?
        .or_abort(404)?;
    assert!(site.aliases.is_empty() && site.queues.is_empty());
    assert!(!site.www_redirect);
    assert_eq!(site.workers, 1);

    Ok(())
}

#[laravel::test]
async fn aliases_and_queues_are_checked(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let neighbour = Site::factory()
        .recycle(&team)
        .for_(Site::server, &server)
        .state(|site, _| site.domain("other.example.com"))
        .create()
        .await?;
    let mut neighbour = neighbour;
    update!(neighbour {
        aliases: vec!["taken.example.net".to_owned()]
    })
    .await?;

    let post = |extra: serde_json::Value| {
        let mut body = json!({
            "server_id": server.public_id,
            "name": "shop",
            "domain": "shop.example.com",
            "repository": "acme/shop",
            "branch": "main",
            "runtime": "rust",
            "binary_name": "shop",
        });
        if let (Some(body), Some(extra)) = (body.as_object_mut(), extra.as_object()) {
            body.extend(extra.clone());
        }
        app.post("/sites").acting_as(&user).json(body)
    };

    post(json!({ "aliases": ["*.example.net"] }))
        .await
        .assert_invalid(&["aliases.0"]);
    post(json!({ "aliases": ["example.net/path"] }))
        .await
        .assert_invalid(&["aliases.0"]);
    post(json!({ "aliases": ["shop.example.com"] }))
        .await
        .assert_invalid(&["aliases.0"]);
    post(json!({ "aliases": ["a.example.net", "a.example.net"] }))
        .await
        .assert_invalid(&["aliases"]);
    post(json!({ "aliases": ["taken.example.net"] }))
        .await
        .assert_invalid_messages(&[("aliases.0", "This domain is already in use")]);
    post(json!({ "aliases": ["www.shop.example.com"], "www_redirect": true }))
        .await
        .assert_invalid(&["www_redirect"]);
    post(json!({ "workers": 9 })).await.assert_invalid(&["workers"]);
    post(json!({ "workers": 0 })).await.assert_invalid(&["workers"]);
    post(json!({ "queues": ["high,low"] }))
        .await
        .assert_invalid(&["queues.0"]);
    post(json!({ "queues": ["redis:high"] }))
        .await
        .assert_invalid(&["queues.0"]);

    // The neighbour's domain cannot come back as another site's domain either.
    let mut alias_owner = neighbour;
    update!(alias_owner {
        aliases: vec!["shop.example.com".to_owned()]
    })
    .await?;
    post(json!({})).await.assert_invalid(&["domain"]);

    assert_eq!(Site::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn renaming_a_site_records_its_domain_in_the_diary_without_running_setup(
    app: Application,
) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let mut site = Site::factory()
        .recycle(&team)
        .create()
        .domain("legacy.example.com")
        .slug("legacy-example-com")
        .await?;
    update!(site {
        name: "old",
        workers: 3,
        setup_status: SetupStatus::Ok
    })
    .await?;
    let url = format!("/sites/{}", site.public_id);
    for name in [" ", "Bad\tName", "panel", "x--y", &"x".repeat(41)] {
        app.put(&url)
            .acting_as(&user)
            .json(json!({"name": name}))
            .await
            .assert_invalid(&["name"]);
    }
    for _ in 0..2 {
        app.put(&url)
            .acting_as(&user)
            .json(json!({"name": "  new-site  ", "slug": "new-site"}))
            .await
            .assert_redirect_to(format!("{url}/settings"));
    }
    let saved = Site::find_or_fail(site.id).await?;
    assert_eq!(saved.name, "new-site");
    assert_eq!(saved.slug, "legacy-example-com");
    assert_eq!(saved.base_dir(), site.base_dir());
    assert_eq!(saved.target()?.app_units(), site.target()?.app_units());
    assert_eq!(saved.workers, 3);
    queue.assert_nothing_pushed();
    let logs = AuditLog::query()
        .filter(AuditLog::action.eq("site.rename"))
        .get()
        .await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].target, site.domain);
    assert_eq!(logs[0].meta, Some(json!({"from": "old", "to": "new-site"})));
    Ok(())
}

#[laravel::test]
async fn saving_the_settings_sets_the_site_up_again(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        setup_status: SetupStatus::Ok
    })
    .await?;

    app.put(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .json(json!({
            "aliases": ["shop.example.net"],
            "www_redirect": true,
            "workers": 2,
            "queues": ["emails"],
        }))
        .await
        .assert_redirect_to(format!("/sites/{}/settings", site.public_id));

    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.aliases.0, ["shop.example.net"]);
    assert!(site.www_redirect);
    assert_eq!((site.workers, site.queues.0.clone()), (2, vec!["emails".to_owned()]));
    queue.assert_pushed_where::<SetUpSite>(|job| job.site_id == site.id);
    let audit = AuditLog::first_where(AuditLog::action.eq("site.update"))
        .await?
        .or_abort(404)?;
    assert_eq!(audit.target, site.domain);

    let page = app.get(format!("/sites/{}", site.public_id)).acting_as(&user).await;
    let props = page.assert_ok().assert_inertia().page().props["site"].clone();
    assert_eq!(props["aliases"], json!(["shop.example.net"]));
    assert_eq!(props["www_redirect"], json!(true));
    assert_eq!(props["www_redirect_from"], json!(format!("www.{}", site.domain)));
    assert_eq!(props["workers"], json!(2));
    assert_eq!(props["queues"], json!(["emails"]));

    Ok(())
}

/// Amazon SQS takes 80 characters. An agent before 0.17.0 refuses the whole site for more than 64.
#[laravel::test]
async fn a_long_queue_name_waits_for_an_agent_that_takes_it(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        setup_status: SetupStatus::Ok
    })
    .await?;
    let server = site.server().first_or_fail().await?;
    let url = format!("/sites/{}", site.public_id);
    let save = |name: String| app.put(url.clone()).acting_as(&user).json(json!({ "queues": [name] }));
    let new = |name: String| {
        app.post("/sites").acting_as(&user).json(json!({
            "server_id": server.public_id,
            "name": "queues",
            "domain": "queues.example.com",
            "repository": "acme/queues",
            "branch": "main",
            "runtime": "rust",
            "binary_name": "queues",
            "queues": [name],
        }))
    };
    let (short, long, longer) = ("q".repeat(64), "q".repeat(80), "q".repeat(81));

    save(longer.clone()).await.assert_invalid(&["queues.0"]);
    new(longer).await.assert_invalid(&["queues.0"]);

    let agent = |version: Option<&'static str>| {
        let mut server = server.clone();
        async move {
            update!(server {
                ssh_user: sokmo_engine::agent::USER,
                agent_private_key: app::services::ssh_keys::generate("sokmo@test")?.private_key,
                agent_version: version,
            })
            .await
        }
    };
    for unknown in [None, Some("soon")] {
        agent(unknown).await?;
        for answer in [save(long.clone()).await, new(long.clone()).await] {
            let said = answer.assert_invalid(&["queues"]).json()["errors"]["queues"].to_string();
            assert!(said.contains("does not know yet which sokmo-agent"), "{said}");
        }
        save(short.clone()).await.assert_redirect();
    }
    agent(Some("0.16.0")).await?;
    let needs = "Queue names over 64 characters need sokmo-agent 0.17.0 or later";
    for answer in [save(long.clone()).await, new(long.clone()).await] {
        let said = answer.assert_invalid(&["queues"]).json()["errors"]["queues"].to_string();
        assert!(said.contains(needs), "{said}");
    }
    assert_eq!(
        Site::find_or_fail(site.id).await?.queues.0,
        std::slice::from_ref(&short)
    );
    save(short).await.assert_redirect();

    agent(Some("0.17.0")).await?;
    save(long.clone()).await.assert_redirect();
    assert_eq!(Site::find_or_fail(site.id).await?.queues.0, [long]);
    Ok(())
}

#[laravel::test]
async fn a_site_not_set_up_yet_is_only_saved(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let site = Site::factory()
        .recycle(&team)
        .create()
        .setup_status(SetupStatus::Pending)
        .await?;

    app.put(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .json(json!({ "workers": 4 }))
        .await
        .assert_redirect();

    assert_eq!(Site::find_or_fail(site.id).await?.workers, 4);
    queue.assert_pushed_times::<SetUpSite>(0);

    Ok(())
}

#[laravel::test]
async fn a_busy_site_keeps_its_settings(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    let release = Release::query().first_or_fail().await?;
    let url = format!("/sites/{}", site.public_id);
    let save = |body: serde_json::Value| app.put(url.clone()).acting_as(&user).json(body);
    let busy = "Wait for the deploy, setup or environment update of this site to finish.";

    update!(site {
        setup_status: SetupStatus::Running
    })
    .await?;
    for body in [
        json!({ "workers": 3 }),
        json!({ "port": 8102 }),
        json!({ "queues": ["high"] }),
    ] {
        save(body).await.assert_invalid_messages(&[("domain", busy)]);
    }
    save(json!({ "name": "market" })).await.assert_redirect();
    assert_eq!(Site::find_or_fail(site.id).await?.name, "market");

    update!(site {
        setup_status: SetupStatus::Ok
    })
    .await?;
    let mut deployment = Deployment::factory()
        .recycle(&team)
        .recycle(&site)
        .recycle(&release)
        .create()
        .await?;
    for status in [DeploymentStatus::Queued, DeploymentStatus::Running] {
        update!(deployment { status }).await?;
        save(json!({ "workers": 3 }))
            .await
            .assert_invalid_messages(&[("domain", busy)]);
    }
    assert_eq!(Site::find_or_fail(site.id).await?.workers, 1);
    queue.assert_pushed_times::<SetUpSite>(0);

    update!(deployment {
        status: DeploymentStatus::Succeeded
    })
    .await?;
    save(json!({ "workers": 3 })).await.assert_redirect();
    queue.assert_pushed_times::<SetUpSite>(1);
    Ok(())
}

#[laravel::test]
async fn only_managers_can_change_the_settings(app: Application) -> laravel::Result<()> {
    let (deployer, team) = support::member(TeamRole::Deployer).await?;
    let site = Site::factory().recycle(&team).create().await?;

    app.put(format!("/sites/{}", site.public_id))
        .acting_as(&deployer)
        .json(json!({ "workers": 4 }))
        .await
        .assert_forbidden();
    assert_eq!(Site::find_or_fail(site.id).await?.workers, 1);

    Ok(())
}

#[laravel::test]
async fn an_app_server_names_the_database_server_that_belongs_to_it(app: Application) -> laravel::Result<()> {
    let (user, team) = support::member(TeamRole::Admin).await?;
    let server = async |name: &str, role| {
        let server = Server::factory().recycle(&team).create();
        server.role(role).name(name).await
    };
    let first = server("db-1", ServerRole::Database).await?;
    let second = server("db-2", ServerRole::Database).await?;
    let web = server("web-1", ServerRole::App).await?;
    let named = async || {
        let page = app.get("/sites/create").acting_as(&user).await;
        page.assert_inertia()
    };
    named().await.missing("servers.0.database_server_id");

    for (name, host) in [("old", &second), ("new", &first)] {
        let mut site = Site::factory().recycle(&team).recycle(&web).create().name(name).await?;
        update!(site {
            database_server_id: Some(host.id)
        })
        .await?;
    }
    named().await.equals("servers.0.database_server_id", first.public_id);

    create!(ServerPair {
        team_id: team.id,
        user_id: Some(user.id),
        attempt: laravel::str::uuid(),
        app_server_id: web.id,
        database_server_id: second.id,
        database_kind: "postgresql",
        database_version: "18",
    })
    .await?;
    named().await.equals("servers.0.database_server_id", second.public_id);
    Ok(())
}

#[laravel::test]
async fn placement_is_limited_to_the_teams_ready_database_hosts(app: Application) -> laravel::Result<()> {
    let (user, team) = support::member(TeamRole::Admin).await?;
    let queue = laravel::queue::fake();
    let db = Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::Database)
        .await?;
    let busy = Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::Database)
        .status(ServerStatus::Provisioning)
        .await?;
    let foreign = Server::factory().create().role(ServerRole::Database).await?;
    let web = Server::factory().recycle(&team).create().role(ServerRole::App).await?;
    app.get("/sites/create")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("servers", 1)
        .equals("servers.0.id", web.public_id)
        .has_count("database_servers", 1)
        .equals("database_servers.0.id", db.public_id);
    let combined = Server::factory().recycle(&team).create().await?;
    let request = |server: &Server, choice: &str, host: Option<&Server>| {
        json!({
            "server_id":server.public_id,"database":choice,"database_server_id":host.map(|s|s.public_id),
            "name":choice,"domain":format!("{choice}.test"),"repository":"acme/shop","branch":"main","runtime":"rust","binary_name":"shop"
        })
    };
    for host in [None, Some(&busy), Some(&foreign), Some(&web), Some(&combined)] {
        app.post("/sites")
            .acting_as(&user)
            .json(request(&web, "server", host))
            .await
            .assert_invalid(&["database_server_id"]);
    }
    app.post("/sites")
        .acting_as(&user)
        .json(request(&web, "local", None))
        .await
        .assert_invalid(&["database"]);
    app.post("/sites")
        .acting_as(&user)
        .json(request(&db, "none", None))
        .await
        .assert_invalid(&["server_id"]);
    app.post("/sites")
        .acting_as(&user)
        .json(request(&combined, "none", Some(&db)))
        .await
        .assert_invalid(&["database_server_id"]);
    queue.assert_nothing_pushed();
    for (server, choice, host) in [
        (&combined, "local", None),
        (&web, "server", Some(&db)),
        (&web, "none", None),
    ] {
        app.post("/sites")
            .acting_as(&user)
            .json(request(server, choice, host))
            .await
            .assert_redirect();
        let site = Site::first_where(Site::name.eq(choice)).await?.or_abort(500)?;
        assert_eq!(site.database, choice);
        assert_eq!(site.database_server_id, host.map(|s| s.id));
        queue.assert_pushed_where::<SetUpSite>(|job| job.site_id == site.id);
    }
    for role in [TeamRole::Viewer, TeamRole::Deployer] {
        let (member, team) = support::member(role).await?;
        let server = Server::factory().recycle(&team).create().await?;
        app.post("/sites")
            .acting_as(&member)
            .json(request(&server, "none", None))
            .await
            .assert_forbidden();
    }
    Ok(())
}

#[laravel::test]
async fn the_new_site_page_says_which_servers_are_ready(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let ready = Server::factory()
        .recycle(&team)
        .state(|server, _| server.name("a-ready"))
        .create()
        .await?;
    let pending = Server::factory()
        .recycle(&team)
        .state(|server, _| server.name("b-new").status(ServerStatus::Provisioning))
        .create()
        .await?;

    let project = Project::resolve(team.id, None).await?;

    let page = app.get("/sites/create").acting_as(&user).await;
    let servers = page.assert_ok().assert_inertia().page().props["servers"].clone();
    assert_eq!(
        servers,
        json!([
            { "site_users": [], "users_refusal": "Sokmo still works over root on a-ready. Switch it on its server page first.", "taken_names": [], "taken_slugs": [], "project_id": project.public_id, "id": ready.public_id, "ip_address":ready.ip_address, "name": "a-ready", "status": "ready", "role": "app_database", "web_server": "caddy", "private_ip_address": null, "sites": 0, "unreachable": false, "read_at": null, "room": null, "php_versions": [],
              "build_problem": "a-ready needs sokmo-agent 0.17.0 to build. It still works over root. Switch it to the Sokmo agent on its server page first.",
              "frontend_refusal": "a-ready needs sokmo-agent 0.19.0 to build an app with a frontend. It still works over root. Switch it to the Sokmo agent on its server page first.", "composer": null, "php_problem": "Laravel PHP sites need the Sokmo agent, and a-ready still works over root. Switch it on its server page first.",
              "redis": { "limit_mb": 64, "kept_mb": 134, "memory": "unknown", "refusal": "Redis needs the Sokmo agent, and a-ready still works over root. Switch it on its server page first." },
              "databases": {
                "programs": [{ "kind": "postgresql", "version": "18", "state": "ready", "until": "2030-11-14", "sites": [], "used_by": 0 }],
                "memory": null,
                "refusals": {
                  "mysql": "MySQL needs the Sokmo agent, and a-ready still works over root. Switch it on its server page first.",
                  "mariadb": "MariaDB needs the Sokmo agent, and a-ready still works over root. Switch it on its server page first."
                }
              },
              "guest_refusals": {
                "mysql": "MySQL needs the Sokmo agent, and a-ready still works over root. Switch it on its server page first.",
                "mariadb": "MariaDB needs the Sokmo agent, and a-ready still works over root. Switch it on its server page first."
              } },
            { "site_users": [], "users_refusal": "Sokmo still works over root on b-new. Switch it on its server page first.", "taken_names": [], "taken_slugs": [], "project_id": project.public_id, "id": pending.public_id,"ip_address":pending.ip_address, "name": "b-new", "status": "provisioning", "role": "app_database", "web_server": "caddy", "private_ip_address": null, "sites": 0, "unreachable": false, "read_at": null, "room": null, "php_versions": [],
              "build_problem": "b-new needs sokmo-agent 0.17.0 to build. It gets the newest agent while Sokmo sets it up.",
              "frontend_refusal": "b-new needs sokmo-agent 0.19.0 to build an app with a frontend. It gets the newest agent while Sokmo sets it up.", "composer": null,
              "redis": { "limit_mb": 64, "kept_mb": 134, "memory": "unknown" },
              "databases": {
                "programs": [{ "kind": "postgresql", "version": "18", "state": "ready", "until": "2030-11-14", "sites": [], "used_by": 0 }],
                "memory": null,
                "refusals": { "mysql": "Wait until b-new is ready.", "mariadb": "Wait until b-new is ready." }
              } },
        ])
    );

    Ok(())
}

#[laravel::test]
async fn the_setup_writes_aliases_the_redirect_and_every_worker(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let mut site = Site::factory().create().await?;
    update!(site {
        aliases: vec!["shop.example.net".to_owned()],
        www_redirect: true,
        workers: 2,
        queues: vec!["high".to_owned(), "default".to_owned()],
    })
    .await?;

    app.job(SetUpSite { site_id: site.id }).await.assert_succeeded();

    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    let slug = &site.slug;
    let history = runner.history();
    let units = history
        .iter()
        .find(|command| command.key == "site.units")
        .or_abort(500)?;
    assert!(
        units
            .script
            .contains(&format!("/etc/systemd/system/{slug}-worker@.service"))
    );
    assert!(units.script.contains("queue:work --queue=high,default"));
    assert!(units.script.contains(&format!("'{slug}-worker@2.service'")));
    let caddy = history
        .iter()
        .find(|command| command.key == "site.caddy")
        .or_abort(500)?;
    assert!(caddy.script.contains(&format!("{}, shop.example.net {{", site.domain)));
    assert!(
        caddy
            .script
            .contains(&format!("redir https://{}{{uri}} permanent", site.domain))
    );
    assert!(caddy.script.contains("lb_try_duration 30s"));

    Ok(())
}

/// The setup read the old ones already.
#[laravel::test]
async fn settings_cannot_be_saved_while_a_setup_runs(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        setup_status: SetupStatus::Running
    })
    .await?;
    app.put(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .json(json!({"workers": 3}))
        .await
        .assert_status(422);
    let kept = Site::find_or_fail(site.id).await?;
    assert_eq!((kept.workers, kept.setup_waiting_at), (site.workers, None));
    Ok(())
}

/// The setup before it holds its lock a moment longer than its status says, and then the new one is not queued.
#[laravel::test(app = support::database_queue)]
async fn a_change_whose_setup_was_not_queued_is_sent_again(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    for change in ["workers", "domain"] {
        let site = Site::factory().recycle(&team).create().await?;
        let request = if change == "workers" {
            app.put(format!("/sites/{}", site.public_id))
                .json(json!({"workers": 3}))
        } else {
            app.post(format!("/sites/{}/domains", site.public_id))
                .json(json!({"domain": "new.example.com", "role": "serve"}))
        };
        request.acting_as(&user).await.assert_redirect();
        let waiting = Site::find_or_fail(site.id).await?;
        assert!(waiting.setup_waiting_at.is_some(), "{change}");

        // One that waits for its turn is left alone.
        app.travel(2.minutes());
        app::actions::recovery::recover_lost_runs().await?;
        app.assert_database_count("jobs", 1).await;
        // As if it had never been queued. The lock of its setup is over by then.
        db::query!("DELETE FROM jobs").delete().await?;
        app.travel(46.minutes());
        app::actions::recovery::recover_lost_runs().await?;
        app.assert_database_count("jobs", 1).await;
        db::query!("DELETE FROM jobs").delete().await?;
        update!(Site::query().filter(Site::id.eq(site.id)) { setup_waiting_at: None::<laravel::time::Timestamp> })
            .await?;
    }
    Ok(())
}

#[laravel::test]
async fn reserved_ports_are_refused_and_old_settings_can_be_corrected(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let site = Site::factory()
        .recycle(&team)
        .for_(Site::server, &server)
        .state(|site, _| site.port(5432))
        .create()
        .await?;
    let url = format!("/sites/{}", site.public_id);
    for port in [2019, 5432, 8000] {
        app.put(url.clone())
            .acting_as(&user)
            .json(json!({"port": port}))
            .await
            .assert_invalid_messages(&[("port", "reserved")]);
        app.post("/sites")
            .acting_as(&user)
            .json(json!({
                "server_id": server.public_id, "name": "shop", "domain": "another.example.com", "repository": "acme/shop",
                "branch": "main", "runtime": "rust", "binary_name": "shop", "port": port
            }))
            .await
            .assert_invalid(&["port"]);
    }
    app.put(url.clone())
        .acting_as(&user)
        .json(json!({"port": 8102}))
        .await
        .assert_redirect_to(format!("{url}/settings"));
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.port, 8102);
    sokmo_engine::agent::apply(
        None,
        site.public_id.to_string(),
        &site.target()?,
        Default::default(),
        None,
    )?;
    Ok(())
}

#[laravel::test]
async fn a_new_site_gets_the_first_free_port(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    for (taken, runtime, expected) in [
        (vec![65535], "php", 8001),
        (vec![33059], "rust", 8001),
        (vec![8001, 8003], "rust", 8002),
    ] {
        let mut server = Server::factory().recycle(&team).create().await?;
        update!(server {
            ssh_user: "sokmo",
            agent_private_key: "fake key",
            agent_version: "0.14.0",
        })
        .await?;
        for port in &taken {
            Site::factory()
                .recycle(&team)
                .for_(Site::server, &server)
                .create()
                .port(*port)
                .await?;
        }
        let name = format!("shop-{runtime}-{}", taken[0]);
        let mut body = json!({
            "server_id": server.public_id, "name": name, "domain": format!("{name}.example.com"),
            "repository": "acme/shop", "branch": "main", "runtime": runtime, "database": "none",
        });
        if runtime == "php" {
            body["php_version"] = json!("8.4");
        } else {
            body["binary_name"] = json!("shop");
        }
        app.post("/sites").acting_as(&user).json(body).await.assert_redirect();
        let site = Site::first_where(Site::name.eq(name)).await?.or_abort(404)?;
        assert_eq!(site.port, expected, "beside {taken:?}");
    }
    Ok(())
}

#[laravel::test]
async fn site_users_are_scoped_reserved_and_shared_only_by_explicit_choice(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let mut server = Server::factory().recycle(&team).create().await?;
    update!(server { ssh_user: "sokmo" }).await?;
    let post = |domain: &str, name: Option<&str>, share: Option<laravel::str::Uuid>| {
        app.post("/sites").acting_as(&owner).json(json!({
            "server_id":server.public_id,"name":domain.replace('.', "-"),"domain":domain,"repository":"acme/shop","branch":"main",
            "runtime":"rust","binary_name":"shop","user_name":name,"share_with":share
        }))
    };
    for name in ["root", "systemd-test", "site_99", "ab", "1shop", "Bad", "a.b", "shop!"] {
        post("shop.test", Some(name), None).await.assert_invalid(&["user_name"]);
    }
    post("shop.test", Some("store-1"), None).await.assert_redirect();
    let mut first = Site::first_where(Site::domain.eq("shop.test")).await?.or_abort(404)?;
    assert_eq!(first.unix_user(), "store-1");
    assert_eq!(first.database_name(), "shop-test");
    post("shop.example", Some("store-1"), None)
        .await
        .assert_invalid(&["user_name"]);
    post("shop.example", None, Some(first.public_id))
        .await
        .assert_invalid(&["share_with"]);
    update!(first {
        setup_status: SetupStatus::Ok
    })
    .await?;
    app.get("/sites/create")
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("servers.0.site_users", 1)
        .equals("servers.0.site_users.0.user", "store-1")
        .equals("servers.0.site_users.0.sites.0.domain", "shop.test")
        .missing("servers.0.users_refusal")
        .equals("servers.0.taken_slugs.0", &first.slug)
        .equals("site_names.0", &first.name)
        .has("reserved_slugs")
        .has("reserved_names");
    let foreign = Site::factory().create().await?;
    post("shop.example", None, Some(foreign.public_id))
        .await
        .assert_invalid(&["share_with"]);
    post("shop.example", Some("other"), Some(first.public_id))
        .await
        .assert_invalid(&["user_name"]);
    post("shop.example", None, Some(first.public_id))
        .await
        .assert_redirect();
    let second = Site::first_where(Site::domain.eq("shop.example"))
        .await?
        .or_abort(404)?;
    assert_ne!(second.name, first.name);
    assert_eq!(second.unix_user(), first.unix_user());
    assert_eq!(second.database_name(), "shop-example");
    assert_eq!(second.shared_with, Some(first.public_id));
    // Its setup did not end well, but its files are in that home.
    app.get("/sites/create")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .has_count("servers.0.site_users", 1)
        .equals("servers.0.site_users.0.id", first.public_id)
        .has_count("servers.0.site_users.0.sites", 2)
        .equals("servers.0.site_users.0.sites.0.domain", "shop.example");
    assert_ne!(first.base_dir(), second.base_dir());
    post("shop.example.com", None, None).await.assert_redirect();
    let third = Site::first_where(Site::domain.eq("shop.example.com"))
        .await?
        .or_abort(404)?;
    // Without a name, the user gets the one of the site, and a number when that is taken.
    assert_eq!(third.unix_user(), "shop-example-com");
    assert_eq!(third.database_name(), "shop-example-com");
    post("store-1.test", None, None).await.assert_redirect();
    let fourth = Site::first_where(Site::domain.eq("store-1.test"))
        .await?
        .or_abort(404)?;
    assert_eq!(fourth.unix_user(), "store-1-test");
    post("blog.test", Some("blog-test2"), None).await.assert_redirect();
    let mut fifth = Site::first_where(Site::domain.eq("blog.test")).await?.or_abort(404)?;
    update!(fifth { slug: "older" }).await?;
    update!(fifth {
        name: "older",
        user_name: Some("news-test")
    })
    .await?;
    post("news.test", None, None).await.assert_redirect();
    let sixth = Site::first_where(Site::domain.eq("news.test")).await?.or_abort(404)?;
    assert_eq!(sixth.unix_user(), "news-test2");
    Ok(())
}

#[laravel::test]
async fn a_person_can_name_the_user_of_the_database(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let host = Server::factory()
        .recycle(&team)
        .for_(Server::project, &server.project().first_or_fail().await?)
        .create()
        .role(ServerRole::Database)
        .await?;
    let post = |name: &str, more: serde_json::Value| {
        let mut body = json!({"server_id":server.public_id,"name":name,"domain":format!("{name}.example.com"),
            "repository":"acme/shop","branch":"main","runtime":"rust","binary_name":"shop"});
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        app.post("/sites").acting_as(&owner).json(body)
    };
    post("shop", json!({"database_user":"orders_live"}))
        .await
        .assert_redirect();
    let shop = Site::first_where(Site::name.eq("shop")).await?.or_abort(404)?;
    assert_eq!(
        (shop.unix_user().as_str(), shop.database_name().as_str()),
        ("shop", "orders_live")
    );

    for wrong in [
        "Orders",
        "db",
        "postgres",
        "pg_orders",
        "site_4",
        "1orders",
        "orders;drop",
        "shop",
        "orders_live",
    ] {
        post("blog", json!({"database_user":wrong}))
            .await
            .assert_status(422)
            .assert_invalid(&["database_user"]);
    }
    for none in ["file", "none"] {
        post("blog", json!({"database":none,"database_user":"blog_data"}))
            .await
            .assert_invalid(&["database_user"]);
    }

    // Two servers: a name that one of them has is taken. The last site is on a third one.
    let other = Server::factory()
        .recycle(&team)
        .for_(Server::project, &server.project().first_or_fail().await?)
        .create()
        .await?;
    let far = |user: &str| json!({"database":"server","database_server_id":host.public_id,"database_user":user});
    post("blog", far("blog_data")).await.assert_redirect();
    post("news", far("blog_data")).await.assert_invalid(&["database_user"]);
    let mut elsewhere = far("blog_data");
    elsewhere["server_id"] = json!(other.public_id);
    post("news", elsewhere).await.assert_invalid(&["database_user"]);
    app.get("/sites/create")
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .equals(
            "servers.0.taken_names",
            json!(["blog", "blog_data", "orders_live", "shop"]),
        )
        .equals("database_servers.0.taken_names", json!(["blog_data"]));
    Ok(())
}

#[laravel::test]
async fn primary_domains_are_unique_within_a_team_and_on_a_server(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let (_, other) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let second = Server::factory().recycle(&team).create().await?;
    let db = laravel::db::default_connection()?;
    assert!(db.schema().has_unique("sites", ["server_id", "domain"]).await?);
    assert!(db.schema().has_unique("sites", ["team_id", "domain"]).await?);
    assert!(!db.schema().has_unique("sites", ["domain"]).await?);
    let foreign = Site::factory()
        .recycle(&other)
        .create()
        .domain("shared.example.com")
        .await?;
    let post = |host: &Server, name: &str, domain: &str| {
        app.post("/sites").acting_as(&owner).json(
            json!({"server_id":host.public_id,"name":name,"domain":domain,"repository":"acme/shop",
            "branch":"main","runtime":"rust","binary_name":"shop"}),
        )
    };
    post(&server, "shop", &foreign.domain).await.assert_redirect();
    app.assert_database_has("sites", json!({"team_id":team.id,"domain":foreign.domain}))
        .await;
    post(&second, "copy", &foreign.domain)
        .await
        .assert_status(422)
        .assert_invalid_messages(&[("domain", "This domain is already in use.")]);
    let neighbour = Site::factory()
        .recycle(&other)
        .for_(Site::server, &second)
        .create()
        .domain("busy.example.com")
        .await?;
    post(&second, "copy", &neighbour.domain)
        .await
        .assert_status(422)
        .assert_invalid_messages(&[("domain", "This domain is already in use.")]);
    Ok(())
}

// A second connection can see the team only if it was seeded before the test transaction.
#[db::seeder]
async fn hostname_owner() -> laravel::Result<()> {
    support::owner().await?;
    Ok(())
}

fn with_hostname_owner() -> Application {
    app::testing::configure().seed_once(hostname_owner).create()
}

#[laravel::test(app = with_hostname_owner)]
async fn two_updates_on_different_servers_cannot_claim_the_same_alias(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let owner = User::query().first_or_fail().await?;
    let team = Team::current(&owner).await?;
    let first = Site::factory().recycle(&team).create().await?;
    let second = Site::factory().recycle(&team).create().await?;
    assert_ne!(first.server_id, second.server_id);

    let claim = |site: &Site| {
        app.put(format!("/sites/{}", site.public_id))
            .acting_as(&owner)
            .json(json!({"aliases": ["shared.example.net"]}))
    };
    race_for_alias(claim(&first), claim(&second)).await
}

#[laravel::test(app = with_hostname_owner)]
async fn a_create_and_an_update_cannot_claim_the_same_alias(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let owner = User::query().first_or_fail().await?;
    let team = Team::current(&owner).await?;
    let site = Site::factory().recycle(&team).create().await?;
    let server = Server::factory().recycle(&team).create().await?;

    let create = app.post("/sites").acting_as(&owner).json(json!({
        "server_id": server.public_id,
        "name": "shop",
        "domain": "shop.example.com",
        "repository": "acme/shop",
        "branch": "main",
        "runtime": "rust",
        "binary_name": "shop",
        "aliases": ["shared.example.net"],
    }));
    let update = app
        .put(format!("/sites/{}", site.public_id))
        .acting_as(&owner)
        .json(json!({"aliases": ["shared.example.net"]}));
    race_for_alias(create, update).await
}

async fn race_for_alias(first: TestRequest, second: TestRequest) -> laravel::Result<()> {
    let observer = db::default_connection()?.outside_transaction();
    assert_eq!(
        observer.query("SELECT count(*) FROM teams").scalar::<i64>().await?,
        Some(1)
    );

    let (first, second) = tokio::join!(first.into_future(), second.into_future());
    let (winner, loser) = if first.status().is_redirection() {
        (first, second)
    } else {
        (second, first)
    };
    winner.assert_redirect();
    loser
        .assert_status(422)
        .assert_invalid_messages(&[("aliases.0", "This domain is already in use.")]);
    // Both requests share the test writer. Check that a separate writer cannot claim the team.
    let unlocked = observer
        .query("SELECT id FROM teams FOR NO KEY UPDATE SKIP LOCKED")
        .scalar::<i64>()
        .await?;
    assert_eq!(unlocked, None);

    let sites = Site::query().get().await?;
    assert_eq!(
        sites
            .iter()
            .flat_map(Site::hostnames)
            .filter(|host| host == "shared.example.net")
            .count(),
        1
    );
    Ok(())
}

#[laravel::test(app = support::unavailable_queue)]
async fn settings_that_were_saved_are_in_the_diary_when_the_queue_is_down(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        setup_status: SetupStatus::Ok
    })
    .await?;
    app.put(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .json(json!({ "aliases": ["shop.example.net"] }))
        .await;

    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.aliases.0, ["shop.example.net"]);
    assert!(
        site.setup_waiting_at.is_some(),
        "the next look brings them to the server"
    );
    let entries = AuditLog::query()
        .filter(AuditLog::action.eq("site.update"))
        .count()
        .await?;
    assert_eq!(entries, 1);
    Ok(())
}
