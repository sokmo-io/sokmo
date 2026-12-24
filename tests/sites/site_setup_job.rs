use crate::support;

use crate::support::SignsIn as _;
use app::jobs::{PushEnvironment, RemoveSite, SetUpSite};
use app::models::{AuditLog, DeploymentStatus, Server, ServerStatus, SetupStatus, Site, SiteDatabase};
use laravel::model::{create, update};
use laravel::queue::Job;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use sokmo_engine::{FakeResponse, RemoteCommand};

const CA: &str = "-----BEGIN CERTIFICATE-----\nU29rbW8=\n-----END CERTIFICATE-----\n";

fn stdin(command: &RemoteCommand) -> String {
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
        .acting_as(&user)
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
        .acting_as(&owner)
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
    use app::models::ServerRole;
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
                format!("sudo -n /usr/sbin/sokmo-agent site pg-ca {}", site.id)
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
            .json(json!({"confirmation":"wrong"}))
            .await
            .assert_invalid(&["confirmation"]);
        app.delete(&path)
            .signed_in_as(&owner)
            .json(json!({"confirmation":site.name,"drop_database":fallback}))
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
        .acting_as(&owner)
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
    app.post(&path).acting_as(&owner).json(change).await.assert_redirect();
    Box::pin(app.job(support::environment_job(&site).await?).into_future())
        .await
        .assert_succeeded();
    let saved = Site::find_or_fail(site.id).await?;
    assert_eq!(saved.database, "none");
    assert!(saved.database_server_id.is_none());
    assert!(saved.environment.as_deref().unwrap().contains("DATABASE_URL=new"));
    assert_eq!(runner.keys(), ["database.revoke", "site.app_key", "site.env"]);
    assert!(stdin(&runner.history()[0]).contains("\"drop_database\":false"));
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
        .acting_as(&owner)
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
        assert_eq!(current.environment.as_deref().unwrap(), "DATABASE_URL=old");
        app.post(&path)
            .acting_as(&owner)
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
    assert_eq!(runner.keys(), ["database.revoke", "site.app_key", "site.env"]);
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
    assert!(saved.database_revoking_at.is_none());
    assert!(saved.databases().exists().await?);
    assert_eq!(saved.database_network.as_deref(), Some("private"));
    databases::undo_setup(&support::FakeRemote::new(), &mut saved).await?;
    assert!(!saved.databases().exists().await?);
    assert!(saved.database_network.is_none());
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
    sites::remove(&owner, &site, &site.name, false, None, None).await?;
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
    let confirm = [("confirmation", site.name.as_str())];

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

    app.post(&setup).acting_as(&owner).await.assert_redirect_to(&path);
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
    assert_eq!(runner.keys(), ["agent.version", "site.remove"]);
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
        .acting_as(&owner)
        .from(&path)
        .form([("key", "DATABASE_URL"), ("remove", "1")])
        .await
        .assert_redirect_to(&path);

    assert!(runner.keys().is_empty());
    Box::pin(app.job(support::environment_job(&site).await?).into_future())
        .await
        .assert_succeeded();
    assert_eq!(runner.keys(), ["database.revoke", "site.app_key", "site.env"]);
    let request: serde_json::Value = serde_json::from_str(&stdin(&runner.history()[0]))?;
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
    queue.assert_pushed_times::<PushEnvironment>(1);
    Ok(())
}

async fn removal(site: &Site) -> laravel::Result<RemoveSite> {
    Ok(RemoveSite {
        site_id: site.id,
        removal_id: Site::find_or_fail(site.id).await?.removal_id.expect("queued removal"),
    })
}

async fn enable_site_agent(site: &Site) -> laravel::Result<()> {
    let mut server = Server::find_or_fail(site.server_id).await?;
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: &keys.private_key
    })
    .await?;
    Ok(())
}

