use crate::support;

use crate::support::SignsIn as _;
use app::jobs::{PushEnvironment, RemoveSite, SetUpSite};
use app::models::{
    AuditLog, DeploymentStatus, KeptDatabase, Runtime, Server, ServerRole, ServerStatus, SetupStatus, Site,
    SiteDatabase, Team, User,
};
use laravel::model::{create, update};
use laravel::queue::Job;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use sokmo_engine::{FakeResponse, FakeRunner, RemoteCommand};

pub(crate) const CA: &str = "-----BEGIN CERTIFICATE-----\nU29rbW8=\n-----END CERTIFICATE-----\n";

pub(crate) fn stdin(command: &RemoteCommand) -> String {
    String::from_utf8(command.stdin.clone().unwrap_or_default()).unwrap_or_default()
}

#[laravel::test]
async fn setting_up_a_site_creates_its_database_units_caddy_block_and_env(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let mut site = Site::factory().create().await?;
    update!(site {
        environment: "DATABASE_URL=temporary",
        environment_config_keys: vec!["DATABASE_URL".to_owned()],
    })
    .await?;

    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
        .await
        .assert_succeeded();

    let site = Site::find_or_fail(site.id).await?;
    assert!(site.setup_started_at.is_none());
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    assert_eq!(
        runner.keys(),
        [
            "site.user",
            "site.database",
            "site.directories",
            "site.units",
            "site.caddy",
            "site.scheduler",
            "site.app_key",
            "site.env",
        ]
    );

    let history = runner.history();
    let slug = &site.slug;
    // Named by the site's ID, and marked as made for this site.
    let name = format!("site_{}", site.id);
    let guard = stdin(&history[0]);
    assert!(guard.contains(&format!("sokmo:{}", site.public_id)));
    assert!(!guard.contains("CREATE ROLE"));
    let sql = stdin(&history[1]);
    assert!(sql.contains(&format!("ALTER ROLE \"{name}\" WITH LOGIN PASSWORD '")));
    assert!(sql.contains(&format!("'sokmo:{}'", site.public_id)));
    assert!(history[0].script.contains("runuser -u postgres -- psql"));
    // The site gets its own Unix user, which its units run as.
    assert!(history[0].script.contains(&format!("account 'site_{}'", site.id)));
    assert!(
        history[3]
            .script
            .contains(&format!("/etc/systemd/system/{slug}-web.service"))
    );
    assert!(history[3].script.contains(&format!("User=site_{}", site.id)));
    assert!(history[4].script.contains(&format!("/etc/caddy/sites/{slug}.caddy")));
    assert!(history[4].script.contains(&site.domain));

    // The password is in DATABASE_URL, which reaches the server on stdin only.
    let database = SiteDatabase::first_where(SiteDatabase::site_id.eq(site.id))
        .await?
        .or_abort(404)?;
    assert_eq!(database.name, name);
    // Sokmo's own defaults are Config; the database URL stays Secret.
    assert!(site.environment_config_keys.iter().any(|key| key == "APP_ENV"));
    assert!(!site.environment_config_keys.iter().any(|key| key == "DATABASE_URL"));
    let environment = site.environment.as_deref().or_abort(500)?.clone();
    let url = environment
        .lines()
        .find_map(|line| line.strip_prefix("DATABASE_URL="))
        .or_abort(500)?;
    assert!(url.starts_with(&format!("postgres://{name}:")) && url.ends_with(&format!("@127.0.0.1:5432/{name}")));
    let password = url
        .split(':')
        .nth(2)
        .and_then(|rest| rest.split('@').next())
        .or_abort(500)?;
    assert!(sql.contains(password));
    assert!(
        history
            .iter()
            .all(|command| !command.script.contains(password) && !command.display.contains(password))
    );
    assert!(
        environment.contains("APP_ENV=production\n")
            && environment.contains(&format!("APP_URL=https://{}\n", site.domain))
    );
    assert_eq!(stdin(&history[7]), environment);
    assert_eq!(stdin(&history[2]), environment);

    app.assert_database_has("audit_logs", json!({ "action": "site.setup", "result": "succeeded" }))
        .await;

    Ok(())
}

/// A new site on a server with an agent, whose PostgreSQL answers `said` to the site's own user.
async fn set_up_beside_postgresql(
    app: &Application,
    said: FakeResponse,
    database: &str,
    runtime: Runtime,
) -> laravel::Result<(FakeRunner, Site)> {
    let runner = support::FakeRemote::new().install(app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.15.0 protocol 1 configured"),
    );
    runner.on_key("site.database.sign_in", said);
    let mut site = Site::factory().create().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: app::services::ssh_keys::generate("sokmo@test")?.private_key,
        agent_version: Some("0.15.0"),
    })
    .await?;
    update!(site { database, runtime }).await?;
    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
        .await
        .assert_succeeded();
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    Ok((runner, site))
}

#[laravel::test]
async fn a_new_site_reaches_postgresql_on_its_server_over_the_socket(app: Application) -> laravel::Result<()> {
    for runtime in [Runtime::Rust, Runtime::Go] {
        // sudo has a remark, and PostgreSQL lets the app in.
        let said = FakeResponse::ok()
            .stderr("sudo: unable to resolve host shop")
            .stdout("1");
        let (runner, site) = set_up_beside_postgresql(&app, said, "local", runtime).await?;
        let keys = runner.keys();
        let at = |key: &str| keys.iter().position(|one| one == key).unwrap();
        // The Linux user and the role have to be there before the app's way in can be tried.
        assert!(at("site.database") < at("site.database.sign_in"), "{keys:?}");
        assert!(at("site.database.sign_in") < at("site.env"), "{keys:?}");
        let name = site.database_name();
        let environment = site.environment.as_deref().unwrap();
        let url = environment
            .lines()
            .find_map(|line| line.strip_prefix("DATABASE_URL="))
            .unwrap();
        let password = url.split(':').nth(2).unwrap().split('@').next().unwrap();
        assert_eq!(password.len(), 32);
        assert_eq!(
            url,
            format!("postgres://{name}:{password}@127.0.0.1:5432/{name}?host=/var/run/postgresql")
        );
        let tried = &runner.history()[at("site.database.sign_in")];
        assert_eq!(
            stdin(tried),
            format!("/var/run/postgresql\n5432\n{name}\n{name}\n{password}\n\n\n")
        );
        assert!(tried.script.starts_with(&format!("exec sudo -n -u site_{} ", site.id)));
        assert!(!tried.script.contains(password));
    }
    Ok(())
}

#[laravel::test]
async fn a_site_that_cannot_use_the_socket_gets_the_network_address(app: Application) -> laravel::Result<()> {
    for said in [
        "psql: error: FATAL:  Peer authentication failed for user \"shop\"",
        "psql: error: connection to server on socket \"/var/run/postgresql/.s.PGSQL.5432\" failed: No such file or directory",
        "",
    ] {
        let answer = FakeResponse::exit(2).stdout(said);
        let (_, site) = set_up_beside_postgresql(&app, answer, "local", Runtime::Rust).await?;
        let (name, environment) = (site.database_name(), site.environment.as_deref().unwrap());
        assert!(environment.contains(&format!("@127.0.0.1:5432/{name}\n")), "{said}");
        assert!(!environment.contains("host="), "{said}");
    }
    let yes = || FakeResponse::ok().stdout("1");
    for database in ["sqlite", "none"] {
        let (runner, site) = set_up_beside_postgresql(&app, yes(), database, Runtime::Rust).await?;
        assert!(
            !runner.keys().contains(&"site.database.sign_in".to_owned()),
            "{database}"
        );
        assert!(!site.environment.as_deref().unwrap().contains("host="), "{database}");
    }
    Ok(())
}

#[laravel::test]
async fn a_rejected_caddy_block_fails_the_setup_with_the_reason(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "site.caddy",
        FakeResponse::exit(3).stderr("Caddy rejected the site file, so the previous one was put back."),
    );
    let (owner, team) = support::owner().await?;
    let site = Site::factory().recycle(&team).create().await?;

    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
        .await
        .assert_succeeded();

    let site = Site::find_or_fail(site.id).await?;
    assert!(site.setup_started_at.is_none());
    assert_eq!(site.setup_status, SetupStatus::Failed);
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("setup_stage", "files")
        .etc();
    assert!(
        site.setup_error
            .as_deref()
            .unwrap_or_default()
            .contains("Caddy rejected")
    );
    assert!(!runner.keys().contains(&"site.scheduler".to_owned()));
    assert!(
        AuditLog::query()
            .filter(AuditLog::action.eq("site.setup") & AuditLog::result.eq("failed"))
            .exists()
            .await?
    );

    Ok(())
}

#[laravel::test]
async fn a_site_on_a_provisioning_server_waits(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let site = Site::factory().create().setup_status(SetupStatus::Pending).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        status: ServerStatus::Provisioning
    })
    .await?;

    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
        .await
        .assert_succeeded();

    assert!(runner.keys().is_empty());
    assert_eq!(Site::find_or_fail(site.id).await?.setup_status, SetupStatus::Pending);

    Ok(())
}

#[laravel::test]
async fn saving_the_environment_keeps_the_servers_app_key(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "site.app_key",
        FakeResponse::ok().stdout("APP_KEY=base64:c2VydmVyLWdlbmVyYXRlZC1rZXk="),
    );
    let (user, team) = support::owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        setup_status: SetupStatus::Ok,
        environment: "APP_ENV=production\nAPP_KEY=\n",
        environment_config_keys: vec!["APP_KEY".to_owned()],
    })
    .await?;

    app.post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(&user)
        .form([("key", "MAIL_FROM_NAME"), ("value", "Sokmo")])
        .await
        .assert_redirect();

    let site = Site::find_or_fail(site.id).await?;
    let environment = site.environment.as_deref().or_abort(500)?.clone();
    assert_eq!(site.environment_config_keys.0, ["MAIL_FROM_NAME"]);
    assert!(environment.contains("APP_KEY=base64:c2VydmVyLWdlbmVyYXRlZC1rZXk=\n"));
    let written = runner
        .history()
        .into_iter()
        .find(|command| command.key == "site.env")
        .or_abort(500)?;
    assert_eq!(stdin(&written), environment);
    assert!(environment.contains("MAIL_FROM_NAME=Sokmo"));

    support::assert_page_hides(
        &app,
        &user,
        &format!("/sites/{}/environment", site.public_id),
        &["c2VydmVyLWdlbmVyYXRlZC1rZXk"],
    )
    .await
    .assert_inertia()
    .component("Sites/Show")
    .has("env_keys");

    Ok(())
}

#[laravel::test]
async fn a_site_that_is_not_set_up_gets_its_env_from_the_setup(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let site = Site::factory()
        .recycle(&team)
        .create()
        .setup_status(SetupStatus::Pending)
        .await?;
    app.post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(&owner)
        .form([("key", "REGION"), ("value", "west")])
        .await
        .assert_redirect();
    queue.assert_not_pushed::<PushEnvironment>();
    assert_eq!(Site::find_or_fail(site.id).await?.environment_keys(), ["REGION"]);

    assert!(runner.keys().is_empty());

    Ok(())
}

#[laravel::test]
async fn root_rechecks_ownership_even_after_database_creation(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let site = Site::factory().create().await?;
    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
        .await
        .assert_succeeded();
    assert!(site.databases().exists().await?);
    let retry = support::FakeRemote::new().install(&app);
    retry.on_key(
        "site.user",
        FakeResponse::exit(3).stderr("Sokmo did not make it for this site."),
    );
    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
        .await
        .assert_succeeded();
    assert_eq!(retry.keys(), ["site.user"]);
    assert_eq!(stdin(&runner.history()[0]), stdin(&retry.history()[0]));
    assert_eq!(Site::find_or_fail(site.id).await?.setup_status, SetupStatus::Failed);
    Ok(())
}

#[laravel::test]
async fn app_only_setup_without_a_database_has_no_database_url(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let mut site = Site::factory().create().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    update!(server {
        role: app::models::ServerRole::App,
        ssh_user: "sokmo",
        agent_private_key: &keys.private_key
    })
    .await?;
    update!(site { database: "none" }).await?;
    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
        .await
        .assert_succeeded();
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok);
    assert!(!site.databases().exists().await?);
    assert!(!site.environment.as_deref().unwrap().contains("DATABASE_URL"));
    assert!(!runner.keys().iter().any(|k| k.contains("database")));
    Ok(())
}

#[laravel::test]
async fn remote_setup_probes_falls_back_reads_and_revokes_on_confirmed_delete(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    for fallback in [false, true] {
        let runner = support::FakeRemote::new().install(&app);
        removal_agent(&runner);
        if fallback {
            runner.on(
                |cmd| cmd.key == "database.grant" && stdin(cmd).contains("\"public\":true"),
                FakeResponse::ok().stderr("OpenSSL diagnostic").stdout(CA),
            );
            runner.on(
                |cmd| cmd.key == "database.probe" && cmd.script.contains("10.9.2.5"),
                FakeResponse::exit(1),
            );
        }
        let mut site = Site::factory().recycle(&team).create().await?;
        let mut web = Server::find_or_fail(site.server_id).await?;
        let db = Server::factory()
            .recycle(&team)
            .create()
            .role(ServerRole::Database)
            .ip_address(std::net::IpAddr::from([203, 0, 113, 4]))
            .private_ip_address(Some(std::net::IpAddr::from([10, 9, 2, 5])))
            .await?;
        assert_eq!(db.required_agent().await?, (0, 7, 5));
        let keys = app::services::ssh_keys::generate("sokmo@test")?;
        update!(web {
            role: ServerRole::App,
            ssh_user: "sokmo",
            agent_private_key: &keys.private_key,
            private_ip_address: Some(std::net::IpAddr::from([10, 9, 1, 4]))
        })
        .await?;
        update!(site {
            database: "server",
            database_server_id: Some(db.id)
        })
        .await?;
        assert_eq!(db.required_agent().await?, (0, 8, 0));
        share_a_network(&web, &db).await?;
        Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
            .await
            .assert_succeeded();
        let site = Site::find_or_fail(site.id).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
        assert_eq!(
            site.database_network.as_deref(),
            Some(if fallback { "public" } else { "private" })
        );
        let url = site
            .environment
            .as_deref()
            .unwrap()
            .lines()
            .find_map(|s| s.strip_prefix("DATABASE_URL="))
            .unwrap();
        assert!(url.contains(if fallback {
            "@203.0.113.4:5432/"
        } else {
            "@10.9.2.5:5432/"
        }));
        let db = Server::find_or_fail(db.id).await?;
        assert_eq!(db.postgres_ca_pem.as_deref(), fallback.then_some(CA));
        let commands = runner.history();
        let install = commands.iter().position(|c| c.key == "site.pg-ca");
        if fallback {
            assert!(url.ends_with(&format!(
                "?sslmode=verify-full&sslrootcert={}/shared/pg-ca.pem",
                site.base_dir()
            )));
            let index = install.unwrap();
            assert_eq!(stdin(&commands[index]), CA);
            assert_eq!(
                commands[index].script,
                format!(
                    "sudo -n /usr/sbin/sokmo-agent --owner {} site pg-ca {}",
                    site.public_id, site.id
                )
            );
            assert!(
                commands[index + 1..]
                    .iter()
                    .any(|c| c.key == "site.env" && stdin(c).contains(url))
            );
            assert_eq!(db.required_agent().await?, (0, 8, 2));
            assert_eq!(web.required_agent().await?, (0, 8, 2));
        } else {
            assert!(!url.contains('?'));
            assert_eq!(install, None);
            assert_eq!(db.required_agent().await?, (0, 8, 0));
            assert_eq!(web.required_agent().await?, (0, 8, 1));
        }
        assert!(!site.environment_config_keys.iter().any(|k| k == "DATABASE_URL"));
        let password = url.split(':').nth(2).unwrap().split('@').next().unwrap();
        let history = runner.history();
        assert!(
            history
                .iter()
                .all(|cmd| !cmd.script.contains(password) && !cmd.display.contains(password))
        );
        assert_eq!(
            history.iter().filter(|c| c.key == "database.revoke").count(),
            usize::from(fallback)
        );
        assert_eq!(
            history
                .iter()
                .filter(|c| c.key == "database.grant" && stdin(c).contains(password))
                .count(),
            if fallback { 2 } else { 1 }
        );
        assert!(!serde_json::to_string(&AuditLog::query().get().await?)?.contains(password));
        runner.on_key(
            "site.database.status",
            FakeResponse::ok().stdout(r#"{"version":18,"bytes":2048,"connections":1,"tables":2,"largest":[]}"#),
        );
        let path = format!("/sites/{}", site.public_id);
        let page = app.get(&path).acting_as(&owner).await.assert_inertia();
        page.equals("database_host.name", &db.name);
        page.reload_only(&["database"]).await.equals("database.facts.tables", 2);
        runner.on_key(
            "database.sizes",
            FakeResponse::ok()
                .stdout(format!("{}|2048", site.database_name()))
                .stdout("unrelated|4096"),
        );
        let before = runner.history().len();
        let response = app.get(format!("/servers/{}", db.public_id)).acting_as(&owner).await;
        response.assert_ok();
        let page = response.assert_inertia();
        page.component("Servers/Show")
            .equals("databases.0.site_id", site.public_id)
            .equals("databases.0.app_server", &web.name)
            .equals("databases.0.app_server_id", web.public_id)
            .equals("databases.0.status", site.status)
            .missing("database_sizes");
        assert_eq!(runner.history().len(), before);
        page.reload_only(&["database_sizes"])
            .await
            .equals("database_sizes", serde_json::json!({(site.database_name()): 2048}))
            .missing("databases");
        assert_eq!(runner.history().len(), before + 1);
        assert!(
            runner
                .history()
                .iter()
                .any(|cmd| cmd.key == "site.database.status" && cmd.script.contains("db remote"))
        );
        let cards = app::http::resources::ServerCard::load(team.id, Server::in_project(team.id, None)).await?;
        let card = cards.iter().find(|s| s.id == db.public_id).unwrap();
        assert_eq!(card.database_count, Some(1));
        let hosted = card.hosted.as_deref().unwrap();
        assert_eq!(hosted[0].site_id, site.public_id);
        assert_eq!(hosted[0].network, site.database_network);
        assert!(cards.iter().find(|s| s.id == web.public_id).unwrap().hosted.is_none());
        app.delete(&path)
            .signed_in_as(&owner)
            .json(json!({"confirmation":"wrong","forget":false,"logins":[]}))
            .await
            .assert_invalid(&["confirmation"])
            .assert_see("Enter the site name to confirm.");
        enable_agent(db.id).await?;
        app.delete(&path)
            .signed_in_as(&owner)
            .json(json!({
                "confirmation":site.name,"forget":false,"drop_database":fallback,"logins":logins(&site).await?,
            }))
            .await
            .assert_redirect();
        Box::pin(app.job(removal(&site).await?).into_future())
            .await
            .assert_succeeded();
        assert!(Site::find(site.id).await?.is_none());
        let history = runner.history();
        let remove = history.last().unwrap();
        assert_eq!(remove.key, "site.remove");
        assert!(!remove.script.contains("--drop-database"));
        let revoke = history.iter().rev().find(|cmd| cmd.key == "database.revoke").unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&stdin(revoke))?["drop_database"],
            fallback
        );
    }
    Ok(())
}

