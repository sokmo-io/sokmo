mod support;

use app::jobs::{PushEnvironment, SetUpSite};
use app::models::{AuditLog, Server, ServerStatus, SetupStatus, Site, SiteDatabase};
use laravel::model::update;
use laravel::testing::prelude::*;
use sokmo_engine::{FakeResponse, RemoteCommand};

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

    app.job(SetUpSite { site: site.clone() }).await.assert_succeeded();

    let site = Site::find_or_fail(site.id).await?;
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
    let slug = site.slug();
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

    app.job(SetUpSite { site: site.clone() }).await.assert_succeeded();

    let site = Site::find_or_fail(site.id).await?;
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
    let site = Site::factory().create().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        status: ServerStatus::Provisioning
    })
    .await?;

    app.job(SetUpSite { site: site.clone() }).await.assert_succeeded();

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

    // The key is not shown anywhere.
    app.get(format!("/sites/{}/environment", site.public_id))
        .acting_as(&user)
        .await
        .assert_dont_see("c2VydmVyLWdlbmVyYXRlZC1rZXk");

    Ok(())
}

#[laravel::test]
async fn a_site_that_is_not_set_up_gets_its_env_from_the_setup(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let site = Site::factory().create().await?;

    app.job(PushEnvironment { site }).await.assert_succeeded();

    assert!(runner.keys().is_empty());

    Ok(())
}

#[laravel::test]
async fn root_rechecks_ownership_even_after_database_creation(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let site = Site::factory().create().await?;
    app.job(SetUpSite { site: site.clone() }).await.assert_succeeded();
    assert!(site.databases().exists().await?);
    let retry = support::FakeRemote::new().install(&app);
    retry.on_key(
        "site.user",
        FakeResponse::exit(3).stderr("Sokmo did not make it for this site."),
    );
    app.job(SetUpSite { site: site.clone() }).await.assert_succeeded();
    assert_eq!(retry.keys(), ["site.user"]);
    assert_eq!(stdin(&runner.history()[0]), stdin(&retry.history()[0]));
    assert_eq!(Site::find_or_fail(site.id).await?.setup_status, SetupStatus::Failed);
    Ok(())
}