fn removal_agent(runner: &sokmo_engine::FakeRunner) {
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.9.0 protocol 1 configured"),
    );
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
        for body in [
            json!({}),
            json!({"confirmation":format!("{}!", site.name), "drop_database":true}),
        ] {
            app.delete(&path)
                .signed_in_as(&owner)
                .json(body)
                .await
                .assert_status(422)
                .assert_invalid(&["confirmation"]);
        }
        assert_eq!(runner.keys().len(), before);
        app.assert_model_exists(&site).await;
        let mut body = json!({"confirmation": site.name});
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
            .json(json!({"confirmation":site.name,"drop_database":!drop_database}))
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
        assert_eq!(&runner.keys()[before..], ["agent.version", "site.remove"]);
        let flag = if drop_database { " --drop-database" } else { "" };
        assert_eq!(
            runner.history()[before + 1].script,
            format!("sudo -n /usr/sbin/sokmo-agent site remove {}{flag}", site.id)
        );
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
        .json(json!({"confirmation":site.name,"drop_database":true}))
        .await
        .assert_status(422)
        .assert_invalid(&["drop_database"]);
    let mut deployment = deployments::deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?;
    for status in [DeploymentStatus::Queued, DeploymentStatus::Running] {
        update!(deployment { status }).await?;
        app.delete(&path)
            .signed_in_as(&owner)
            .json(json!({"confirmation":site.name}))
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
    update!(site {
        database: "server",
        database_server_id: Some(db.id)
    })
    .await?;
    app.delete(format!("/sites/{}", site.public_id))
        .signed_in_as(&owner)
        .json(json!({"confirmation":site.name,"drop_database":true}))
        .await
        .assert_redirect();
    let old = removal(&site).await?;
    Box::pin(app.job(removal(&site).await?).into_future())
        .await
        .assert_succeeded();
    assert_eq!(runner.keys(), ["agent.version", "agent.update", "agent.version"]);
    let failed = Site::find_or_fail(site.id).await?;
    assert!(!failed.removing());
    assert!(failed.removal_error.as_deref().unwrap().contains("0.9.0"));
    app.assert_database_has(
        "audit_logs",
        json!({"action":"site.delete","result":"failed","target":site.domain}),
    )
    .await;
    app.delete(format!("/sites/{}", site.public_id))
        .signed_in_as(&owner)
        .json(json!({"confirmation":site.name}))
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
            "database.revoke",
            "site.remove"
        ]
    );
    app.assert_model_missing(&site).await;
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
        let (site, ..) = mysql_site(&team, "0.15.0", elsewhere).await?;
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
        let (mut site, mut web, _) = mysql_site(&team, "0.15.0", true).await?;
        update!(site {
            runtime: app::models::Runtime::Go
        })
        .await?;
        if !private {
            update!(web {
                private_ip_address: None
            })
            .await?;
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
    let (mut site, ..) = mysql_site(&team, "0.15.0", true).await?;
    update!(site {
        runtime: app::models::Runtime::Php
    })
    .await?;
    let address = "mysql://shop:secret@203.0.113.4:3306/shop";
    let public = format!("{address}?ssl-mode=verify_identity&ssl-ca=/home/shop/database-ca.pem");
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
        assert_eq!(Site::find_or_fail(site.id).await?.setup_waiting_at, None);
    }
    assert!(runner.keys().is_empty());
    Ok(())
}

#[laravel::test]
async fn a_setup_that_never_got_its_turn_fails_with_a_reason(app: Application) -> laravel::Result<()> {
    support::FakeRemote::new().install(&app);
    let (site, _) = change_behind_a_deploy(&app).await?;
    // One failure is the end, as before. Only waiting takes more tries.
    assert_eq!(SetUpSite::options().max_errors, Some(1));

    app.job(SetUpSite { site: site.clone() })
        .await
        .assert_released_after(15.seconds());
    app.travel_to(laravel::now().plus(4.hours()));
    app::actions::recovery::recover_lost_runs().await?;
    let failed = Site::find_or_fail(site.id).await?;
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