#[laravel::test]
async fn replacing_a_managed_url_requires_successful_revoke_and_keeps_the_data(
    app: Application,
) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let _queue = laravel::queue::fake();
    let mut site = Site::factory().recycle(&team).create().await?;
    let host = Server::factory()
        .recycle(&team)
        .create()
        .role(app::models::ServerRole::Database)
        .await?;
    update!(site {
        database: "server",
        database_server_id: Some(host.id),
        database_network: Some("private"),
        setup_status: SetupStatus::Ok,
        environment: "DATABASE_URL=old"
    })
    .await?;
    let path = format!("/sites/{}/environment", site.public_id);
    let change = json!({"key":"DATABASE_URL","value":"new"});
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("database.revoke", FakeResponse::exit(1));
    app.post(&path)
        .signed_in_as(&owner)
        .json(change.clone())
        .await
        .assert_redirect();
    assert!(runner.keys().is_empty());
    Box::pin(app.job(support::environment_job(&site).await?).into_future())
        .await
        .assert_succeeded();
    assert_eq!(Site::find_or_fail(site.id).await?.environment_status(), Some("failed"));
    assert_eq!(Site::find_or_fail(site.id).await?.database_server_id, Some(host.id));
    let runner = support::FakeRemote::new().install(&app);
    app.post(&path)
        .signed_in_as(&owner)
        .json(change)
        .await
        .assert_redirect();
    Box::pin(app.job(support::environment_job(&site).await?).into_future())
        .await
        .assert_succeeded();
    let saved = Site::find_or_fail(site.id).await?;
    assert_eq!(saved.database, "none");
    assert!(saved.database_server_id.is_none());
    assert!(saved.environment.as_deref().unwrap().contains("DATABASE_URL=new"));
    assert_eq!(runner.keys(), ["site.app_key", "database.revoke", "site.env"]);
    assert!(stdin(&runner.history()[1]).contains("\"drop_database\":false"));
    Ok(())
}

#[laravel::test]
async fn a_slow_database_revoke_allows_health_writes_but_blocks_competing_saves(
    app: Application,
) -> laravel::Result<()> {
    use app::actions::health;
    use app::models::SiteStatus;
    let _queue = laravel::queue::fake();
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("database.revoke");
    let runner = remote.install(&app);
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    let db = Server::factory()
        .recycle(&team)
        .create()
        .role(app::models::ServerRole::Database)
        .await?;
    update!(site {
        database: "server",
        database_server_id: Some(db.id),
        database_network: Some("private"),
        setup_status: SetupStatus::Ok,
        environment: "DATABASE_URL=old"
    })
    .await?;
    let path = format!("/sites/{}/environment", site.public_id);
    app.post(&path)
        .signed_in_as(&owner)
        .json(json!({"key":"DATABASE_URL", "value":"new"}))
        .await
        .assert_redirect();
    let job = support::environment_job(&site).await?;
    let save = async { Box::pin(app.job(job).into_future()).await };
    tokio::pin!(save);
    tokio::select! {
        _ = &mut save => panic!("revoke did not pause"),
        () = pause.started.notified() => {}
    }
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        health::check_all(&sokmo_engine::FakeHealthChecker::always(503)).await?;
        let current = Site::find_or_fail(site.id).await?;
        assert_eq!(current.status, SiteStatus::Down);
        assert!(current.database_revoking_at.is_some());
        // The app answered with the new address, so nothing may bring the old one back.
        assert_eq!(current.environment.as_deref().unwrap(), "DATABASE_URL=new\n");
        app.post(&path)
            .signed_in_as(&owner)
            .json(json!({"key":"REGION", "value":"west"}))
            .await
            .assert_invalid(&["key"]);
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("site writes blocked by SSH")?;
    pause.resume.notify_one();
    save.await.assert_succeeded();
    let saved = Site::find_or_fail(site.id).await?;
    assert!(saved.database_revoking_at.is_none());
    assert_eq!(saved.status, SiteStatus::Down);
    assert_eq!(saved.environment.as_deref().unwrap(), "DATABASE_URL=new\n");
    assert_eq!(
        runner.keys(),
        [
            "site.app_key",
            "site.env",
            "site.restart",
            "site.status",
            "database.revoke"
        ]
    );
    Ok(())
}

/// A running site whose database is on another server.
pub async fn live_with_remote_database(team: &app::models::Team) -> laravel::Result<Site> {
    let (mut site, _) = support::site_with_releases(team, 1).await?;
    support::seed_secrets(&mut site).await?;
    let environment = format!("APP_KEY=kept\nDATABASE_URL={}\n", support::DATABASE_URL);
    update!(site {
        setup_status: SetupStatus::Ok,
        environment: environment.as_str(),
    })
    .await?;
    laravel::model::create!(SiteDatabase {
        site: &site,
        name: site.database_name(),
        username: site.database_name()
    })
    .await?;
    Ok(site)
}

pub const NEW_URL: &str = "postgres://shop:other@db.example.com:5432/shop";

#[laravel::test(app = support::single_health_attempt)]
async fn the_old_database_stays_open_when_the_app_fails_with_the_new_address(app: Application) -> laravel::Result<()> {
    use sokmo_engine::{FakeHealth, FakeHealthChecker};
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    for change in [
        json!({"key": "DATABASE_URL", "value": NEW_URL}),
        json!({"key": "DATABASE_URL", "remove": true}),
    ] {
        let site = live_with_remote_database(&team).await?;
        let path = format!("/sites/{}/environment", site.public_id);
        let runner = support::FakeRemote::new()
            .with_health(FakeHealthChecker::always(500))
            .install(&app);
        app.post(&path)
            .signed_in_as(&owner)
            .json(&change)
            .await
            .assert_redirect();
        assert!(
            Site::find_or_fail(site.id).await?.environment_restart,
            "a live site always restarts"
        );
        Box::pin(app.job(support::environment_job(&site).await?).into_future())
            .await
            .assert_succeeded();
        // Written and restarted with the new address, and then again with the old one.
        assert_eq!(
            runner.keys(),
            [
                "site.app_key",
                "site.env",
                "site.restart",
                "site.app_key",
                "site.env",
                "site.restart",
                "site.status"
            ]
        );
        let history = runner.history();
        assert!(!stdin(&history[1]).contains(support::DATABASE_URL));
        assert_eq!(stdin(&history[4]), site.environment.as_deref().unwrap().as_str());
        let failed = Site::find_or_fail(site.id).await?;
        assert_eq!(failed.database_server_id, site.database_server_id);
        assert_eq!(failed.database_network, site.database_network);
        assert_eq!(failed.environment.as_deref(), site.environment.as_deref());
        assert_eq!(failed.databases().count().await?, 1);
        assert_eq!(failed.environment_status(), Some("failed"));
        let reason = failed.environment_error.clone().unwrap();
        assert!(
            reason.contains("/up returned HTTP 500") && reason.contains("old one is back"),
            "{reason}"
        );
        assert!(reason.contains("does not answer"), "{reason}");

        // The app works again with the old address, and the person goes on with something else.
        let runner = support::FakeRemote::new()
            .with_health(FakeHealthChecker::new([
                FakeHealth::Status(500),
                FakeHealth::Status(200),
            ]))
            .install(&app);
        app.post(format!("{path}/apply"))
            .acting_as(&owner)
            .await
            .assert_redirect();
        let retried = Site::find_or_fail(site.id).await?;
        assert_eq!(retried.environment_changes.0, ["DATABASE_URL"]);
        Box::pin(app.job(support::environment_job(&site).await?).into_future())
            .await
            .assert_succeeded();
        assert!(!runner.keys().contains(&"database.revoke".to_owned()));
        let failed = Site::find_or_fail(site.id).await?;
        let reason = failed.environment_error.unwrap();
        assert!(reason.contains("the app works with it"), "{reason}");
        app.post(&path)
            .signed_in_as(&owner)
            .json(json!({"key": "REGION", "value": "west"}))
            .await
            .assert_valid(&["key"]);
        let saved = Site::find_or_fail(site.id).await?;
        assert!(saved.pending_database_url.is_none() && !saved.environment_restart);
        assert_eq!(saved.environment_changes.0, ["REGION"]);
        assert!(saved.environment.as_deref().unwrap().contains(support::DATABASE_URL));
    }
    Ok(())
}

#[laravel::test]
async fn a_new_database_address_stays_when_nobody_knows_whether_the_app_has_it(
    app: Application,
) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live_with_remote_database(&team).await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("site.restart", FakeResponse::exit(255));
    app.post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(&owner)
        .json(json!({"key": "DATABASE_URL", "value": NEW_URL}))
        .await
        .assert_redirect();
    Box::pin(app.job(support::environment_job(&site).await?).into_future())
        .await
        .assert_succeeded();
    assert_eq!(
        runner.keys(),
        ["site.app_key", "site.env", "site.restart"],
        "the old one does not go back"
    );
    let failed = Site::find_or_fail(site.id).await?;
    assert!(failed.database_switch_open && failed.pending_database_url.is_some());
    let reason = failed.environment_error.unwrap();
    assert!(reason.contains("does not know which database"), "{reason}");

    // The next try finishes it.
    app.travel(9.minutes());
    let runner = support::FakeRemote::new().install(&app);
    app.post(format!("/sites/{}/environment/apply", site.public_id))
        .acting_as(&owner)
        .await
        .assert_redirect();
    Box::pin(app.job(support::environment_job(&site).await?).into_future())
        .await
        .assert_succeeded();
    assert!(runner.keys().contains(&"database.revoke".to_owned()));
    let saved = Site::find_or_fail(site.id).await?;
    assert!(saved.environment_error.is_none() && !saved.database_switch_open);
    assert!(saved.environment.as_deref().unwrap().contains(NEW_URL));
    Ok(())
}

#[laravel::test]
async fn a_failed_write_or_restart_keeps_the_managed_database(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    for (step, keys) in [
        ("site.env", vec!["site.app_key", "site.env"]),
        (
            "site.restart",
            vec![
                "site.app_key",
                "site.env",
                "site.restart",
                "site.app_key",
                "site.env",
                "site.restart",
                "site.status",
            ],
        ),
    ] {
        let site = live_with_remote_database(&team).await?;
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(step, FakeResponse::exit(1).stderr(NEW_URL));
        app.post(format!("/sites/{}/environment", site.public_id))
            .signed_in_as(&owner)
            .json(json!({"key": "DATABASE_URL", "value": NEW_URL}))
            .await
            .assert_redirect();
        Box::pin(app.job(support::environment_job(&site).await?).into_future())
            .await
            .assert_succeeded();
        assert_eq!(runner.keys(), keys);
        let failed = Site::find_or_fail(site.id).await?;
        assert_eq!(failed.database_switch_open, step == "site.env");
        assert_eq!(failed.environment.as_deref(), site.environment.as_deref());
        assert_eq!(failed.database_server_id, site.database_server_id);
        assert_eq!(failed.databases().count().await?, 1);
        assert_eq!(failed.environment_status(), Some("failed"));
        assert!(!failed.environment_error.unwrap().contains("other@"));
    }
    Ok(())
}

#[laravel::test]
async fn the_old_login_closes_last_and_can_be_closed_later(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live_with_remote_database(&team).await?;
    let path = format!("/sites/{}/environment", site.public_id);
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("database.revoke", FakeResponse::exit(1));
    app.post(&path)
        .signed_in_as(&owner)
        .json(json!({"key": "DATABASE_URL", "value": NEW_URL}))
        .await
        .assert_redirect();
    Box::pin(app.job(support::environment_job(&site).await?).into_future())
        .await
        .assert_succeeded();
    let keys = [
        "site.app_key",
        "site.env",
        "site.restart",
        "site.status",
        "database.revoke",
    ];
    assert_eq!(runner.keys(), keys);
    let half = Site::find_or_fail(site.id).await?;
    // The app writes to its new database now, so nothing may take it back to the old one.
    assert!(half.environment.as_deref().unwrap().contains(NEW_URL));
    assert_eq!(half.database_server_id, site.database_server_id);
    assert_eq!(app::actions::databases::tunnel_address(&half).await?, None);
    let reason = half.environment_error.unwrap();
    assert!(reason.contains("uses its new database"), "{reason}");
    app.post(&path)
        .signed_in_as(&owner)
        .json(json!({"key": "REGION", "value": "west"}))
        .await
        .assert_invalid(&["key"]);

    // The server may have closed the login before the first attempt failed.
    for (step, code) in [("site.env", 255), ("site.restart", 255), ("site.restart", 1)] {
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(step, FakeResponse::exit(code));
        app.post(format!("{path}/apply"))
            .acting_as(&owner)
            .await
            .assert_redirect();
        Box::pin(app.job(support::environment_job(&site).await?).into_future())
            .await
            .assert_succeeded();
        let failed = Site::find_or_fail(site.id).await?;
        assert!(failed.environment.as_deref().unwrap().contains(NEW_URL));
        assert!(!failed.environment_error.unwrap().contains("login is still open"));
        if code == 255 {
            app.travel(9.minutes());
        }
    }

    let runner = support::FakeRemote::new().install(&app);
    app.post(format!("{path}/apply"))
        .acting_as(&owner)
        .await
        .assert_redirect();
    Box::pin(app.job(support::environment_job(&site).await?).into_future())
        .await
        .assert_succeeded();
    assert_eq!(runner.keys(), keys);
    let done = Site::find_or_fail(site.id).await?;
    assert_eq!(done.environment_status(), Some("applied"));
    assert_eq!((done.database.as_str(), done.database_server_id), ("none", None));
    assert!(done.pending_database_url.is_none());
    assert_eq!(done.databases().count().await?, 0);
    Ok(())
}

