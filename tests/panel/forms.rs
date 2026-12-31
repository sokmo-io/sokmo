use crate::support;

use crate::support::SignsIn as _;
use app::models::{Daemon, DaemonKind, Server, ServerRole, ServerStatus, Site, Team, TeamRole, WebServer};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

#[path = "../../database/migrations/2026_12_21_040002_add_role_to_servers_table.rs"]
mod server_roles;
#[path = "../../database/migrations/2026_12_23_000410_add_web_server_to_servers.rs"]
mod web_servers;

#[laravel::test]
async fn the_role_migration_backfills_existing_servers(_app: Application) -> laravel::Result<()> {
    let server = Server::factory().create().await?;
    laravel::db::transaction(async |tx| {
        // Set aside the columns installed by refresh_database for this transaction.
        tx.query("ALTER TABLE servers RENAME COLUMN role TO original_role")
            .statement()
            .await?;
        tx.query("ALTER TABLE servers RENAME COLUMN private_ip_address TO original_private_ip_address")
            .statement()
            .await?;
        server_roles::migrate(tx).await?;
        let existing = Server::find_or_fail(server.id).await?;
        assert_eq!(existing.role, ServerRole::AppDatabase);
        assert!(existing.private_ip_address.is_none());
        Ok(())
    })
    .await
}