/// The worker ended when the app ran with its new address already. Orders may be in that database.
#[laravel::test(app = support::single_health_attempt)]
async fn a_switch_that_was_cut_off_never_goes_back_by_itself(app: Application) -> laravel::Result<()> {
    use app::actions::recovery;
    use sokmo_engine::FakeHealthChecker;
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let before = live_with_remote_database(&team).await?;
    let mut host = Server::find_or_fail(before.database_server_id.unwrap()).await?;
    update!(host {
        private_ip_address: Some(std::net::IpAddr::from([10, 0, 0, 8]))
    })
    .await?;
    let path = format!("/sites/{}/environment", before.public_id);
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("site.restart");
    remote.install(&app);
    app.post(&path)
        .signed_in_as(&owner)
        .json(json!({"key": "DATABASE_URL", "value": NEW_URL}))
        .await
        .assert_redirect();
    {
        let job = support::environment_job(&before).await?;
        let cut_off = async { Box::pin(app.job(job).into_future()).await };
        tokio::pin!(cut_off);
        tokio::select! {
            _ = &mut cut_off => panic!("the job did not pause"),
            () = pause.started.notified() => {}
        }
    }
    app.travel((recovery::ENVIRONMENT_LOST_AFTER_MINUTES + 1).minutes());
    assert_eq!(recovery::recover_lost_runs().await?.environments, 1);

    // The retry finds an app that does not answer, or cannot even reach the server.
    let refused = support::FakeRemote::new().refusing("no route");
    let silent = support::FakeRemote::new().with_health(FakeHealthChecker::always(500));
    for remote in [refused, silent] {
        let runner = remote.install(&app);
        app.post(format!("{path}/apply"))
            .acting_as(&owner)
            .await
            .assert_redirect();
        Box::pin(app.job(support::environment_job(&before).await?).into_future())
            .await
            .assert_succeeded();
        for command in runner.history().iter().filter(|command| command.key == "site.env") {
            assert!(stdin(command).contains(NEW_URL));
        }
        assert!(!runner.keys().contains(&"database.revoke".to_owned()));
        app.post(&path)
            .signed_in_as(&owner)
            .json(json!({"key": "REGION", "value": "west"}))
            .await
            .assert_invalid(&["key"]);
    }
    let unsure = Site::find_or_fail(before.id).await?;
    let reason = unsure.environment_error.clone().unwrap();
    assert!(reason.contains("keeps the new address"), "{reason}");
    assert_eq!(unsure.databases().count().await?, 1);

    // A setup writes `.env` too.
    let remote = support::FakeRemote::new();
    let web = Server::find_or_fail(before.server_id).await?;
    let connection = app::services::remote::Remote::connect(&remote, &web).await?;
    app::actions::environments::push(&connection, &mut unsure.clone()).await?;
    assert!(stdin(&remote.runner.history()[1]).contains(NEW_URL));

    // Only a person takes the old one again.
    app.post(&path)
        .signed_in_as(&owner)
        .json(json!({"key": "DATABASE_URL", "value": support::DATABASE_URL}))
        .await
        .assert_redirect();
    let runner = support::FakeRemote::new().install(&app);
    Box::pin(app.job(support::environment_job(&before).await?).into_future())
        .await
        .assert_succeeded();
    assert_eq!(
        runner.keys(),
        ["site.app_key", "site.env", "site.restart", "site.status"]
    );
    assert!(stdin(&runner.history()[1]).contains(support::DATABASE_URL));
    let back = Site::find_or_fail(before.id).await?;
    assert_eq!(back.environment_status(), Some("applied"));
    assert_eq!(back.database_server_id, before.database_server_id);

    // The next change is a new one, which can go back.
    app.post(&path)
        .signed_in_as(&owner)
        .json(json!({"key": "DATABASE_URL", "value": NEW_URL}))
        .await
        .assert_redirect();
    support::FakeRemote::new()
        .with_health(FakeHealthChecker::always(500))
        .install(&app);
    Box::pin(app.job(support::environment_job(&before).await?).into_future())
        .await
        .assert_succeeded();
    let reason = Site::find_or_fail(before.id).await?.environment_error.unwrap();
    assert!(reason.contains("old one is back"), "{reason}");
    Ok(())
}

/// A deploy lost its connection while it switched, so something runs, and the old login must stay.
#[laravel::test]
async fn no_new_database_while_nobody_knows_the_live_release(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let mut site = live_with_remote_database(&team).await?;
    update!(site {
        status: app::models::SiteStatus::Down,
        current_release_id: None::<u64>
    })
    .await?;
    let path = format!("/sites/{}/environment", site.public_id);
    for change in [
        json!({"key": "DATABASE_URL", "value": NEW_URL}),
        json!({"key": "DATABASE_URL", "remove": true}),
    ] {
        app.post(&path)
            .signed_in_as(&owner)
            .json(&change)
            .await
            .assert_status(422)
            .assert_invalid(&["key"]);
    }
    assert!(Site::find_or_fail(site.id).await?.pending_database_url.is_none());
    queue.assert_nothing_pushed();

    // A change that failed before the release got lost.
    update!(site {
        pending_database_url: Some(NEW_URL),
        environment_id: laravel::str::uuid(),
        environment_error: Some("failed"),
        environment_changes: vec!["DATABASE_URL".to_owned()],
    })
    .await?;
    app.post(format!("{path}/apply"))
        .acting_as(&owner)
        .await
        .assert_invalid(&["key"]);
    queue.assert_nothing_pushed();
    assert!(runner.keys().is_empty());
    Ok(())
}

#[laravel::test]
async fn the_same_address_again_still_closes_the_old_login(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    for change in [
        json!({"key": "DATABASE_URL", "value": NEW_URL}),
        json!({"key": "DATABASE_URL", "remove": true}),
    ] {
        let site = live_with_remote_database(&team).await?;
        for closes in [false, true] {
            let runner = support::FakeRemote::new().install(&app);
            if !closes {
                runner.on_key("database.revoke", FakeResponse::exit(1));
            }
            app.post(format!("/sites/{}/environment", site.public_id))
                .signed_in_as(&owner)
                .json(&change)
                .await
                .assert_redirect();
            Box::pin(app.job(support::environment_job(&site).await?).into_future())
                .await
                .assert_succeeded();
            assert!(
                runner.keys().contains(&"database.revoke".to_owned()),
                "{:?}",
                runner.keys()
            );
        }
        let done = Site::find_or_fail(site.id).await?;
        assert_eq!(
            (done.environment_status(), done.database_server_id),
            (Some("applied"), None)
        );
    }
    Ok(())
}

/// Laravel reads `DB_URL` first, so `DATABASE_URL` alone moves nothing.
#[laravel::test]
async fn a_php_app_that_still_uses_its_database_keeps_the_login(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    for (db_url, change, keeps) in [
        (
            "postgres://NAME:remote-password@10.0.0.8:5432/NAME",
            json!({"value": NEW_URL}),
            Some(true),
        ),
        (
            "postgres://NAME:remote-password@10.0.0.8:5432/NAME",
            json!({"remove": true}),
            Some(true),
        ),
        ("\"${DATABASE_URL}\"", json!({"value": NEW_URL}), Some(false)),
        ("\"${DATABASE_URL}\"", json!({"remove": true}), Some(false)),
        (
            "postgres://db.example.com/orders",
            json!({"value": NEW_URL}),
            Some(false),
        ),
        // Laravel before 11 reads `DATABASE_URL` itself.
        (
            "",
            json!({"value": "postgres://NAME:remote-password@10.0.0.8/NAME"}),
            Some(true),
        ),
        ("", json!({"value": NEW_URL}), Some(false)),
        // Nobody can tell where this leads.
        (
            "\"postgres://${DB_USER}@10.0.0.8/shop\"",
            json!({"value": NEW_URL}),
            None,
        ),
        (
            "\nDB_CONNECTION=pgsql\nDB_HOST=\"${DB_SERVER}\"\nDB_DATABASE=NAME",
            json!({"value": NEW_URL}),
            None,
        ),
    ] {
        let mut site = live_with_remote_database(&team).await?;
        let mut host = Server::find_or_fail(site.database_server_id.unwrap()).await?;
        update!(host {
            private_ip_address: Some(std::net::IpAddr::from([10, 0, 0, 8]))
        })
        .await?;
        let name = site.database_name();
        let own = format!("postgres://{name}:remote-password@10.0.0.8:5432/{name}");
        let db_url = db_url.replace("NAME", &name);
        update!(site {
            runtime: app::models::Runtime::Php,
            environment: format!("APP_KEY=kept\nDATABASE_URL={own}\nDB_URL={db_url}\n"),
        })
        .await?;
        let mut body = change.clone();
        body["key"] = json!("DATABASE_URL");
        if let Some(value) = change["value"].as_str() {
            body["value"] = json!(value.replace("NAME", &name));
        }
        let answer = app
            .post(format!("/sites/{}/environment", site.public_id))
            .signed_in_as(&owner)
            .json(&body)
            .await;
        let Some(keeps) = keeps else {
            answer.assert_invalid(&["key"]);
            continue;
        };
        answer.assert_redirect();
        let saved = Site::find_or_fail(site.id).await?;
        assert_eq!(saved.pending_database_url.is_none(), keeps, "{db_url} {change}");
        assert_eq!(
            !saved
                .environment
                .as_deref()
                .unwrap()
                .contains(&format!("DATABASE_URL={own}")),
            keeps
        );
    }
    Ok(())
}

/// What the app reads after all keys of an update decides, whatever comes first, and once more before the
/// login ends.
#[laravel::test(app = support::single_health_attempt)]
async fn a_php_app_loses_its_login_only_when_nothing_leads_to_its_database(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    const OWN: &str = "postgres://NAME:remote-password@10.0.0.8:5432/NAME";
    const ELSEWHERE: (&str, &str) = ("DATABASE_URL", NEW_URL);
    let parts = "DB_CONNECTION=pgsql\nDB_HOST=10.0.0.8\nDB_PORT=5432\nDB_DATABASE=NAME\nDB_USERNAME=NAME\n";
    let follows = format!("DATABASE_URL={OWN}\nDB_URL=\"${{DATABASE_URL}}\"\n");
    let with_parts = format!("{follows}{parts}");
    let other_name = format!("{OWN}?dbname=orders");
    let remove: &[(&str, &str)] = &[];
    for (environment, changes, keeps) in [
        // Both in one update.
        (&follows, &[ELSEWHERE, ("DB_URL", OWN)][..], true),
        (&follows, &[("DB_URL", OWN), ELSEWHERE], true),
        (
            &follows,
            &[ELSEWHERE, ("DB_URL", "postgres://db.example.com/orders")],
            false,
        ),
        // Laravel falls back to the parts when there is no address.
        (&with_parts, remove, true),
        // The connection can come from the app's own files.
        (&with_parts.replace("DB_CONNECTION=pgsql\n", ""), remove, true),
        (&follows, remove, false),
        // Laravel before 11 has no `DB_URL`, and takes the name from the path.
        (&format!("DATABASE_URL={OWN}\n"), &[("DATABASE_URL", &other_name)], true),
        (
            &format!("DATABASE_URL={OWN}\n"),
            &[("DATABASE_URL", &format!("{OWN}?database=orders"))],
            false,
        ),
    ] {
        let mut site = php_with_remote_database(&team, environment).await?;
        let name = site.database_name();
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.15.0 protocol 1 configured"),
        );
        let path = format!("/sites/{}/environment", site.public_id);
        if changes.is_empty() {
            app.post(&path)
                .signed_in_as(&owner)
                .json(json!({"key": "DATABASE_URL", "remove": true, "restart": true}))
                .await
                .assert_redirect();
        } else {
            let entries: Vec<_> = changes
                .iter()
                .map(|(key, value)| json!({"key": key, "value": value.replace("NAME", &name), "expand": false}))
                .collect();
            app.post(format!("{path}/import"))
                .signed_in_as(&owner)
                .json(json!({ "entries": entries, "restart": true }))
                .await
                .assert_redirect();
        }
        Box::pin(app.job(support::environment_job(&site).await?).into_future())
            .await
            .assert_succeeded();
        let revoked = runner.keys().contains(&"database.revoke".to_owned());
        assert_eq!(!revoked, keeps, "{environment} {changes:?}");
        let sent = runner.history();
        let sent = stdin(sent.iter().rfind(|command| command.key == "site.env").unwrap());
        let server = site.database_server_id;
        site = Site::find_or_fail(site.id).await?;
        assert_eq!(
            site.environment_status(),
            Some("applied"),
            "{:?}",
            site.environment_error
        );
        assert_eq!(site.database_server_id == server, keeps);
        assert!(site.pending_database_url.is_none() && !site.database_switch_open);
        assert_eq!(sent, site.environment.as_deref().unwrap().as_str());
        assert!(!sent.contains(&format!("DATABASE_URL={}\n", OWN.replace("NAME", &name))) || changes.is_empty());
        assert!(!sent.contains("${DATABASE_URL}"), "{sent}");
    }
    Ok(())
}

/// An update that was queued before the panel knew this, or whose site got its own address meanwhile.
#[laravel::test(app = support::single_health_attempt)]
async fn the_job_asks_again_before_it_closes_a_login(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (_, team) = support::owner().await?;
    for live in [true, false] {
        let own = "DB_URL=postgres://NAME:remote-password@10.0.0.8:5432/NAME\n";
        let mut site = php_with_remote_database(&team, own).await?;
        if !live {
            update!(site {
                current_release_id: None::<u64>
            })
            .await?;
        }
        update!(site {
            pending_database_url: Some(NEW_URL),
            environment_id: laravel::str::uuid(),
            environment_pending_at: laravel::now(),
            environment_restart: live,
            environment_changes: vec!["DATABASE_URL".to_owned()],
        })
        .await?;
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.15.0 protocol 1 configured"),
        );
        Box::pin(app.job(support::environment_job(&site).await?).into_future())
            .await
            .assert_succeeded();
        assert!(
            !runner.keys().contains(&"database.revoke".to_owned()),
            "{:?}",
            runner.keys()
        );
        let done = Site::find_or_fail(site.id).await?;
        let status = if live { "applied" } else { "saved" };
        assert_eq!(done.environment_status(), Some(status), "{:?}", done.environment_error);
        assert_eq!(done.database_server_id, site.database_server_id);
        assert!(done.pending_database_url.is_none());
        assert!(done.environment.as_deref().unwrap().contains(NEW_URL));
    }
    Ok(())
}

/// `NAME` stands for the name of its database, which is on 10.0.0.8.
async fn php_with_remote_database(team: &app::models::Team, environment: &str) -> laravel::Result<Site> {
    let mut site = live_with_remote_database(team).await?;
    let mut host = Server::find_or_fail(site.database_server_id.unwrap()).await?;
    update!(host {
        private_ip_address: Some(std::net::IpAddr::from([10, 0, 0, 8]))
    })
    .await?;
    let environment = environment.replace("NAME", &site.database_name());
    update!(site {
        runtime: app::models::Runtime::Php,
        php_version: "8.4",
        environment: format!("APP_KEY=kept\n{environment}"),
    })
    .await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: app::services::ssh_keys::generate("sokmo@test")?.private_key,
        agent_version: Some("0.15.0"),
    })
    .await?;
    Ok(site)
}

/// Another way to write the address of the same database is no other database.
#[laravel::test]
async fn the_address_of_the_own_database_never_closes_it(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live_with_remote_database(&team).await?;
    let mut host = Server::find_or_fail(site.database_server_id.unwrap()).await?;
    update!(host {
        private_ip_address: Some(std::net::IpAddr::from([10, 0, 0, 8]))
    })
    .await?;
    let name = site.database_name();
    for url in [
        format!("postgres://shop:remote-password@10.0.0.8/{name}?sslmode=disable"),
        format!("postgres:///{name}?host=10.0.0.8&user=shop&password=remote-password&sslmode=disable"),
    ] {
        let runner = support::FakeRemote::new().install(&app);
        app.post(format!("/sites/{}/environment", site.public_id))
            .signed_in_as(&owner)
            .json(json!({"key": "DATABASE_URL", "value": url}))
            .await
            .assert_redirect();
        Box::pin(app.job(support::environment_job(&site).await?).into_future())
            .await
            .assert_succeeded();
        assert_eq!(runner.keys(), ["site.app_key", "site.env"], "{url}");
        let saved = Site::find_or_fail(site.id).await?;
        assert_eq!(saved.database_server_id, site.database_server_id);
        assert!(saved.environment.as_deref().unwrap().contains("sslmode=disable"));
    }
    Ok(())
}

/// The login of the first database stays open when its server is away. Everything that happens to the site
/// after that must not make Sokmo forget it.
#[laravel::test(app = support::single_health_attempt)]
async fn an_open_login_is_remembered_until_it_is_closed(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let third = NEW_URL.replace("db.example.com", "third.example.com");
    let second = NEW_URL.replace("db.example.com", "198.51.100.9");
    let url = |value: &str| json!({"key": "DATABASE_URL", "value": value});
    let region = json!({"key": "REGION", "value": "west"});
    for (then, code) in [(&third, 500), (&second, 0)] {
        let site = live_with_remote_database(&team).await?;
        let path = format!("/sites/{}/environment", site.public_id);
        let save = async |change: serde_json::Value| app.post(&path).signed_in_as(&owner).json(change).await;
        let work = async || {
            Box::pin(app.job(support::environment_job(&site).await?).into_future())
                .await
                .assert_succeeded();
            Site::find_or_fail(site.id).await
        };
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key("database.revoke", FakeResponse::exit(1));
        save(url(&second)).await.assert_redirect();
        work().await?;

        // The third database does not work, or the app server is away.
        match code {
            0 => support::FakeRemote::new().refusing("no route").install(&app),
            code => support::FakeRemote::new()
                .with_health(sokmo_engine::FakeHealthChecker::always(code))
                .install(&app),
        };
        save(url(then)).await.assert_redirect();
        let failed = work().await?;
        assert_eq!(failed.environment_status(), Some("failed"));
        // The address in it is not one of Sokmo, so nobody gets a tunnel to it.
        assert_eq!(app::actions::databases::tunnel_address(&failed).await?, None);
        assert!(failed.environment.as_deref().unwrap().contains(&second));

        let runner = support::FakeRemote::new().install(&app);
        if code == 0 {
            // The change itself is not over, so it comes first.
            save(region.clone()).await.assert_invalid(&["key"]);
            app.post(format!("{path}/apply"))
                .acting_as(&owner)
                .await
                .assert_redirect();
        } else {
            save(region.clone()).await.assert_redirect();
        }
        let done = work().await?;
        assert!(
            runner.keys().contains(&"database.revoke".to_owned()),
            "{:?}",
            runner.keys()
        );
        assert_eq!(
            (done.environment_status(), done.database_server_id),
            (Some("applied"), None)
        );
        let environment = done.environment.as_deref().unwrap();
        assert!(environment.contains(&second) && environment.contains("REGION=west") == (code != 0));
        assert!(!done.database_login_open);

        // The app never left this one. A server that got another address does not change that.
        let site = live_with_remote_database(&team).await?;
        let path = format!("/sites/{}/environment", site.public_id);
        support::FakeRemote::new()
            .with_health(sokmo_engine::FakeHealthChecker::always(500))
            .install(&app);
        app.post(&path)
            .signed_in_as(&owner)
            .json(url(NEW_URL))
            .await
            .assert_redirect();
        Box::pin(app.job(support::environment_job(&site).await?).into_future())
            .await
            .assert_succeeded();
        let mut host = Server::find_or_fail(site.database_server_id.unwrap()).await?;
        update!(host {
            ip_address: std::net::IpAddr::from([198, 51, 100, 77]),
            private_ip_address: None::<std::net::IpAddr>
        })
        .await?;
        let runner = support::FakeRemote::new().install(&app);
        app.post(&path)
            .signed_in_as(&owner)
            .json(region.clone())
            .await
            .assert_redirect();
        Box::pin(app.job(support::environment_job(&site).await?).into_future())
            .await
            .assert_succeeded();
        assert_eq!(runner.keys(), ["site.app_key", "site.env"]);
    }
    Ok(())
}

/// PHP can reach the database without `DATABASE_URL`, or with another address in it.
#[laravel::test]
async fn a_setup_knows_the_address_that_php_uses(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    const OWN: &str = "postgres://NAME:keepme@203.0.113.7:5432/NAME";
    let literal = format!("DB_URL={OWN}?sslmode=require\n");
    let other = format!("DATABASE_URL={NEW_URL}\n{literal}");
    let far = format!("DATABASE_URL=postgres://other:secret@198.51.100.9:5432/other\n{literal}");
    let parts = "DB_CONNECTION=pgsql\nDB_HOST=203.0.113.7\nDB_DATABASE=NAME\nDB_USERNAME=NAME\nDB_PASSWORD=keepme\n";
    for (environment, fine) in [
        (literal.as_str(), true),
        (&other, true),
        (&far, true),
        (parts, true),
        (&format!("DB_URL={NEW_URL}\n"), false),
    ] {
        let mut site = php_with_remote_database(&team, environment).await?;
        let mut host = Server::find_or_fail(site.database_server_id.unwrap()).await?;
        update!(host {
            ip_address: std::net::IpAddr::from([203, 0, 113, 7])
        })
        .await?;
        update!(site {
            database_network: Some("public")
        })
        .await?;
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key("database.certificate", FakeResponse::ok().stdout(CA));
        let php = json!({ "version": "8.4", "release": "8.4.14", "ready": true, "sites": [], "in_use": false });
        let versions = json!({ "versions": [php], "terminal": null, "suggested": null });
        runner.on_key("php.status", FakeResponse::ok().stdout(versions.to_string()));
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.15.0 protocol 1 configured"),
        );
        let before = site.environment.as_deref().unwrap().clone();
        Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
            .await
            .assert_succeeded();
        let done = Site::find_or_fail(site.id).await?;
        let after = done.environment.as_deref().unwrap();
        if !fine {
            assert_eq!(done.setup_status, SetupStatus::Failed);
            assert_eq!(*after, before);
            continue;
        }
        assert_eq!(
            done.setup_status,
            SetupStatus::Ok,
            "{environment} {:?}",
            done.setup_error
        );
        let verified = format!("?sslmode=verify-full&sslrootcert={}/shared/pg-ca.pem", site.base_dir());
        // The setup adds its usual keys below.
        assert!(
            after.starts_with(&before.replace("?sslmode=require", &verified)),
            "{after}"
        );
        assert!(runner.keys().contains(&"site.pg-ca".to_owned()));
    }
    Ok(())
}

#[laravel::test]
async fn undo_setup_keeps_the_grant_until_revoke_succeeds(_app: Application) -> laravel::Result<()> {
    use app::actions::databases;
    let (_, team) = support::owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    let host = Server::factory()
        .recycle(&team)
        .create()
        .role(app::models::ServerRole::Database)
        .await?;
    update!(site {
        database: "server",
        database_server_id: Some(host.id),
        database_network: Some("private"),
        setup_status: SetupStatus::Running,
    })
    .await?;
    let name = site.database_name();
    laravel::model::create!(SiteDatabase {
        site: &site,
        name: &name,
        username: &name
    })
    .await?;
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("database.revoke");
    remote.runner.on_key("database.revoke", FakeResponse::exit(1));
    let mut concurrent = site.clone();
    {
        let undo = databases::undo_setup(&remote, &mut site);
        tokio::pin!(undo);
        tokio::select! {
            result = &mut undo => panic!("revoke did not pause: {result:?}"),
            () = pause.started.notified() => {}
        }
        assert!(concurrent.databases().exists().await?);
        assert!(
            databases::undo_setup(&support::FakeRemote::new(), &mut concurrent)
                .await
                .is_err()
        );
        pause.resume.notify_one();
        assert!(undo.await.is_err());
    }
    let mut saved = Site::find_or_fail(site.id).await?;
    assert!(saved.database_login_unsure);
    assert!(saved.database_revoking_at.is_none());
    assert!(saved.databases().exists().await?);
    assert_eq!(saved.database_network.as_deref(), Some("private"));
    databases::undo_setup(&support::FakeRemote::new(), &mut saved).await?;
    assert!(!saved.databases().exists().await?);
    assert!(saved.database_network.is_none());
    assert!(!saved.database_login_unsure);
    Ok(())
}

#[laravel::test]
async fn failed_site_removal_releases_its_claim_and_allows_a_deploy(app: Application) -> laravel::Result<()> {
    use app::actions::{
        deployments::{self, Actor, SiteBusy},
        sites,
    };
    use app::models::Trigger;
    let _queue = laravel::queue::fake();
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("site.remove");
    let runner = remote.install(&app);
    removal_agent(&runner);
    runner.on_key("site.remove", FakeResponse::exit(1));
    let (owner, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    let mut web = Server::find_or_fail(site.server_id).await?;
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    update!(web {
        ssh_user: "sokmo",
        agent_private_key: &keys.private_key
    })
    .await?;
    sites::remove(&owner, &site, &site.name, false, None, None, Default::default()).await?;
    let job = removal(&site).await?;
    let remove = async { Box::pin(app.job(job).into_future()).await };
    tokio::pin!(remove);
    tokio::select! {
        _ = &mut remove => panic!("removal did not pause"),
        () = pause.started.notified() => {}
    }
    let deploy = || deployments::deploy(&site, &releases[0], Trigger::Push, Actor::GitHub);
    assert!(deploy().await.is_err_and(|error| error.is::<SiteBusy>()));
    Box::pin(app.job(removal(&site).await?).into_future())
        .await
        .assert_succeeded();
    assert_eq!(runner.keys().iter().filter(|key| *key == "agent.version").count(), 1);
    pause.resume.notify_one();
    remove.await.assert_succeeded();
    assert!(Site::find_or_fail(site.id).await?.removing_at.is_none());
    deploy().await?;
    Ok(())
}

#[laravel::test]
async fn retry_upgrades_public_tls_before_restarting_and_preserves_the_grant(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("database.certificate", FakeResponse::ok().stdout(CA));
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.8.2 protocol 1 configured"),
    );
    let (_, team) = support::owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    let mut web = Server::find_or_fail(site.server_id).await?;
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    update!(web {
        ssh_user: "sokmo",
        agent_private_key: &keys.private_key
    })
    .await?;
    let db = Server::factory()
        .recycle(&team)
        .create()
        .role(app::models::ServerRole::Database)
        .ip_address(std::net::IpAddr::from([203, 0, 113, 7]))
        .await?;
    let name = site.database_name();
    let base = format!("DATABASE_URL=postgres://{name}:keepme@203.0.113.7:5432/{name}");
    let old = format!("{base}?sslmode=require\n");
    update!(site {
        database: "server",
        database_server_id: Some(db.id),
        database_network: Some("public"),
        environment: old.as_str(),
        setup_status: SetupStatus::Failed
    })
    .await?;
    laravel::model::create!(SiteDatabase {
        site: &site,
        name: &name,
        username: &name
    })
    .await?;
    for _ in 0..2 {
        let before = runner.history().len();
        Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
            .await
            .assert_succeeded();
        site = Site::find_or_fail(site.id).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
        let expected = format!(
            "{base}?sslmode=verify-full&sslrootcert={}/shared/pg-ca.pem",
            site.base_dir()
        );
        assert!(
            site.environment
                .as_deref()
                .unwrap()
                .lines()
                .any(|line| line == expected)
        );
        assert_eq!(site.databases().count().await?, 1);
        let history = runner.history();
        let commands = &history[before..];
        let index = |key: &str| commands.iter().position(|c| c.key == key).unwrap();
        assert_eq!(stdin(&commands[index("site.pg-ca")]), CA);
        assert!(index("site.pg-ca") < index("site.env") && index("site.env") < index("site.apply"));
        assert!(stdin(&commands[index("site.env")]).contains(&expected));
        assert!(
            !commands
                .iter()
                .any(|c| matches!(c.key.as_str(), "database.grant" | "database.revoke"))
        );
    }
    let changed = support::FakeRemote::new().install(&app);
    changed.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.8.2 protocol 1 configured"),
    );
    changed.on_key(
        "database.certificate",
        FakeResponse::ok().stdout(CA.replace("U29rbW8=", "VGVzdA==")),
    );
    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
        .await
        .assert_succeeded();
    let failed = Site::find_or_fail(site.id).await?;
    assert_eq!(failed.setup_status, SetupStatus::Failed);
    assert_eq!(failed.environment.as_deref(), site.environment.as_deref());
    assert_eq!(Server::find_or_fail(db.id).await?.postgres_ca_pem.as_deref(), Some(CA));
    assert!(changed.keys().contains(&"database.certificate".to_owned()));
    assert!(
        !changed
            .keys()
            .iter()
            .any(|key| matches!(key.as_str(), "site.pg-ca" | "site.env" | "database.revoke"))
    );
    Ok(())
}

#[laravel::test]
async fn only_managers_of_the_site_can_retry_setup_or_delete_it(app: Application) -> laravel::Result<()> {
    use app::models::{TeamRole, User};
    let queue = laravel::queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    removal_agent(&runner);
    let (owner, team) = support::owner().await?;
    let (other, _) = support::owner().await?;
    let deployer = User::factory()
        .recycle(&team)
        .with_role(TeamRole::Deployer)
        .create()
        .await?;
    let viewer = User::factory()
        .recycle(&team)
        .with_role(TeamRole::Viewer)
        .create()
        .await?;
    let site = Site::factory().recycle(&team).create().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    let keys = app::services::ssh_keys::generate("agent")?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: &keys.private_key
    })
    .await?;
    let path = format!("/sites/{}", site.public_id);
    let setup = format!("{path}/setup");
    let confirm = [("confirmation", site.name.as_str()), ("forget", "false")];

    app.post(&setup).await.assert_redirect_to("/login");
    app.delete(&path).form(confirm).await.assert_redirect_to("/login");
    for (user, status) in [(&other, 404), (&deployer, 403), (&viewer, 403)] {
        app.post(&setup).acting_as(user).await.assert_status(status);
        app.delete(&path)
            .signed_in_as(user)
            .form(confirm)
            .await
            .assert_status(status);
    }
    let saved = Site::find_or_fail(site.id).await?;
    assert_eq!(saved.setup_status, site.setup_status);
    assert_eq!(saved.updated_at, site.updated_at);
    assert!(saved.removing_at.is_none());
    app.assert_model_exists(&server).await;
    app.assert_database_empty("audit_logs").await;
    queue.assert_nothing_pushed();
    assert!(runner.keys().is_empty());

    app.post(&setup)
        .acting_as(&owner)
        .from(&path)
        .await
        .assert_redirect_to(&path);
    queue.assert_pushed_times::<SetUpSite>(1);
    queue.assert_pushed_where::<SetUpSite>(|job| job.queue() == "high" && job.site.id == site.id);
    // The first one still waits, so nothing new is queued and the Diary does not say so.
    app.post(&setup)
        .acting_as(&owner)
        .await
        .assert_invalid_messages(&[("setup", "queued already")]);
    queue.assert_pushed_times::<SetUpSite>(1);
    let queued = AuditLog::query().filter(AuditLog::result.eq("queued"));
    assert_eq!(queued.count().await?, 1);
    app.delete(&path)
        .signed_in_as(&owner)
        .form(confirm)
        .await
        .assert_redirect_to(&path);
    queue.assert_pushed_times::<RemoveSite>(1);
    assert!(runner.keys().is_empty());
    Box::pin(app.job(removal(&site).await?).into_future())
        .await
        .assert_succeeded();
    app.assert_model_missing(&site).await;
    assert_eq!(runner.keys(), ["agent.version", "site.owner", "site.remove"]);
    Ok(())
}