#[laravel::test]
async fn servers_from_before_the_choice_have_caddy(_app: Application) -> laravel::Result<()> {
    let server = Server::factory().create().await?;
    laravel::db::transaction(async |tx| {
        tx.query("ALTER TABLE servers RENAME COLUMN web_server TO original_web_server")
            .statement()
            .await?;
        web_servers::migrate(tx).await?;
        let existing = Server::find_or_fail(server.id).await?;
        assert_eq!(existing.web_server, WebServer::Caddy);
        assert_eq!(existing.web_server.engine()?, sokmo_engine::WebServer::Caddy);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn owners_can_add_a_server(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;

    let response = app
        .post("/servers")
        .acting_as(&user)
        .form([
            ("name", "sg-prod-3"),
            ("ip_address", "203.0.113.30"),
            ("ssh_port", "2222"),
            ("provider", "digitalocean"),
            ("size_label", ""),
        ])
        .await;

    let server = Server::first_where(Server::name.eq("sg-prod-3")).await?.or_abort(404)?;
    response.assert_redirect_to(format!("/servers/{}", server.public_id));
    assert_eq!(server.team_id, team.id);
    assert_eq!(server.ssh_port, 2222);
    assert_eq!(server.status, ServerStatus::Waiting);
    assert_eq!(server.role, ServerRole::AppDatabase);
    assert_eq!(server.provision_step, 0);
    assert_eq!(server.size_label, "");
    assert_eq!(server.postgres_version, 18, "PostgreSQL 18 unless another is chosen");
    let private_key = server.ssh_private_key.as_deref().or_abort(500)?;
    assert!(private_key.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----"));
    let public_key = server.ssh_public_key.as_deref().or_abort(500)?;
    assert!(public_key.starts_with("ssh-ed25519 ") && public_key.ends_with(" sokmo@sg-prod-3"));
    let stored: Option<String> = laravel::db::table("servers")
        .filter(laravel::db::col("id").eq(server.id))
        .value("ssh_private_key")
        .await?;
    assert!(
        !stored.unwrap_or_default().contains("OPENSSH"),
        "the key is stored encrypted"
    );

    Ok(())
}

#[laravel::test]
async fn a_server_runs_the_postgresql_version_chosen_for_it(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let add = |name: &'static str, version: &'static str| {
        app.post("/servers").acting_as(&user).from("/servers/create").form([
            ("name", name),
            ("ip_address", "203.0.113.31"),
            ("provider", "custom"),
            ("postgres_version", version),
        ])
    };

    for (name, version) in [("sg-pg-19", "19"), ("sg-pg-15", "15")] {
        add(name, version).await.assert_redirect();
        let server = Server::first_where(Server::name.eq(name)).await?.or_abort(404)?;
        assert_eq!(server.postgres_version.to_string(), version);
    }

    for version in ["14", "20", "x"] {
        add("sg-pg-old", version)
            .await
            .assert_redirect_back_with_errors(&["postgres_version"]);
    }
    assert!(Server::first_where(Server::name.eq("sg-pg-old")).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_postgresql_version_without_fixes_is_not_offered(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let offered = async || {
        let page = app.get("/servers/create").acting_as(&user).await;
        let versions = page.assert_inertia().page().props["postgres_versions"].clone();
        let versions = versions.as_array().cloned().unwrap_or_default();
        versions
            .iter()
            .filter_map(|one| one["version"].as_i64())
            .collect::<Vec<_>>()
    };
    let add = async |version: &'static str| {
        app.post("/servers")
            .acting_as(&user)
            .from("/servers/create")
            .form([
                ("name", "sg-pg-late"),
                ("ip_address", "203.0.113.32"),
                ("provider", "custom"),
                ("postgres_version", version),
            ])
            .await
    };

    // Its last day is 11 November 2027.
    app.travel_to("2027-11-11T23:00:00Z".parse::<Timestamp>()?);
    assert_eq!(offered().await, [19, 18, 17, 16, 15]);
    app.travel_to("2027-11-12T01:00:00Z".parse::<Timestamp>()?);
    assert_eq!(offered().await, [19, 18, 17, 16]);
    add("15").await.assert_redirect_back_with_errors(&["postgres_version"]);
    app.assert_database_empty("servers").await;
    add("16").await.assert_redirect();

    Ok(())
}

#[laravel::test]
async fn a_server_needs_a_real_ip_address(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;

    app.post("/servers")
        .acting_as(&user)
        .from("/servers/create")
        .form([
            ("name", "sg-prod-3"),
            ("ip_address", "not-an-ip"),
            ("provider", "custom"),
        ])
        .await
        .assert_redirect_back_with_errors(&["ip_address"]);

    app.assert_database_empty("servers").await;

    Ok(())
}

#[laravel::test]
async fn format_errors_say_what_to_type(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;

    app.post("/servers")
        .acting_as(&user)
        .from("/servers/create")
        .form([
            ("name", "Bad Name!"),
            ("ip_address", "203.0.113.30"),
            ("provider", "custom"),
        ])
        .await
        .assert_redirect_back_with_errors(&["name"])
        .assert_invalid_messages(&[("name", "like sg-prod-1")]);

    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form([
            ("server_id", "01a2922a-0000-7000-8000-000000000000"),
            ("domain", "https://shop.example.com/"),
            ("repository", "shop"),
            ("branch", "main"),
            ("runtime", "rust"),
            ("binary_name", "shop app"),
            ("health_path", "up"),
        ])
        .await
        .assert_invalid_messages(&[
            ("domain", "like shop.example.com"),
            ("repository", "owner/name"),
            ("binary_name", "letters, digits"),
            ("health_path", "starts with /"),
        ]);

    Ok(())
}

#[laravel::test]
async fn creating_a_site_requires_a_valid_site_slug(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let mut body = json!({
        "server_id": server.public_id, "domain": "shop.example.com", "repository": "acme/shop",
        "branch": "main", "runtime": "rust", "binary_name": "shop"
    });
    app.post("/sites")
        .acting_as(&user)
        .json(body.clone())
        .await
        .assert_invalid(&["name"]);
    for name in [
        "  ",
        "Shop\nWeb",
        "Shop\u{85}Web",
        "1shop",
        "shop--web",
        "a-",
        "A_B",
        "sokmo",
        "panel",
        "sokmo-panel",
        "panel-new",
        &"a".repeat(41),
    ] {
        body["name"] = json!(name);
        app.post("/sites")
            .acting_as(&user)
            .json(body.clone())
            .await
            .assert_invalid(&["name"]);
    }
    app.assert_database_count("sites", 0).await;
    body["name"] = json!("a".repeat(40));
    app.post("/sites").acting_as(&user).json(body).await.assert_redirect();
    Ok(())
}

#[laravel::test]
async fn owners_can_create_a_site_with_its_units(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let existing = Site::factory()
        .recycle(&team)
        .state(|site, _| site.port(8001))
        .create()
        .await?;

    let response = app
        .post("/sites")
        .acting_as(&user)
        .form([
            (
                "server_id",
                support::server_public_id(existing.server_id)
                    .await?
                    .to_string()
                    .as_str(),
            ),
            ("name", "  shop-web  "),
            ("domain", "Shop.Example.com"),
            ("repository", "acme/shop"),
            ("branch", "main"),
            ("runtime", "go"),
            ("binary_name", "shop"),
        ])
        .await;

    let site = Site::first_where(Site::domain.eq("shop.example.com"))
        .await?
        .or_abort(404)?;
    response.assert_redirect_to(format!("/sites/{}", site.public_id));
    assert_eq!(site.team_id, team.id);
    assert_eq!(site.name, "shop-web");
    assert_eq!(site.slug, "shop-web");
    assert_eq!(site.base_dir(), "/home/shop-web/shop-web");
    assert_eq!(site.port, 8002);
    assert_eq!(site.health_path, "/up");

    let units = site.daemons().order_by(Daemon::id).get().await?;
    let kinds: Vec<DaemonKind> = units.iter().map(|daemon| daemon.kind).collect();
    assert_eq!(kinds, DaemonKind::ALL);
    assert_eq!(units[0].unit_name, "shop-web-web.service");
    assert_eq!(units[1].unit_name, "shop-web-worker@.service");
    assert_eq!(units[2].unit_name, "shop-web-scheduler.timer");
    queue.assert_pushed_where::<app::jobs::SetUpSite>(|job| job.site_id == site.id);

    let runner = support::FakeRemote::new().install(&app);
    app.job(app::jobs::SetUpSite { site_id: site.id })
        .await
        .assert_succeeded();
    let history = runner.history();
    for (key, path) in [
        ("site.directories", "/home/shop-web/shop-web"),
        ("site.units", "/etc/systemd/system/shop-web-web.service"),
        ("site.units", "/etc/systemd/system/shop-web-worker@.service"),
        ("site.caddy", "/etc/caddy/sites/shop-web.caddy"),
        ("site.scheduler", "/etc/systemd/system/shop-web-scheduler.timer"),
    ] {
        assert!(
            history
                .iter()
                .any(|command| command.key == key && command.script.contains(path)),
            "{path}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn workspace_names_and_server_folders_have_separate_scopes(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let first = Server::factory().recycle(&team).create().await?;
    let second = Server::factory().recycle(&team).create().await?;
    let site = Site::factory()
        .recycle(&team)
        .for_(Site::server, &first)
        .create()
        .name("store")
        .slug("shop")
        .await?;
    let post = |server: &Server, name: &str| {
        app.post("/sites").acting_as(&user).json(json!({
            "server_id":server.public_id, "name":name, "domain":"new.example.com", "repository":"acme/shop",
            "branch":"main", "runtime":"rust", "binary_name":"shop"
        }))
    };
    post(&second, "store")
        .await
        .assert_invalid_messages(&[("name", "Try store-2")]);
    post(&first, "shop")
        .await
        .assert_invalid_messages(&[("name", "Try shop-2")]);
    post(&second, "shop").await.assert_redirect();
    app.put(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .json(json!({"name":"shop", "workers": 2}))
        .await
        .assert_invalid(&["name"]);
    let saved = Site::find_or_fail(site.id).await?;
    assert_eq!(saved.name, "store");
    assert_eq!(saved.workers, 1);
    Ok(())
}

#[laravel::test]
async fn a_site_on_a_server_still_provisioning_says_it_waits(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let server = Server::factory()
        .recycle(&team)
        .state(|server, _| server.status(ServerStatus::Provisioning))
        .create()
        .await?;

    let response = app
        .post("/sites")
        .acting_as(&user)
        .form([
            ("server_id", server.public_id.to_string().as_str()),
            ("name", "blog"),
            ("domain", "blog.example.com"),
            ("repository", "acme/blog"),
            ("branch", "main"),
            ("runtime", "rust"),
            ("binary_name", "blog"),
        ])
        .await;
    let site = Site::first_where(Site::domain.eq("blog.example.com"))
        .await?
        .or_abort(404)?;
    response.assert_redirect_to(format!("/sites/{}", site.public_id));

    let message = format!(
        "blog.example.com is saved. Its setup starts once {} is ready.",
        server.name
    );
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .with_cookies_from(&response)
        .await
        .assert_inertia()
        .flash("success", message);

    Ok(())
}

#[laravel::test]
async fn a_site_cannot_use_another_teams_server_or_a_taken_port(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let mine = Site::factory().recycle(&team).create().await?;
    let theirs = Server::factory()
        .recycle(&Team::factory().create().await?)
        .create()
        .await?;

    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form([
            ("server_id", theirs.public_id.to_string().as_str()),
            ("name", "shop"),
            ("domain", "shop.example.com"),
            ("repository", "acme/shop"),
            ("branch", "main"),
            ("runtime", "rust"),
            ("binary_name", "shop"),
        ])
        .await
        .assert_redirect_back_with_errors(&["server_id"]);

    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form([
            (
                "server_id",
                support::server_public_id(mine.server_id).await?.to_string().as_str(),
            ),
            ("name", "shop"),
            ("domain", "shop.example.com"),
            ("repository", "acme/shop"),
            ("branch", "main"),
            ("runtime", "php"),
            ("port", mine.port.to_string().as_str()),
        ])
        .await
        .assert_redirect_back_with_errors(&["php_version", "port"]);

    app.assert_database_count("sites", 1).await;

    Ok(())
}

#[laravel::test]
async fn environment_values_are_stored_encrypted_and_never_shown(app: Application) -> laravel::Result<()> {
    let (user, team) = support::member(TeamRole::Admin).await?;
    let site = Site::factory().recycle(&team).create().await?;
    let path = format!("/sites/{}/environment", site.public_id);

    app.post(&path)
        .signed_in_as(&user)
        .from(&path)
        .form([("key", "STRIPE_SECRET"), ("value", "sk_live_do_not_leak")])
        .await
        .assert_redirect_to(&path);
    app.post(&path)
        .signed_in_as(&user)
        .from(&path)
        .form([("key", "MAIL_FROM_NAME"), ("value", "Sokmo Mailer")])
        .await
        .assert_redirect_to(&path);

    let stored = Site::find_or_fail(site.id).await?;
    let environment = stored.environment.as_deref().map(String::as_str).unwrap_or_default();
    assert_eq!(
        environment,
        "STRIPE_SECRET=sk_live_do_not_leak\nMAIL_FROM_NAME=\"Sokmo Mailer\"\n"
    );
    let raw: Option<String> = laravel::db::table("sites")
        .filter(laravel::db::col("id").eq(site.id))
        .value("environment")
        .await?;
    let ciphertext = raw.expect("environment column");
    assert!(!ciphertext.is_empty());
    assert!(!ciphertext.contains("sk_live_do_not_leak"));
    assert!(!ciphertext.contains("Sokmo Mailer"));

    support::assert_page_hides(
        &app,
        &user,
        &format!("/sites/{}", site.public_id),
        &["sk_live_do_not_leak", "Sokmo Mailer"],
    )
    .await
    .assert_inertia()
    .component("Sites/Show")
    .has_count("env_keys", 2)
    .equals("env_keys.0.key", "STRIPE_SECRET");

    app.post(&path)
        .signed_in_as(&user)
        .from(&path)
        .form([("key", "STRIPE_SECRET"), ("remove", "1")])
        .await
        .assert_redirect_to(&path);
    let stored = Site::find_or_fail(site.id).await?;
    assert_eq!(stored.environment_keys(), ["MAIL_FROM_NAME"]);

    app.post(&path)
        .signed_in_as(&user)
        .from(&path)
        .form([("key", "lower case"), ("value", "x")])
        .await
        .assert_redirect_back_with_errors(&["key"]);

    Ok(())
}

#[laravel::test]
async fn a_saved_server_waits_and_can_only_be_edited_before_start(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let server = Server::factory()
        .recycle(&team)
        .provisioning(0)
        .state(|s, _| s.status(ServerStatus::Waiting))
        .create()
        .await?;
    let url = format!("/servers/{}", server.public_id);
    for page in ["/", "/servers", "/sites/create"] {
        app.get(page)
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("servers.0.status", "waiting")
            .equals("fleet.counts.servers_provisioning", 0);
    }
    app.get(&url)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.status", "waiting")
        .equals("steps.0.status", "pending");
    assert_eq!(server.role, ServerRole::AppDatabase);
    assert!(server.private_ip_address.is_none());
    let edit = [
        ("name", "corrected"),
        ("ip_address", "192.0.2.5"),
        ("ssh_port", "2200"),
        ("role", "database"),
    ];
    app.put(&url).acting_as(&user).form(edit).await.assert_redirect_to(&url);
    let mut saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.ssh_port, 2200);
    assert_eq!(saved.role, ServerRole::Database);
    app.get(&url)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.role", "database")
        .equals("steps.5.label", "Allow SSH only")
        .equals("steps.6.status", "skipped");
    assert_eq!(saved.name, "corrected");
    assert_eq!(saved.ip_address.to_string(), "192.0.2.5");
    let queue = laravel::queue::fake();
    laravel::model::update!(saved {
        host_key: Some("pinned")
    })
    .await?;
    app.post(format!("{url}/provision"))
        .acting_as(&user)
        .from(&url)
        .form([("console_access", "1"), ("address", "192.0.2.1:22")])
        .await
        .assert_redirect_back_with_errors(&["server"]);
    queue.assert_nothing_pushed();
    app.post(format!("{url}/provision"))
        .acting_as(&user)
        .form([("console_access", "1"), ("address", "192.0.2.5:2200")])
        .await
        .assert_redirect_to(&url);
    queue.assert_pushed_where::<app::jobs::ProvisionServer>(|job| job.server.console_access);
    assert!(Server::find_or_fail(server.id).await?.console_access);
    app.put(&url)
        .acting_as(&user)
        .json(json!({"name":"corrected", "ip_address":"192.0.2.5", "ssh_port":2200, "role":"app", "provider":"custom"}))
        .await
        .assert_invalid(&["role"]);
    assert_eq!(Server::find_or_fail(server.id).await?.role, ServerRole::Database);
    app.put(&url)
        .acting_as(&user)
        .from(&url)
        .form(edit)
        .await
        .assert_redirect_back_with_errors(&["server"]);
    Ok(())
}

#[laravel::test]
async fn reveals_are_explicit_audited_and_never_cached(app: Application) -> laravel::Result<()> {
    let (user, team) = support::member(TeamRole::Admin).await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    laravel::model::update!(site {
        environment: "LEGACY=old-private\n"
    })
    .await?;
    assert!(site.environment_config_keys.is_empty());
    let path = format!("/sites/{}/environment", site.public_id);
    let reveal = format!("{path}/reveal");
    for key in ["LEGACY", "UNKNOWN"] {
        app.post(&reveal)
            .signed_in_as(&user)
            .json(json!({"key": key}))
            .await
            .assert_forbidden()
            .assert_header("cache-control", "no-store")
            .assert_dont_see("old-private");
    }
    let value = r#"UniqueValue "Live" #1"#;
    app.post(&path)
        .signed_in_as(&user)
        .from(&path)
        .form([("key", "APP_ENV"), ("value", value)])
        .await
        .assert_redirect_to(&path);
    support::assert_page_hides(
        &app,
        &user,
        &format!("/sites/{}", site.public_id),
        &["UniqueValue", "old-private"],
    )
    .await
    .assert_inertia()
    .component("Sites/Show")
    .equals("env_keys.0.type", "secret")
    .equals("env_keys.1.type", "config");

    let response = app
        .post(&reveal)
        .signed_in_as(&user)
        .json(json!({"key":"APP_ENV"}))
        .await;
    response.assert_ok().assert_header("cache-control", "no-store");
    assert_eq!(response.json(), json!({"value":value}));
    let logs = app::models::AuditLog::query()
        .filter(app::models::AuditLog::action.eq("environment.reveal"))
        .get()
        .await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].actor_name, user.name);
    assert_eq!(logs[0].target, site.domain);
    assert_eq!(logs[0].meta, Some(json!({"key":"APP_ENV"})));
    Ok(())
}

#[laravel::test]
async fn non_managers_cannot_reveal_even_config(app: Application) -> laravel::Result<()> {
    let (user, team) = support::member(TeamRole::Deployer).await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    laravel::model::update!(site {
        environment: "APP_ENV=private\n",
        environment_config_keys: vec![String::from("APP_ENV")]
    })
    .await?;
    let path = format!("/sites/{}/environment/reveal", site.public_id);
    app.post(&path)
        .signed_in_as(&user)
        .json(json!({"key":"APP_ENV"}))
        .await
        .assert_forbidden();
    let (other, _) = support::owner().await?;
    app.post(&path)
        .signed_in_as(&other)
        .json(json!({"key":"APP_ENV"}))
        .await
        .assert_not_found();
    app.post(&path).json(json!({"key":"APP_ENV"})).await.assert_status(401);
    Ok(())
}

#[laravel::test]
async fn secrets_require_a_replacement_to_become_config(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let site = Site::factory().recycle(&team).create().await?;
    let path = format!("/sites/{}/environment", site.public_id);
    for body in [
        json!({"key":"COLOR","value":"blue"}),
        json!({"key":"COLOR","type":"secret"}),
    ] {
        app.post(&path)
            .signed_in_as(&user)
            .from(&path)
            .json(body)
            .await
            .assert_redirect_to(&path);
    }
    let stored = Site::find_or_fail(site.id).await?;
    assert_eq!(stored.environment.as_deref().map(String::as_str), Some("COLOR=blue\n"));
    assert!(stored.environment_config_keys.is_empty());
    for body in [
        json!({"key":"COLOR","type":"config"}),
        json!({"key":"COLOR","type":"config","value":" "}),
        json!({"key":"COLOR","type":"bogus","value":"x"}),
    ] {
        app.post(&path).signed_in_as(&user).json(body).await.assert_status(422);
    }
    app.post(format!("{path}/reveal"))
        .signed_in_as(&user)
        .json(json!({"key":"COLOR"}))
        .await
        .assert_forbidden();
    app.post(&path)
        .signed_in_as(&user)
        .from(&path)
        .form([("key", "COLOR"), ("type", "config"), ("value", "green")])
        .await
        .assert_redirect_to(&path);
    let result = app
        .post(format!("{path}/reveal"))
        .signed_in_as(&user)
        .json(json!({"key":"COLOR"}))
        .await;
    assert_eq!(result.json(), json!({"value":"green"}));
    app.post(&path)
        .signed_in_as(&user)
        .from(&path)
        .form([("key", "COLOR"), ("remove", "1")])
        .await
        .assert_redirect_to(&path);
    assert!(Site::find_or_fail(site.id).await?.environment_config_keys.is_empty());
    Ok(())
}

#[laravel::test]
async fn reveal_limit_is_shared_across_sites_for_the_user(app: Application) -> laravel::Result<()> {
    // A slow machine must not get an attempt back.
    app.freeze_time();
    let (user, team) = support::owner().await?;
    let site = Site::factory().recycle(&team).create().await?;
    let second = Site::factory().recycle(&team).create().await?;
    for attempt in 0..31 {
        let id = if attempt < 30 { site.public_id } else { second.public_id };
        app.post(format!("/sites/{id}/environment/reveal"))
            .signed_in_as(&user)
            .json(json!({"key":"UNKNOWN"}))
            .await
            .assert_status(if attempt < 30 { 403 } else { 429 });
    }
    Ok(())
}

#[laravel::test]
async fn environment_values_reject_nul_and_line_separators(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let site = Site::factory().recycle(&team).create().await?;
    let path = format!("/sites/{}/environment", site.public_id);
    for separator in ['\x0b', '\x0c', '\0', '\u{85}', '\u{2028}', '\u{2029}'] {
        app.post(&path)
            .signed_in_as(&owner)
            .json(json!({"key":"REGION","value":format!("north{separator}APP_DEBUG=true")}))
            .await
            .assert_status(422)
            .assert_invalid(&["value"]);
    }
    assert!(Site::find_or_fail(site.id).await?.environment.is_none());
    queue.assert_nothing_pushed();
    Ok(())
}