#[laravel::test]
async fn removing_the_remote_database_url_revokes_access_and_clears_placement(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    support::seed_secrets(&mut site).await?;
    update!(site {
        setup_status: SetupStatus::Ok
    })
    .await?;
    let db = laravel::model::create!(SiteDatabase {
        site_id: site.id,
        name: site.database_name(),
        username: site.database_name()
    })
    .await?;
    let path = format!("/sites/{}/environment", site.public_id);
    app.post(&path)
        .signed_in_as(&owner)
        .from(&path)
        .form([("key", "DATABASE_URL"), ("remove", "1")])
        .await
        .assert_redirect_to(&path);

    assert!(runner.keys().is_empty());
    Box::pin(app.job(support::environment_job(&site).await?).into_future())
        .await
        .assert_succeeded();
    assert_eq!(runner.keys(), ["site.app_key", "database.revoke", "site.env"]);
    let request: serde_json::Value = serde_json::from_str(&stdin(&runner.history()[1]))?;
    assert_eq!(request["site"], json!(site.database_identity()));
    assert_eq!(request["drop_database"], false);
    let saved = Site::find_or_fail(site.id).await?;
    assert_eq!(saved.database, "none");
    assert!(saved.database_server_id.is_none());
    assert!(saved.database_network.is_none());
    assert!(saved.database_revoking_at.is_none());
    assert_eq!(
        saved.environment.as_deref().unwrap(),
        &format!("API_KEY={}\n", support::SECRET)
    );
    app.assert_model_missing(&db).await;
    let kept = KeptDatabase::query().first_or_fail().await?;
    assert_eq!((kept.name, kept.domain), (site.database_name(), site.domain));
    queue.assert_pushed_times::<PushEnvironment>(1);
    Ok(())
}

async fn removal(site: &Site) -> laravel::Result<RemoveSite> {
    Ok(RemoveSite {
        site_id: site.id,
        removal_id: Site::find_or_fail(site.id).await?.removal_id.expect("queued removal"),
        instead: None,
    })
}

async fn enable_site_agent(site: &Site) -> laravel::Result<()> {
    enable_agent(site.server_id).await
}

async fn enable_agent(server_id: u64) -> laravel::Result<()> {
    let mut server = Server::find_or_fail(server_id).await?;
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: &keys.private_key
    })
    .await?;
    Ok(())
}

pub(crate) fn removal_agent(runner: &sokmo_engine::FakeRunner) {
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.17.0 protocol 1 configured"),
    );
    // Asked for when the database goes too.
    runner.on_key("db.copies", FakeResponse::ok().stdout(r#"{"live":true,"copies":[]}"#));
}

/// After the panel went back to an older database, a new site can get the number of one that is on the server.
#[laravel::test]
async fn a_removal_leaves_the_other_site_that_has_the_number(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let says = |text: &str| FakeResponse::exit(1).stderr(text.to_owned());
    // The agent, what it says to the question whose the number is, and what comes of it.
    let cases = [
        (
            "0.17.0",
            says("Error: The server has another site under this number"),
            Ok(true),
        ),
        (
            "0.17.0",
            says("sudo: a password is required"),
            Err("nothing was removed"),
        ),
        ("0.16.0", FakeResponse::ok(), Err("0.17.0 or later")),
        ("0.17.0", FakeResponse::ok(), Ok(false)),
    ];
    // Its database is on the server of the site, or on another one.
    for elsewhere in [false, true] {
        for (version, answer, comes) in cases.clone() {
            let runner = support::FakeRemote::new().install(&app);
            let mut site = Site::factory().recycle(&team).create().await?;
            enable_site_agent(&site).await?;
            // The panel's row is from before the restore.
            let mut server = Server::find_or_fail(site.server_id).await?;
            update!(server {
                agent_version: Some("0.16.0")
            })
            .await?;
            if elsewhere {
                let mut host = Server::factory().recycle(&team).create().await?;
                update!(host {
                    role: app::models::ServerRole::Database
                })
                .await?;
                enable_agent(host.id).await?;
                update!(site {
                    database: "server",
                    database_server_id: Some(host.id)
                })
                .await?;
                create!(app::models::SiteDatabase {
                    site_id: site.id,
                    name: site.database_name(),
                    username: site.database_name(),
                })
                .await?;
            }
            // What visitors see changes with the removal.
            create!(app::models::VisitorAnswer {
                server_id: site.server_id,
                question: app::models::VisitorQuestion::ALL[0],
                answer: app::models::VisitorChoice::Page,
            })
            .await?;
            let agent = format!("sokmo-agent {version} protocol 1 configured");
            runner.on_key("agent.version", FakeResponse::ok().stdout(agent));
            runner.on_key("site.owner", answer);
            runner.on_key("db.copies", FakeResponse::ok().stdout(r#"{"live":true,"copies":[]}"#));
            Box::pin(ask_and_remove(&app, &owner, &site, true)).await?;
            let ran = runner.history();
            let keys: Vec<_> = ran.iter().map(|command| command.key.as_str()).collect();
            if comes != Ok(false) {
                // Nothing of the removal went to a server.
                let asked = keys
                    .iter()
                    .filter(|key| !["agent.version", "agent.update"].contains(key));
                assert!(asked.eq((version == "0.17.0").then_some(&"site.owner")), "{keys:?}");
            }
            for command in &ran {
                let named = command.script.contains(&format!("--owner {} site ", site.public_id));
                assert_eq!(named, command.key.starts_with("site."), "{}", command.script);
            }
            match comes {
                Ok(taken) => {
                    app.assert_model_missing(&site).await;
                    let entry = AuditLog::query()
                        .filter(AuditLog::target.eq(&site.domain) & AuditLog::result.eq("succeeded"))
                        .first_or_fail()
                        .await?;
                    let meta = entry.meta.unwrap();
                    assert_eq!(meta["number_taken"] == true, taken);
                    let database = match (taken, elsewhere) {
                        (true, true) => "left",
                        (true, false) => "none",
                        (false, _) => "dropped",
                    };
                    assert_eq!(meta["database"], database);
                    // The next minute would close a login there, and nothing was to change on any server.
                    let logins = app::models::OpenDatabaseLogin::query()
                        .filter(app::models::OpenDatabaseLogin::domain.eq(&site.domain));
                    assert!(!logins.exists().await?);
                }
                Err(reason) => {
                    let kept = Site::find_or_fail(site.id).await?;
                    let error = kept.removal_error.unwrap();
                    assert!(error.contains(reason), "{error}");
                }
            }
        }
    }
    Ok(())
}

/// What the panel saved about the agent can be older than the agent.
#[laravel::test]
async fn a_command_names_the_owner_by_what_the_server_says_now(app: Application) -> laravel::Result<()> {
    use app::services::remote::Remote;
    let (_, team) = support::owner().await?;
    let site = Site::factory().recycle(&team).create().await?;
    enable_site_agent(&site).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    for (saved, says, named) in [
        ("0.16.0", "sokmo-agent 0.17.0 protocol 1", true),
        ("0.17.0", "sokmo-agent 0.16.0 protocol 1", false),
        ("0.16.0", "", true),
    ] {
        update!(server {
            agent_version: Some(saved)
        })
        .await?;
        let remote = support::FakeRemote::new();
        let runner = remote.runner();
        runner.on_key("agent.version", FakeResponse::ok().stdout(says));
        let connection = remote.connect(&server).await?.of_site(None, &site);
        let states = app::services::commands::unit_states(&site.target()?, true);
        for _ in 0..2 {
            app::services::commands::require(&connection, &states).await?;
        }
        assert_eq!(runner.keys(), ["agent.version", "site.status", "site.status"]);
        let owner = format!("--owner {} unit", site.public_id);
        assert_eq!(runner.history()[2].script.contains(&owner), named, "{saved} {says}");
    }
    let _ = app;
    Ok(())
}

/// The version check comes before the question for the owner, and holds it back.
#[laravel::test]
async fn an_agent_with_a_newer_protocol_is_not_asked_for_an_owner(app: Application) -> laravel::Result<()> {
    use app::services::remote::Remote;
    let (_, team) = support::owner().await?;
    let site = Site::factory().recycle(&team).create().await?;
    enable_site_agent(&site).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let remote = support::FakeRemote::new();
    let runner = remote.runner();
    support::speaks(&runner, 2);
    let connection = remote.connect(&server).await?.of_site(None, &site);
    let states = app::services::commands::unit_states(&site.target()?, true);
    for _ in 0..2 {
        let error = app::services::commands::require(&connection, &states)
            .await
            .err()
            .unwrap();
        assert!(
            error.to_string().contains("is newer than this Sokmo. Update Sokmo"),
            "{error}"
        );
    }
    assert_eq!(runner.keys(), ["agent.version"]);

    let runner = support::FakeRemote::new().install(&app);
    support::speaks(&runner, 2);
    let removal_id = laravel::str::uuid7();
    let mut removed = site.clone();
    update!(removed {
        removing_at: Some(laravel::now()),
        removal_id: Some(removal_id),
        removal_claimed: false,
    })
    .await?;
    let job = RemoveSite {
        site_id: site.id,
        removal_id,
        instead: None,
    };
    Box::pin(app.job(job).into_future()).await.assert_succeeded();
    let error = Site::find_or_fail(site.id).await?.removal_error.unwrap();
    assert!(error.contains("is newer than this Sokmo. Update Sokmo"), "{error}");
    assert!(
        runner.keys().iter().all(|key| key == "agent.version"),
        "{:?}",
        runner.keys()
    );
    Ok(())
}

#[laravel::test]
async fn a_setup_says_that_the_number_belongs_to_another_site(app: Application) -> laravel::Result<()> {
    for said in ["The server has another site under this number", "Site identity changed"] {
        let runner = support::FakeRemote::new().install(&app);
        let site = Site::factory().create().await?;
        enable_site_agent(&site).await?;
        runner.on_key("site.apply", FakeResponse::exit(1).stderr(format!("Error: {said}")));
        Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
            .await
            .assert_succeeded();
        let site = Site::find_or_fail(site.id).await?;
        assert_eq!(site.setup_status, SetupStatus::Failed);
        let error = site.setup_error.unwrap();
        assert!(error.contains("Remove this site and add it again"), "{error}");
        assert_eq!(runner.keys().last().unwrap(), "site.apply");
    }
    Ok(())
}

#[laravel::test]
async fn local_removal_requires_confirmation_and_records_only_the_database_decision(
    app: Application,
) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let remote = support::FakeRemote::new();
    let connections = remote.connections.clone();
    let runner = remote.install(&app);
    removal_agent(&runner);
    let (owner, team) = support::owner().await?;
    for drop_database in [false, true] {
        let (site, releases) = support::site_with_releases(&team, 1).await?;
        enable_site_agent(&site).await?;
        let path = format!("/sites/{}", site.public_id);
        let before = runner.keys().len();
        let connects = connections.load(std::sync::atomic::Ordering::Relaxed);
        for (body, says) in [
            (json!({}), "The confirmation field is required."),
            (
                json!({"confirmation":format!("{}!", site.name), "forget":false, "drop_database":true}),
                "Enter the site name to confirm.",
            ),
        ] {
            app.delete(&path)
                .signed_in_as(&owner)
                .json(body)
                .await
                .assert_status(422)
                .assert_invalid(&["confirmation"])
                .assert_see(says);
        }
        assert_eq!(runner.keys().len(), before);
        app.assert_model_exists(&site).await;
        let mut body = json!({"confirmation":site.name,"forget":false});
        if drop_database {
            body["drop_database"] = true.into();
        }
        app.delete(&path)
            .signed_in_as(&owner)
            .json(body)
            .await
            .assert_redirect_to(&path)
            .assert_session_has(&format!("removing_sites_{}", team.id), json!([site.public_id]));
        let queued = Site::find_or_fail(site.id).await?;
        assert!(queued.removing());
        assert_eq!(queued.drop_database, drop_database);
        queue.assert_pushed_where::<RemoveSite>(|job| {
            job.queue() == "high" && job.site_id == site.id && Some(job.removal_id) == queued.removal_id
        });
        app.assert_database_has(
            "audit_logs",
            json!({"action":"site.delete","actor_name":owner.name,"result":"started","target":site.domain}),
        )
        .await;
        app.delete(&path)
            .signed_in_as(&owner)
            .json(json!({"confirmation":site.name,"forget":false,"drop_database":!drop_database}))
            .await
            .assert_status(422)
            .assert_invalid(&["confirmation"]);
        queue.assert_pushed_times::<RemoveSite>(if drop_database { 2 } else { 1 });
        assert_eq!(connections.load(std::sync::atomic::Ordering::Relaxed), connects);
        app.get(&path)
            .acting_as(&owner)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("site.removing", true);
        Box::pin(app.job(removal(&site).await?).into_future())
            .await
            .assert_succeeded();
        app.assert_model_missing(&site).await;
        app.assert_model_missing(&releases[0]).await;
        // Before anything changes, and once more right before the first deletion.
        let asked = if drop_database { 2 } else { 0 };
        let ran = runner.history().split_off(before);
        let keys: Vec<_> = ran.iter().map(|command| command.key.as_str()).collect();
        let mut expected = vec!["db.copies"; asked];
        expected.splice(0..0, ["agent.version", "site.owner"]);
        expected.push("site.remove");
        assert_eq!(keys, expected);
        let removal = ran.last().unwrap();
        let flag = if drop_database { " --drop-database" } else { "" };
        assert_eq!(
            removal.script,
            format!(
                "sudo -n /usr/sbin/sokmo-agent --owner {} site remove {}{flag}",
                site.public_id, site.id
            )
        );
        assert_eq!(removal.stdin.is_some(), drop_database);
        let log = AuditLog::query()
            .filter(AuditLog::action.eq("site.delete") & AuditLog::target.eq(&site.domain))
            .filter(AuditLog::result.eq("succeeded"))
            .first_or_fail()
            .await?;
        assert_eq!(log.team_id, team.id);
        assert_eq!(log.actor_name, "Sokmo");
        let pending = json!({format!("removing_sites_{}", team.id): [site.public_id]});
        app.get(&path)
            .acting_as(&owner)
            .with_session(pending.clone())
            .await
            .assert_redirect_to("/sites");
        app.get("/sites")
            .acting_as(&owner)
            .with_session(pending)
            .await
            .assert_ok()
            .assert_inertia()
            .has_count("sites", 0)
            .flash("success", "Site removed.");
        app.get(&path).acting_as(&owner).await.assert_not_found();
        assert_eq!(log.result, "succeeded");
        let outcome = if drop_database { "dropped" } else { "kept" };
        assert_eq!(
            log.meta,
            Some(json!({"database":outcome,"drop_database":drop_database}))
        );
        app.get("/audit")
            .acting_as(&owner)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("entries.0.target", &site.domain)
            .equals("entries.0.meta.database", outcome);
    }
    Ok(())
}

#[laravel::test]
async fn removal_waits_for_queued_and_running_deployments_and_refuses_a_missing_database(
    app: Application,
) -> laravel::Result<()> {
    use app::actions::deployments::{self, Actor};
    use app::models::{DeploymentStatus, Trigger};
    let _queue = laravel::queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 1).await?;
    enable_site_agent(&site).await?;
    update!(site { database: "none" }).await?;
    let path = format!("/sites/{}", site.public_id);
    app.delete(&path)
        .signed_in_as(&owner)
        .json(json!({"confirmation":site.name,"forget":false,"drop_database":true}))
        .await
        .assert_status(422)
        .assert_invalid(&["drop_database"]);
    let mut deployment = deployments::deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?;
    for status in [DeploymentStatus::Queued, DeploymentStatus::Running] {
        update!(deployment { status }).await?;
        app.delete(&path)
            .signed_in_as(&owner)
            .json(json!({"confirmation":site.name,"forget":false}))
            .await
            .assert_status(422)
            .assert_invalid(&["confirmation"]);
        assert!(Site::find_or_fail(site.id).await?.removing_at.is_none());
    }
    assert!(runner.keys().is_empty());
    Ok(())
}

#[laravel::test]
async fn an_old_agent_blocks_removal_before_even_a_remote_database_is_revoked(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    use std::sync::atomic::{AtomicUsize, Ordering};
    let checks = AtomicUsize::new(0);
    runner.on(
        move |cmd| cmd.key == "agent.version" && checks.fetch_add(1, Ordering::Relaxed) < 3,
        FakeResponse::ok().stdout("sokmo-agent 0.8.3 protocol 1 configured"),
    );
    removal_agent(&runner);
    let (owner, team) = support::owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    enable_site_agent(&site).await?;
    let db = Server::factory()
        .recycle(&team)
        .create()
        .role(app::models::ServerRole::Database)
        .await?;
    enable_agent(db.id).await?;
    update!(site {
        database: "server",
        database_server_id: Some(db.id)
    })
    .await?;
    app.delete(format!("/sites/{}", site.public_id))
        .signed_in_as(&owner)
        .json(json!({
            "confirmation":site.name,"forget":false,"drop_database":true,"logins":logins(&site).await?,
        }))
        .await
        .assert_redirect();
    let old = removal(&site).await?;
    Box::pin(app.job(removal(&site).await?).into_future())
        .await
        .assert_succeeded();
    assert_eq!(runner.keys(), ["agent.version", "agent.update", "agent.version"]);
    let failed = Site::find_or_fail(site.id).await?;
    assert!(!failed.removing());
    assert!(failed.removal_error.as_deref().unwrap().contains("0.17.0"));
    app.assert_database_has(
        "audit_logs",
        json!({"action":"site.delete","result":"failed","target":site.domain}),
    )
    .await;
    app.delete(format!("/sites/{}", site.public_id))
        .signed_in_as(&owner)
        .json(json!({"confirmation":site.name,"forget":false,"logins":logins(&site).await?}))
        .await
        .assert_redirect();
    queue.assert_pushed_times::<RemoveSite>(2);
    let retry = Site::find_or_fail(site.id).await?;
    assert!(retry.removing());
    assert!(retry.removal_error.is_none());
    assert!(!retry.drop_database);
    Box::pin(app.job(old).into_future()).await.assert_succeeded();
    assert_eq!(runner.keys().len(), 3);
    Box::pin(app.job(removal(&site).await?).into_future())
        .await
        .assert_succeeded();
    assert_eq!(
        &runner.keys()[3..],
        [
            "agent.version",
            "agent.update",
            "agent.version",
            "site.owner",
            // The database server says it for itself.
            "agent.version",
            "database.revoke",
            "site.remove"
        ]
    );
    app.assert_model_missing(&site).await;
    Ok(())
}

/// The two were tested as a pair, and share a private network.
pub(crate) async fn share_a_network(web: &Server, db: &Server) -> laravel::Result<()> {
    use app::models::{PairNetwork, PairState, ServerPair};
    laravel::model::create!(ServerPair {
        team_id: db.team_id,
        user_id: None,
        attempt: laravel::str::uuid(),
        app_server_id: web.id,
        database_server_id: db.id,
        database_kind: "postgresql",
        database_version: "18",
        state: PairState::Connected,
        network: Some(PairNetwork::Private),
    })
    .await?;
    Ok(())
}

/// A Laravel PHP site in MySQL, on two servers with the Sokmo agent.
async fn mysql_site(team: &app::models::Team, agent: &str, elsewhere: bool) -> laravel::Result<(Site, Server, Server)> {
    use app::models::{ProgramState, ServerDatabase, ServerRole};
    let mut site = Site::factory().recycle(team).create().await?;
    let mut web = Server::find_or_fail(site.server_id).await?;
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    update!(web {
        ssh_user: "sokmo",
        agent_private_key: &keys.private_key,
        agent_version: Some(agent),
        private_ip_address: Some(std::net::IpAddr::from([10, 9, 1, 4])),
    })
    .await?;
    let db = Server::factory()
        .recycle(team)
        .create()
        .role(ServerRole::Database)
        .agent_version(Some(agent.to_owned()))
        .ip_address(std::net::IpAddr::from([203, 0, 113, 4]))
        .private_ip_address(Some(std::net::IpAddr::from([10, 9, 2, 5])))
        .await?;
    for server in [&web, &db] {
        laravel::model::create!(ServerDatabase {
            server_id: server.id,
            kind: "mysql",
            version: "9.7",
            state: ProgramState::Ready,
            actor: "Test",
        })
        .await?;
    }
    update!(site {
        database: if elsewhere { "server" } else { "local" },
        database_server_id: elsewhere.then_some(db.id),
        database_kind: "mysql",
    })
    .await?;
    Ok((site, web, db))
}

fn line<'a>(site: &'a Site, key: &str) -> Option<&'a str> {
    let environment = site.environment.as_deref()?;
    environment
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{key}=")))
}

#[laravel::test]
async fn a_site_in_mysql_gets_its_address_and_authority(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (_, team) = support::owner().await?;
    for (elsewhere, fallback) in [(false, false), (true, false), (true, true)] {
        let runner = support::FakeRemote::new().install(&app);
        runner.on(
            |cmd| cmd.key == "database.grant" && stdin(cmd).contains("\"public\":true"),
            FakeResponse::ok().stdout(CA),
        );
        runner.on(
            move |cmd| fallback && cmd.key == "database.probe" && cmd.script.contains("10.9.2.5"),
            FakeResponse::exit(1),
        );
        let (site, web, db) = mysql_site(&team, "0.15.0", elsewhere).await?;
        share_a_network(&web, &db).await?;
        Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
            .await
            .assert_succeeded();
        let site = Site::find_or_fail(site.id).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);

        let name = site.database_name();
        let url = line(&site, "DATABASE_URL").unwrap();
        let password = url.split(':').nth(2).unwrap().split('@').next().unwrap();
        assert_eq!(password.len(), 32);
        let address = match (elsewhere, fallback) {
            (false, _) => "127.0.0.1",
            (true, false) => "10.9.2.5",
            (true, true) => "203.0.113.4",
        };
        let base = format!("mysql://{name}:{password}@{address}:3306/{name}");
        let file = format!("{}/shared/database-ca.pem", site.base_dir());
        if fallback {
            assert_eq!(url, format!("{base}?ssl-mode=verify_identity&ssl-ca={file}"));
        } else {
            assert_eq!(url, base);
        }

        let history = runner.history();
        let sent: Vec<_> = history
            .iter()
            .filter(|cmd| matches!(cmd.key.as_str(), "site.database" | "database.grant" | "database.revoke"))
            .collect();
        assert!(!sent.is_empty());
        for cmd in &sent {
            assert!(stdin(cmd).contains("\"kind\":\"mysql\""), "{}", cmd.key);
        }
        assert!(
            history
                .iter()
                .filter(|cmd| cmd.key == "database.probe")
                .all(|cmd| cmd.script.contains(",3306)"))
        );
        assert_eq!(
            history.iter().any(|cmd| cmd.script.contains("site database-ca")),
            fallback
        );
        assert!(
            !history.iter().any(|cmd| cmd.script.contains("psql")
                || cmd.script.contains(password)
                || cmd.display.contains(password))
        );
    }
    Ok(())
}

#[laravel::test]
async fn go_gets_mysql_elsewhere_only_over_a_private_network(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (_, team) = support::owner().await?;
    for private in [true, false] {
        let runner = support::FakeRemote::new().install(&app);
        let (mut site, web, db) = mysql_site(&team, "0.15.0", true).await?;
        update!(site {
            runtime: app::models::Runtime::Go
        })
        .await?;
        if private {
            share_a_network(&web, &db).await?;
        }
        let job = app.job(SetUpSite { site: site.clone() });
        let result = Box::pin(job.into_future()).await;
        let site = Site::find_or_fail(site.id).await?;
        if private {
            result.assert_succeeded();
            assert!(line(&site, "DATABASE_URL").unwrap().starts_with("mysql://"));
        } else {
            let error = site.setup_error.unwrap();
            assert!(
                error.starts_with("Laravel for Go reaches MySQL on another server only"),
                "{error}"
            );
            assert!(!runner.history().iter().any(|cmd| cmd.key == "database.grant"));
        }
    }
    Ok(())
}

#[laravel::test]
async fn php_gets_the_authority_of_mysql_in_a_line_of_its_own(app: Application) -> laravel::Result<()> {
    use app::actions::environments;
    support::FakeRemote::new().install(&app);
    let (_, team) = support::owner().await?;
    for (kind, agent) in [("mysql", "0.15.0"), ("mariadb", "0.17.0")] {
        let (mut site, ..) = mysql_site(&team, agent, true).await?;
        update!(site {
            runtime: app::models::Runtime::Php,
            database_kind: kind,
        })
        .await?;
        let address = &format!("{kind}://shop:secret@203.0.113.4:3306/shop");
        let public = format!("{address}?ssl-mode=verify_identity&ssl-ca=/home/shop/database-ca.pem");
        // The driver of Laravel with the same name.
        let values = app::actions::baseline::values(&site, Some(address));
        assert!(values.contains(&("DB_CONNECTION", kind.to_owned())), "{values:?}");
        environments::set_database_url(&mut site, &public).await?;
        assert_eq!(line(&site, "MYSQL_ATTR_SSL_CA"), Some("/home/shop/database-ca.pem"));
        assert_eq!(line(&site, "DB_URL"), Some("\"${DATABASE_URL}\""));
        // A path is no secret, so people can read it on the page.
        assert!(
            site.environment_config_keys
                .iter()
                .any(|key| key == "MYSQL_ATTR_SSL_CA")
        );

        environments::set_database_url(&mut site, address).await?;
        assert_eq!(line(&site, "MYSQL_ATTR_SSL_CA"), None);
        assert!(
            !site
                .environment_config_keys
                .iter()
                .any(|key| key == "MYSQL_ATTR_SSL_CA")
        );

        // Without an address of ours, the line is the person's own.
        update!(site {
            environment: "MYSQL_ATTR_SSL_CA=/etc/own.pem\n"
        })
        .await?;
        environments::set_database_url(&mut site, address).await?;
        assert_eq!(line(&site, "MYSQL_ATTR_SSL_CA"), Some("/etc/own.pem"));
    }
    Ok(())
}

#[laravel::test]
async fn an_agent_that_knows_only_postgresql_is_never_asked_for_mysql(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    for elsewhere in [false, true] {
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.14.0 protocol 1 configured"),
        );
        let (site, ..) = mysql_site(&team, "0.14.0", elsewhere).await?;
        Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
            .await
            .assert_succeeded();
        let site = Site::find_or_fail(site.id).await?;
        assert_eq!(site.setup_status, SetupStatus::Failed);
        let error = site.setup_error.unwrap_or_default();
        assert!(
            error.contains("needs sokmo-agent 0.15.0 or later for a site with MySQL"),
            "{error}"
        );
        assert!(
            !runner
                .keys()
                .iter()
                .any(|key| matches!(key.as_str(), "site.database" | "database.grant" | "database.revoke"))
        );
    }
    Ok(())
}

/// MariaDB goes the way of MySQL with a word of its own, in the address and to the agent.
#[laravel::test]
async fn a_site_in_mariadb_gets_an_address_with_that_name(app: Application) -> laravel::Result<()> {
    use app::models::ServerDatabase;
    let _queue = laravel::queue::fake();
    let (_, team) = support::owner().await?;
    for agent in ["0.16.0", "0.17.0"] {
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout(format!("sokmo-agent {agent} protocol 1 configured")),
        );
        runner.on(
            |cmd| cmd.key == "database.grant" && stdin(cmd).contains("\"public\":true"),
            FakeResponse::ok().stdout(CA),
        );
        // Only the public address works.
        runner.on(
            |cmd| cmd.key == "database.probe" && cmd.script.contains("10.9.2.5"),
            FakeResponse::exit(1),
        );
        let (mut site, web, db) = mysql_site(&team, agent, true).await?;
        share_a_network(&web, &db).await?;
        update!(site {
            database_kind: "mariadb"
        })
        .await?;
        update!(ServerDatabase::query().filter(ServerDatabase::server_id.is_in([web.id, db.id])) {
            kind: "mariadb",
            version: "12.3",
        })
        .await?;
        Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
            .await
            .assert_succeeded();
        let site = Site::find_or_fail(site.id).await?;
        let history = runner.history();
        let sent: Vec<_> = history
            .iter()
            .filter(|cmd| matches!(cmd.key.as_str(), "site.database" | "database.grant" | "database.revoke"))
            .collect();
        if agent == "0.16.0" {
            assert_eq!(site.setup_status, SetupStatus::Failed);
            let error = site.setup_error.unwrap_or_default();
            let wanted = "needs sokmo-agent 0.17.0 or later for a site with MariaDB";
            assert!(error.contains(wanted), "{error}");
            assert!(sent.is_empty());
            continue;
        }
        assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
        let name = site.database_name();
        let file = format!("{}/shared/database-ca.pem", site.base_dir());
        let url = line(&site, "DATABASE_URL").unwrap();
        assert!(url.starts_with(&format!("mariadb://{name}:")), "{url}");
        assert!(
            url.ends_with(&format!(
                "@203.0.113.4:3306/{name}?ssl-mode=verify_identity&ssl-ca={file}"
            )),
            "{url}"
        );
        assert!(!sent.is_empty());
        for cmd in &sent {
            assert!(stdin(cmd).contains("\"kind\":\"mariadb\""), "{}", cmd.key);
        }
    }
    Ok(())
}

#[laravel::test]
async fn mysql_waits_for_a_person_to_restart_it(app: Application) -> laravel::Result<()> {
    use app::models::ServerDatabase;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "database.grant",
        FakeResponse::exit(1)
            .stderr("Restart MySQL on the database server to bind its private address, then try again."),
    );
    let (_, team) = support::owner().await?;
    let (site, _, db) = mysql_site(&team, "0.15.0", true).await?;
    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
        .await
        .assert_succeeded();
    let site = Site::find_or_fail(site.id).await?;
    let error = site.setup_error.unwrap_or_default();
    assert!(error.contains(&format!("Restart MySQL on {}", db.name)), "{error}");
    assert_eq!(site.setup_error_code, None);
    assert!(ServerDatabase::on(db.id).await?.unwrap().restart_pending);
    assert!(!Server::find_or_fail(db.id).await?.postgres_restart_pending);
    assert!(!runner.keys().contains(&"database.revoke".to_owned()));
    Ok(())
}

/// A site with a change that is only in the panel yet, and a deploy that got into the queue first.
async fn change_behind_a_deploy(app: &Application) -> laravel::Result<(Site, app::models::Deployment)> {
    let (site, _, deployment, _) = support::queued_deploy(app).await?;
    Ok((site, deployment))
}

#[laravel::test]
async fn a_change_that_met_a_deploy_reaches_the_server_after_it(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (site, mut deployment) = change_behind_a_deploy(&app).await?;

    app.job(SetUpSite { site: site.clone() })
        .await
        .assert_released_after(15.seconds());
    assert!(runner.keys().is_empty());
    let waiting = Site::find_or_fail(site.id).await?;
    assert!(waiting.setup_waiting_at.is_some());
    assert_eq!(waiting.setup_status, SetupStatus::Ok);
    let owner = app::models::User::first_where(app::models::User::current_team_id.eq(site.team_id))
        .await?
        .or_abort(404)?;
    app.get(format!("/sites/{}/settings", site.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("site.setup_waiting", true);

    // Somebody saves another change meanwhile.
    let mut changed = waiting;
    update!(changed {
        aliases: vec!["new.example.com".to_owned()]
    })
    .await?;
    update!(deployment {
        status: app::models::DeploymentStatus::Succeeded
    })
    .await?;
    app.job(SetUpSite { site: site.clone() })
        .attempt(2)
        .await
        .assert_succeeded();
    let history = runner.history();
    let file = history.iter().find(|c| c.key == "site.caddy").or_abort(500)?;
    assert!(file.script.contains("new.example.com"));
    let done = Site::find_or_fail(site.id).await?;
    assert_eq!(
        (done.setup_status, done.setup_waiting_at),
        (SetupStatus::Ok, None),
        "{:?}",
        done.setup_error
    );
    Ok(())
}

#[laravel::test]
async fn a_setup_waits_for_an_environment_update_but_not_for_a_removal(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let mut site = Site::factory().create().await?;
    update!(site {
        environment_pending_at: laravel::now()
    })
    .await?;
    app.job(SetUpSite { site: site.clone() })
        .await
        .assert_released_after(15.seconds());

    // The setup that runs already looks for changes at its end.
    for removing in [true, false] {
        update!(site {
            setup_waiting_at: laravel::now(),
            removing_at: removing.then(|| laravel::now().timestamp()),
            setup_status: if removing {
                SetupStatus::Ok
            } else {
                SetupStatus::Running
            },
        })
        .await?;
        app.job(SetUpSite { site: site.clone() }).await.assert_succeeded();
        let waits = Site::find_or_fail(site.id).await?.setup_waiting_at.is_some();
        assert_eq!(waits, !removing);
    }
    assert!(runner.keys().is_empty());
    Ok(())
}

#[laravel::test]
async fn a_setup_that_never_got_its_turn_fails_with_a_reason(app: Application) -> laravel::Result<()> {
    support::FakeRemote::new().install(&app);
    let (mut site, _) = change_behind_a_deploy(&app).await?;
    update!(site {
        setup_status: SetupStatus::Failed,
        setup_error: "The address changed.",
        setup_error_code: "postgres_restart",
    })
    .await?;
    // One failure is the end, as before. Only waiting takes more tries.
    assert_eq!(SetUpSite::options().max_errors, Some(1));

    app.job(SetUpSite { site: site.clone() })
        .await
        .assert_released_after(15.seconds());
    app.travel_to(laravel::now().plus(4.hours()));
    app::actions::recovery::recover_lost_runs().await?;
    let failed = Site::find_or_fail(site.id).await?;
    assert_eq!(failed.setup_error_code, None);
    assert_eq!(
        (failed.setup_status, failed.setup_waiting_at),
        (SetupStatus::Failed, None)
    );

    let (site, _) = change_behind_a_deploy(&app).await?;
    app.job(SetUpSite { site: site.clone() })
        .await
        .assert_released_after(15.seconds());
    let too_often = laravel::Error::msg("more than its 480 `tries` allow");
    SetUpSite { site: site.clone() }.failed(&too_often).await?;
    let failed = Site::find_or_fail(site.id).await?;
    assert_eq!(failed.setup_status, SetupStatus::Failed);
    assert!(failed.setup_error.unwrap().ends_with("Retry the setup."));
    SetUpSite { site: site.clone() }.failed(&too_often).await?;
    let told = AuditLog::query()
        .filter(AuditLog::action.eq("site.setup") & AuditLog::target.eq(&site.domain))
        .count()
        .await?;
    assert_eq!(told, 1);
    Ok(())
}

fn saved_password(site: &Site) -> Option<String> {
    let url = site
        .environment
        .as_deref()?
        .lines()
        .find_map(|line| line.strip_prefix("DATABASE_URL="))?;
    Some(url.split(':').nth(2)?.split('@').next()?.to_owned())
}

async fn statement(sql: &'static str) -> laravel::Result<()> {
    laravel::db::default_connection()?.query(sql).statement().await?;
    Ok(())
}

#[laravel::test]
async fn a_database_whose_address_was_not_saved_gets_a_new_one(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let site = Site::factory().create().setup_status(SetupStatus::Pending).await?;
    statement(
        "CREATE FUNCTION refuse_environment() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN RAISE EXCEPTION 'the panel lost its database'; END $$",
    )
    .await?;
    statement(
        "CREATE TRIGGER refuse_environment BEFORE UPDATE ON sites FOR EACH ROW
         WHEN (OLD.environment IS DISTINCT FROM NEW.environment) EXECUTE FUNCTION refuse_environment()",
    )
    .await?;
    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
        .await
        .assert_succeeded();
    let failed = Site::find_or_fail(site.id).await?;
    assert_eq!(failed.setup_status, SetupStatus::Failed);
    assert!(!site.databases().exists().await?);

    statement("DROP TRIGGER refuse_environment ON sites").await?;
    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
        .await
        .assert_succeeded();
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    let made: Vec<_> = runner
        .history()
        .into_iter()
        .filter(|command| command.key == "site.database")
        .collect();
    assert_eq!(made.len(), 2);
    let password = saved_password(&site).or_abort(500)?;
    assert!(stdin(&made[1]).contains(&password) && !stdin(&made[0]).contains(&password));
    assert_eq!(site.databases().count().await?, 1);
    Ok(())
}

/// Sites that an earlier version left with a database and no address.
#[laravel::test]
async fn a_setup_repairs_a_missing_address_only_before_the_first_deploy(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    for deployed in [false, true] {
        let runner = support::FakeRemote::new().install(&app);
        let (site, releases) = support::site_with_releases(&team, 1).await?;
        let name = site.database_name();
        create!(SiteDatabase {
            site: &site,
            name: &name,
            username: &name
        })
        .await?;
        let status = if deployed {
            DeploymentStatus::Succeeded
        } else {
            DeploymentStatus::Failed
        };
        support::deployed(&site, &releases[0], status).await?;

        Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
            .await
            .assert_succeeded();
        let site = Site::find_or_fail(site.id).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
        assert_eq!(runner.keys().contains(&"site.database".to_owned()), !deployed);
        assert_eq!(saved_password(&site).is_some(), !deployed);
        assert_eq!(site.databases().count().await?, 1);
    }
    Ok(())
}

/// `shop.example.com` on this server, as the form of the panel makes it.
pub(crate) async fn shop(
    app: &Application,
    owner: &User,
    server: &Server,
    host: Option<&Server>,
) -> laravel::Result<Site> {
    app.post("/sites")
        .acting_as(owner)
        .json(json!({
            "server_id": server.public_id, "database": if host.is_some() { "server" } else { "local" },
            "database_server_id": host.map(|host| host.public_id), "database_kind": "postgresql",
            "name": "shop", "domain": "shop.example.com", "repository": "acme/shop", "branch": "main",
            "runtime": "rust", "binary_name": "shop",
        }))
        .await
        .assert_redirect();
    Site::query().order_by(Site::id.desc()).first_or_fail().await
}

/// What the dialog names when the database is on a server of its own.
async fn logins(site: &Site) -> laravel::Result<serde_json::Value> {
    let Some(id) = site.database_server_id else {
        return Ok(json!([]));
    };
    let host = Server::find_or_fail(id).await?;
    Ok(json!([{"site": site.public_id, "domain": site.domain, "server": host.name}]))
}

async fn remove(app: &Application, owner: &User, site: &Site, drop_database: bool) -> laravel::Result<()> {
    ask_and_remove(app, owner, site, drop_database).await?;
    app.assert_model_missing(site).await;
    Ok(())
}

pub(crate) async fn ask_and_remove(
    app: &Application,
    owner: &User,
    site: &Site,
    drop_database: bool,
) -> laravel::Result<()> {
    app.delete(format!("/sites/{}", site.public_id))
        .signed_in_as(owner)
        .json(json!({
            "confirmation":site.name,"forget":false, "drop_database": drop_database, "logins": logins(site).await?,
        }))
        .await
        .assert_redirect();
    Box::pin(app.job(removal(site).await?).into_future())
        .await
        .assert_succeeded();
    Ok(())
}

/// A server whose agent the panel trusts, with this role.
pub(crate) async fn ready_server(team: &Team, role: ServerRole) -> laravel::Result<Server> {
    let mut server = Server::factory().recycle(team).create().role(role).await?;
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: &keys.private_key,
        host_key: "ssh-ed25519 AAAA"
    })
    .await?;
    Ok(server)
}

#[laravel::test]
async fn a_new_site_never_gets_the_name_of_a_kept_database(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    removal_agent(&runner);
    let (owner, team) = support::owner().await?;
    let both = ready_server(&team, ServerRole::AppDatabase).await?;
    let web = ready_server(&team, ServerRole::App).await?;
    let host = ready_server(&team, ServerRole::Database).await?;
    for (server, host) in [(&both, None), (&web, Some(&host))] {
        let second = Box::pin(a_second_shop(&app, &owner, server, host)).await?;
        Box::pin(names_of_the_next(&app, &owner, server, host, &second)).await?;
    }
    Ok(())
}

/// The first one goes and its database stays, so the next one gets another name.
async fn a_second_shop(
    app: &Application,
    owner: &User,
    server: &Server,
    host: Option<&Server>,
) -> laravel::Result<Site> {
    let first = Box::pin(shop(app, owner, server, host)).await?;
    assert_eq!(first.database_name(), "shop");
    laravel::model::create!(SiteDatabase {
        site: &first,
        name: "shop",
        username: "shop"
    })
    .await?;
    Box::pin(remove(app, owner, &first, false)).await?;

    let second = Box::pin(shop(app, owner, server, host)).await?;
    assert_eq!(second.database_name(), "shop_2");
    // PostgreSQL lets a Linux user in as the role of the same name.
    assert_eq!(second.unix_user() == "shop", host.is_some());
    laravel::model::create!(SiteDatabase {
        site: &second,
        name: "shop_2",
        username: "shop_2"
    })
    .await?;

    let keeper = host.unwrap_or(server);
    let page = app
        .get(format!("/servers/{}/databases", keeper.public_id))
        .acting_as(owner)
        .await;
    page.assert_inertia()
        .has_count("kept_databases", 1)
        .equals("kept_databases.0.name", "shop")
        .equals("kept_databases.0.kind", "postgresql")
        .equals("kept_databases.0.domain", "shop.example.com");
    Ok(second)
}

async fn names_of_the_next(
    app: &Application,
    owner: &User,
    server: &Server,
    host: Option<&Server>,
    second: &Site,
) -> laravel::Result<()> {
    // One that is deleted with its site leaves its name free.
    Box::pin(remove(app, owner, second, true)).await?;
    assert_eq!(
        Box::pin(shop(app, owner, server, host)).await?.database_name(),
        "shop_2"
    );
    let newest = Site::query().order_by(Site::id.desc()).first_or_fail().await?;
    Box::pin(remove(app, owner, &newest, false)).await?;
    assert_eq!(
        Box::pin(shop(app, owner, server, host)).await?.database_name(),
        "shop_2"
    );
    let newest = Site::query().order_by(Site::id.desc()).first_or_fail().await?;
    Box::pin(remove(app, owner, &newest, true)).await?;
    Ok(())
}

pub(crate) async fn kept_on(server: &Server) -> laravel::Result<Vec<String>> {
    KeptDatabase::query()
        .filter(KeptDatabase::server_id.eq(server.id))
        .order_by(KeptDatabase::id)
        .pluck(KeptDatabase::name)
        .await
}

/// Takes the site off the panel after its server stopped answering, and leaves its database.
async fn forget(app: &Application, owner: &User, web: &Server, site: &Site) -> laravel::Result<()> {
    update!(Server::query().filter(Server::id.eq(web.id)) {
        metrics_failures: 3,
        metrics_failed_at: laravel::now(),
    })
    .await?;
    app.delete(format!("/sites/{}", site.public_id))
        .signed_in_as(owner)
        .json(json!({
            "confirmation": site.name, "forget": true,
            "logins": logins(site).await?,
        }))
        .await
        .assert_redirect();
    app.assert_model_missing(site).await;
    Ok(())
}

#[laravel::test]
async fn a_database_that_went_before_its_site_is_not_remembered(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    removal_agent(&runner);
    let (owner, team) = support::owner().await?;
    let web = ready_server(&team, ServerRole::App).await?;
    let host = ready_server(&team, ServerRole::Database).await?;
    let site = shop(&app, &owner, &web, Some(&host)).await?;
    create!(SiteDatabase {
        site: &site,
        name: "shop",
        username: "shop"
    })
    .await?;
    // The database server drops it. Then the app server goes away.
    runner.on_key("site.remove", FakeResponse::exit(1));
    app.delete(format!("/sites/{}", site.public_id))
        .signed_in_as(&owner)
        .json(json!({
            "confirmation": site.name, "forget": false, "drop_database": true,
            "logins": logins(&site).await?,
        }))
        .await
        .assert_redirect();
    Box::pin(app.job(removal(&site).await?).into_future())
        .await
        .assert_succeeded();
    let site = Site::find_or_fail(site.id).await?;
    assert!(site.removal_error.is_some());

    forget(&app, &owner, &web, &site).await?;
    assert!(kept_on(&host).await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn both_databases_of_a_site_with_a_restore_are_remembered(app: Application) -> laravel::Result<()> {
    use app::models::{BackupRestore, RestoreStatus};
    let _queue = laravel::queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    removal_agent(&runner);
    let (owner, team) = support::owner().await?;
    // On the page of a site whose server is gone, and with the ordinary removal.
    for gone in [true, false] {
        let web = ready_server(&team, ServerRole::App).await?;
        let host = ready_server(&team, ServerRole::Database).await?;
        let site = shop(&app, &owner, &web, Some(&host)).await?;
        create!(SiteDatabase {
            site: &site,
            name: "shop",
            username: "shop"
        })
        .await?;
        let now = laravel::now().timestamp();
        create!(BackupRestore {
            team_id: site.team_id,
            site_id: Some(site.id),
            server_id: Some(host.id),
            site_name: &site.name,
            domain: &site.domain,
            database_name: "shop",
            restored_name: "shop_restored_20261223",
            kept_name: Some("shop_before_20261223".to_owned()),
            actor: "Ada",
            status: RestoreStatus::Live,
            backup_at: now,
            backup_bytes: 1_i64,
            ready_at: Some(now),
            switched_at: Some(now),
        })
        .await?;
        if gone {
            forget(&app, &owner, &web, &site).await?;
        } else {
            remove(&app, &owner, &site, false).await?;
        }
        assert_eq!(kept_on(&host).await?, ["shop", "shop_before_20261223"], "{gone}");
    }
    Ok(())
}

/// A restore still runs on the database server, as far as the panel knows.
#[laravel::test]
async fn only_a_server_that_is_gone_takes_a_site_with_a_running_restore(app: Application) -> laravel::Result<()> {
    use app::models::{BackupRestore, RestoreStatus};
    let _queue = laravel::queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    removal_agent(&runner);
    runner.on_key("job.stop", FakeResponse::exit(255));
    let (owner, team) = support::owner().await?;
    let web = ready_server(&team, ServerRole::App).await?;
    let host = ready_server(&team, ServerRole::Database).await?;
    let away = |id: u64, failures: i32| async move {
        update!(Server::query().filter(Server::id.eq(id)) {
            metrics_failures: failures,
            metrics_failed_at: laravel::now(),
        })
        .await
    };
    for status in [RestoreStatus::Restoring, RestoreStatus::Switching] {
        let site = shop(&app, &owner, &web, Some(&host)).await?;
        create!(SiteDatabase {
            site: &site,
            name: "shop",
            username: "shop"
        })
        .await?;
        let now = laravel::now().timestamp();
        create!(BackupRestore {
            team_id: site.team_id,
            site_id: Some(site.id),
            server_id: Some(host.id),
            site_name: &site.name,
            domain: &site.domain,
            database_name: "shop",
            restored_name: "shop_restored_20261223",
            actor: "Ada",
            status,
            backup_at: now,
            backup_bytes: 1_i64,
            job_id: Some(laravel::str::uuid7()),
            sent_at: Some(now),
        })
        .await?;
        // The site's own server is gone. That of the database answers, so how this ends can be known.
        away(web.id, 3).await?;
        app.delete(format!("/sites/{}", site.public_id))
            .signed_in_as(&owner)
            .json(json!({"confirmation": site.name, "forget": true, "logins": logins(&site).await?}))
            .await
            .assert_status(422)
            .assert_invalid(&["confirmation"]);
        app.assert_model_exists(&site).await;
        away(web.id, 0).await?;

        // The other way round nobody can ask, so the site goes and leaves what is there.
        away(host.id, 3).await?;
        remove(&app, &owner, &site, false).await?;
        away(host.id, 0).await?;
    }
    Ok(())
}

#[laravel::test]
async fn a_database_of_a_setup_that_failed_is_remembered(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    removal_agent(&runner);
    let (owner, team) = support::owner().await?;
    let web = ready_server(&team, ServerRole::App).await?;
    let host = ready_server(&team, ServerRole::Database).await?;
    let site = shop(&app, &owner, &web, Some(&host)).await?;
    // The server made the database, and the app server cannot reach it.
    runner.on_key("database.grant", FakeResponse::ok().stdout(CA));
    let open = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let probe = open.clone();
    runner.on(
        move |command| command.key == "database.probe" && !probe.load(std::sync::atomic::Ordering::Relaxed),
        FakeResponse::exit(1),
    );
    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
        .await
        .assert_succeeded();
    let failed = Site::find_or_fail(site.id).await?;
    assert_eq!(failed.setup_status, SetupStatus::Failed);
    assert_eq!(kept_on(&host).await?, ["shop"]);
    // It is not one without a site yet.
    let page = app
        .get(format!("/servers/{}/databases", host.public_id))
        .acting_as(&owner)
        .await;
    page.assert_inertia().missing("kept_databases");

    // The next try uses the same one.
    open.store(true, std::sync::atomic::Ordering::Relaxed);
    Box::pin(app.job(SetUpSite { site: failed }).into_future())
        .await
        .assert_succeeded();
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    assert_eq!(site.database_name(), "shop");
    assert!(kept_on(&host).await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn a_setup_identifies_a_changed_host_key_on_the_app_server(app: Application) -> laravel::Result<()> {
    let site = Site::factory().create().await?;
    let mut remote = support::FakeRemote::new();
    remote.rebuilt = Some(site.server_id);
    remote.install(&app);
    app.job(SetUpSite { site: site.clone() }).await.assert_succeeded();
    let failed = Site::find_or_fail(site.id).await?;
    assert_eq!(failed.setup_error_code.as_deref(), Some("app_host_key"));
    assert!(failed.setup_error.unwrap().contains("SECURITY: the SSH host key"));
    Ok(())
}

#[laravel::test]
async fn a_database_server_with_another_host_key_is_named(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let web = ready_server(&team, ServerRole::App).await?;
    let mut host = ready_server(&team, ServerRole::Database).await?;
    update!(host {
        agent_version: "0.16.0"
    })
    .await?;
    let mut remote = support::FakeRemote::new();
    remote.rebuilt = Some(host.id);
    let runner = remote.install(&app);
    removal_agent(&runner);
    let mut site = shop(&app, &owner, &web, Some(&host)).await?;
    let why = format!(
        "Could not connect to {}. SECURITY: the SSH host key of {} does not match",
        host.name, host.ip_address
    );
    // The second time the site has its database there already, and the setup only asks for the certificate.
    for placed in [false, true] {
        if placed {
            let name = site.database_name();
            update!(site {
                database_network: Some("public"),
                environment: format!(
                    "DATABASE_URL=postgres://{name}:keepme@{}:5432/{name}\n",
                    host.ip_address
                )
            })
            .await?;
        }
        Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
            .await
            .assert_succeeded();
        let failed = Site::find_or_fail(site.id).await?;
        let error = failed.setup_error.unwrap_or_default();
        assert!(error.starts_with(&why), "{placed}: {error}");
        assert_eq!(failed.setup_error_code.as_deref(), Some("database_host_key"));
        // Nothing ran there, so nothing was opened.
        assert!(!failed.database_login_unsure, "{placed}");
    }
    Ok(())
}

/// The name belongs to somebody else, so the server opened nothing.
#[laravel::test]
async fn a_refused_name_leaves_nothing_open(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    removal_agent(&runner);
    let (owner, team) = support::owner().await?;
    let web = ready_server(&team, ServerRole::App).await?;
    let host = ready_server(&team, ServerRole::Database).await?;
    let site = shop(&app, &owner, &web, Some(&host)).await?;
    runner.on_key("database.grant", FakeResponse::exit(1).stderr(TAKEN));
    runner.on_key("database.revoke", FakeResponse::exit(255));
    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
        .await
        .assert_succeeded();
    let failed = Site::find_or_fail(site.id).await?;
    let error = failed.setup_error.unwrap_or_default();
    assert!(error.contains("already has a user shop"), "{error}");
    assert!(!failed.database_login_unsure);
    assert!(kept_on(&host).await?.is_empty());
    Ok(())
}

/// Its firewall failed after the server made the database.
#[laravel::test]
async fn a_database_that_the_server_could_not_open_is_remembered(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let web = ready_server(&team, ServerRole::App).await?;
    // 255 is a connection that broke: nobody knows then what the server did.
    // An agent before 0.15.0 never says that the database is there, so without that word it is open too.
    let opened = "made the database, but could not open it";
    let unfinished = "did not finish setting up the database";
    let silent = "did not say whether it made the database";
    for (left, exit, cleanup, reason, reserved) in [
        (true, 1, 0, opened, true),
        (true, 1, 255, opened, true),
        (false, 1, 0, unfinished, false),
        (false, 1, 1, unfinished, false),
        (false, 255, 0, silent, true),
        (false, 255, 255, silent, true),
        (false, 124, 0, silent, true),
    ] {
        let runner = support::FakeRemote::new().install(&app);
        removal_agent(&runner);
        let host = ready_server(&team, ServerRole::Database).await?;
        let site = shop(&app, &owner, &web, Some(&host)).await?;
        let words = if left {
            sokmo_engine::agent::DATABASE_LEFT
        } else {
            "No firewall"
        };
        let said = format!("Error: {words}\n\nCaused by:\n    ufw failed");
        runner.on_key("database.grant", FakeResponse::exit(exit).stdout(said));
        runner.on_key("database.revoke", FakeResponse::exit(cleanup));
        Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
            .await
            .assert_succeeded();
        let failed = Site::find_or_fail(site.id).await?;
        assert_eq!(failed.setup_status, SetupStatus::Failed);
        let error = failed.setup_error.clone().unwrap_or_default();
        assert!(error.starts_with(&format!("{} {reason}", host.name)), "{error}");
        assert!(!error.contains("ufw failed"), "{error}");
        assert_eq!(failed.database_login_unsure, cleanup != 0, "{error}");
        assert!(runner.keys().contains(&"database.revoke".to_owned()));
        let kept = kept_on(&host).await?;
        assert_eq!(kept.len(), usize::from(reserved), "{exit}: {kept:?}");
        failed.delete().await?;
    }
    Ok(())
}

#[laravel::test]
async fn a_failed_cleanup_never_hides_why_the_setup_failed(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let web = ready_server(&team, ServerRole::App).await?;
    for (step, said, reason, open) in [
        (
            "database.probe",
            "no room for it",
            "The app server cannot reach PostgreSQL on port 5432.",
            false,
        ),
        ("site.pg-ca", "no room for it", "no room for it", false),
        // The answer about this file can hold a secret, so only known reasons are told.
        (
            "site.env",
            "sh: 1: cannot create .env: No space left on device",
            "The disk of the server is full. Free some space, then try again.",
            true,
        ),
    ] {
        let runner = support::FakeRemote::new().install(&app);
        removal_agent(&runner);
        let host = ready_server(&team, ServerRole::Database).await?;
        let site = shop(&app, &owner, &web, Some(&host)).await?;
        runner.on_key("database.grant", FakeResponse::ok().stdout(CA));
        runner.on_key(step, FakeResponse::exit(1).stderr(said));
        runner.on_key("database.revoke", FakeResponse::exit(255).stderr("connection lost"));
        Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
            .await
            .assert_succeeded();
        let failed = Site::find_or_fail(site.id).await?;
        let error = failed.setup_error.clone().unwrap_or_default();
        assert!(error.contains(reason), "{step}: {error}");
        assert!(!error.contains("connection lost"), "{step}: {error}");
        assert!(!error.contains("cannot create"), "{step}: {error}");
        assert!(error.ends_with(reason), "{step}: {error}");
        assert!(failed.database_login_unsure, "{step}");
        // Here the site has its database already, and the panel still counts the grant.
        assert_eq!(failed.database_network.is_some(), open);
        failed.delete().await?;
    }
    Ok(())
}

pub(crate) const TAKEN: &str = "Error: A PostgreSQL role already exists for another site.";
/// A database server still knows the grant of a site that left its database there.
pub(crate) const KEPT: &str = "Error: Revoke the previous database grant first";

#[laravel::test]
async fn a_name_that_the_server_has_already_makes_way_for_the_next(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    removal_agent(&runner);
    let (owner, team) = support::owner().await?;
    let server = ready_server(&team, ServerRole::AppDatabase).await?;
    let site = shop(&app, &owner, &server, None).await?;
    // Two of them were kept before the panel remembered any.
    for name in ["shop", "shop_2"] {
        let own = format!("\"database\":\"{name}\"");
        runner.on(
            move |command| command.key == "site.apply" && stdin(command).contains(&own),
            FakeResponse::exit(1).stderr(TAKEN),
        );
    }
    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
        .await
        .assert_succeeded();
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    assert_eq!(site.database_name(), "shop_3");
    assert_ne!(site.unix_user(), "shop");
    assert!(site.environment.as_deref().unwrap().contains("/shop_3"));
    // Nothing touched the others.
    assert!(!runner.keys().iter().any(|key| key == "site.remove"));

    // A site with a database keeps its name, whatever the server says.
    runner.on_key("site.apply", FakeResponse::exit(1).stderr(TAKEN));
    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
        .await
        .assert_succeeded();
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, SetupStatus::Failed);
    assert_eq!(site.database_name(), "shop_3");
    Ok(())
}

/// The names of somebody else on the server, in PostgreSQL and as groups of Ubuntu. The agent names the first
/// one that is in its way, and `old` leaves the name out.
fn refuse_names(runner: &sokmo_engine::FakeRunner, old: bool, roles: &[&str], groups: &[&str]) {
    for (field, names, group) in [
        ("database", roles, false),
        ("user", groups, true),
        ("database", groups, true),
        ("user", roles, false),
    ] {
        for name in names {
            let own = format!("\"{field}\":\"{name}\"");
            let reason = match (group, old) {
                // With one name for both, the server finds the group when it makes the user.
                (true, _) if field == "user" => format!("Error: Unix group {name} already exists"),
                (true, _) => format!("Error: Database role {name} matches an existing Unix group"),
                (false, true) => TAKEN.to_owned(),
                (false, false) => format!("{TAKEN} It is named {name}."),
            };
            runner.on(
                move |command| command.key == "site.apply" && stdin(command).contains(&own),
                FakeResponse::exit(1).stderr(reason),
            );
        }
    }
}

/// Old agent, other server, chosen user and database, roles and groups there, and what the site gets.
type Taken = (
    bool,
    bool,
    [&'static str; 2],
    &'static [&'static str],
    &'static [&'static str],
    [&'static str; 2],
);

#[laravel::test]
async fn only_the_name_that_is_taken_makes_way(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let both = ready_server(&team, ServerRole::AppDatabase).await?;
    let host = ready_server(&team, ServerRole::Database).await?;
    let cases: [Taken; 8] = [
        (
            false,
            false,
            ["shop", "shop"],
            &["shop", "shop2", "shop3"],
            &[],
            ["shop4", "shop_2"],
        ),
        (
            true,
            false,
            ["shop", "shop"],
            &["shop", "shop2", "shop3"],
            &[],
            ["shop4", "shop_4"],
        ),
        (
            false,
            false,
            ["storefront", "orders"],
            &["orders", "orders_2"],
            &[],
            ["storefront", "orders_3"],
        ),
        (false, false, ["store", "orders"], &["store"], &[], ["store2", "orders"]),
        (false, true, ["store", "orders"], &["store"], &[], ["store2", "orders"]),
        (false, false, ["shop", "wheel"], &[], &["wheel"], ["shop", "wheel_2"]),
        (false, false, ["wheel", "wheel"], &[], &["wheel"], ["wheel2", "wheel_2"]),
        (false, true, ["shop", "wheel"], &[], &["wheel"], ["shop", "wheel_2"]),
    ];
    for (old, elsewhere, [user, database], roles, groups, expected) in cases {
        let runner = support::FakeRemote::new().install(&app);
        let version = if old { "0.9.0" } else { "0.15.0" };
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout(format!("sokmo-agent {version} protocol 1 configured")),
        );
        refuse_names(&runner, old, roles, groups);
        runner.on_key("database.grant", FakeResponse::ok().stdout(CA));
        let mut site = shop(&app, &owner, &both, elsewhere.then_some(&host)).await?;
        update!(site {
            user_name: user,
            database_role: database
        })
        .await?;
        Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
            .await
            .assert_succeeded();
        let site = Site::find_or_fail(site.id).await?;
        assert_eq!(
            site.setup_status,
            SetupStatus::Ok,
            "{user}, {roles:?}: {:?}",
            site.setup_error
        );
        assert_eq!(
            [site.unix_user(), site.database_name()],
            expected,
            "{user}, {roles:?}, old {old}"
        );
        // A setup that was cut off can have opened the way to the first one already.
        let closed = runner.history().iter().any(|command| {
            command.key == "database.revoke" && stdin(command).contains(&format!("\"name\":\"{database}\""))
        });
        assert_eq!(
            closed,
            elsewhere && site.database_name() != database,
            "{user}, {database}"
        );
        site.delete().await?;
    }
    Ok(())
}

/// The panel stopped after the server had opened the database over the public network. The next try begins
/// with the private one, and the server then speaks of this site and not of another.
#[laravel::test]
async fn a_setup_that_was_cut_off_keeps_the_name_of_its_own_database(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let web = ready_server(&team, ServerRole::App).await?;
    let host = ready_server(&team, ServerRole::Database).await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.15.0 protocol 1 configured"),
    );
    let asked = std::sync::atomic::AtomicBool::new(false);
    runner.on(
        move |command| command.key == "database.grant" && !asked.swap(true, std::sync::atomic::Ordering::Relaxed),
        FakeResponse::exit(1).stderr(KEPT),
    );
    // It keeps the owner with the first name, so no other name can work.
    runner.on(
        |command| command.key == "database.grant" && !stdin(command).contains("\"name\":\"shop\""),
        FakeResponse::exit(1).stderr(KEPT),
    );
    runner.on_key("database.grant", FakeResponse::ok().stdout(CA));
    let site = shop(&app, &owner, &web, Some(&host)).await?;
    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
        .await
        .assert_succeeded();
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    assert_eq!(site.database_name(), "shop");
    let keys = runner.keys();
    let database: Vec<_> = keys
        .iter()
        .filter(|key| key.starts_with("database.") && *key != "database.probe")
        .collect();
    assert_eq!(database[..3], ["database.grant", "database.revoke", "database.grant"]);
    Ok(())
}

#[laravel::test]
async fn a_taken_name_on_the_database_server_makes_way_too(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let web = ready_server(&team, ServerRole::App).await?;
    let host = ready_server(&team, ServerRole::Database).await?;
    // Somebody may have files there already, for example after they got SSH access.
    for (agent, with_keys, words) in [
        ("0.15.0", false, TAKEN),
        ("0.15.0", true, TAKEN),
        ("0.15.0", false, KEPT),
        ("0.12.0", false, TAKEN),
    ] {
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout(format!("sokmo-agent {agent} protocol 1 configured")),
        );
        runner.on(
            |command| command.key == "database.grant" && stdin(command).contains("\"name\":\"shop\""),
            FakeResponse::exit(1).stderr(words),
        );
        runner.on_key("database.grant", FakeResponse::ok().stdout(CA));
        let mut site = shop(&app, &owner, &web, Some(&host)).await?;
        if with_keys {
            update!(site {
                ssh_keys_version: 1_i64,
                ssh_keys_synced_version: 1_i64
            })
            .await?;
        }
        Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
            .await
            .assert_succeeded();
        let site = Site::find_or_fail(site.id).await?;
        assert!(!runner.keys().iter().any(|key| key == "site.remove"));
        if agent == "0.12.0" {
            // It holds a site to its first name, so the site stays as it is and says why.
            assert_eq!(site.setup_status, SetupStatus::Failed);
            assert_eq!(site.database_name(), "shop");
            let error = site.setup_error.clone().unwrap();
            assert!(
                error.contains("already has a user shop that is not of this site."),
                "{error}"
            );
        } else {
            assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
            assert_eq!(
                (site.database_name().as_str(), site.unix_user().as_str()),
                ("shop_2", "shop")
            );
            let applied: Vec<_> = runner.history().into_iter().filter(|c| c.key == "site.apply").collect();
            assert!(stdin(&applied[1]).contains("\"database\":\"shop_2\""));
            assert_eq!(KeptDatabase::query().count().await?, 0);
        }
        site.delete().await?;
    }
    Ok(())
}
