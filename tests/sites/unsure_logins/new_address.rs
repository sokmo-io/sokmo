//! A setup makes the login of a live app again, and its database has another address or password by then.

use super::*;
use app::actions::deployments::{self, Actor};
use app::models::{Deployment, DeploymentStatus, Trigger};

#[path = "../../../database/migrations/2026_12_30_000702_remember_a_new_database_address.rs"]
mod new_address_migration;

#[laravel::test]
async fn the_migration_remembers_unsure_logins_only_for_apps_that_may_be_running(
    _app: Application,
) -> laravel::Result<()> {
    let mut expected = Vec::new();
    for live in [Live::Known, Live::Lost, Live::Unnamed] {
        let mut site = Site::factory().create().await?;
        live.save(&mut site).await?;
        expected.push(site.id);
    }
    let mut new = Site::factory().create().await?;
    update!(new {
        database_login_unsure: true
    })
    .await?;
    let mut sure = Site::factory().create().await?;
    Live::Known.save(&mut sure).await?;
    update!(sure {
        database_login_unsure: false
    })
    .await?;

    laravel::db::transaction(async |tx| {
        tx.query("ALTER TABLE sites RENAME COLUMN database_address_new TO original_database_address_new")
            .statement()
            .await?;
        new_address_migration::migrate(tx).await
    })
    .await?;
    let marked = Site::query()
        .filter(Site::database_address_new.eq(true))
        .order_by(Site::id)
        .pluck(Site::id)
        .await?;
    assert_eq!(marked, expected);
    Ok(())
}

/// A live app whose login a removal closed, before the site's own server refused.
async fn closed_shop(app: &Application, login: &Shared) -> laravel::Result<Shop> {
    let shop = Box::pin(live_shop(app, false, Live::Known)).await?;
    login.lock().unwrap().password = None;
    Ok(shop)
}

/// The address has a password that Sokmo did not make, so the login gets a new one.
async fn other_password(shop: &Shop) -> laravel::Result<()> {
    let mut site = Site::find_or_fail(shop.site.id).await?;
    let environment = site.environment.as_deref().unwrap().clone();
    let name = site.database_name();
    let (_, rest) = environment.split_once(&format!("//{name}:")).unwrap();
    let (password, _) = rest.split_once('@').unwrap();
    update!(site {
        environment: environment.replace(password, "by-hand")
    })
    .await?;
    Ok(())
}

/// The commands of one setup.
async fn sent(app: &Application, shop: &Shop, runner: &FakeRunner) -> laravel::Result<(Site, Vec<String>)> {
    let before = runner.keys().len();
    let site = shop.set_up(app).await?;
    Ok((site, runner.keys().split_off(before)))
}

/// Additional restarts requested by setup, beyond what `site.apply` does itself.
fn restarts(keys: &[String]) -> usize {
    keys.iter().filter(|key| *key == "site.restart").count()
}

#[laravel::test]
async fn the_app_starts_again_with_the_new_address_of_its_database(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for moved in [true, false] {
        let runner = FakeRemote::new().install(&app);
        let login = database_server(&runner);
        let shop = Box::pin(closed_shop(&app, &login)).await?;
        if moved {
            private_network(&shop, true).await?;
        } else {
            other_password(&shop).await?;
        }
        let (site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{moved}: {:?}", site.setup_error);
        assert!(can_sign_in(&login), "{moved}");
        assert_eq!(login.lock().unwrap().address == PRIVATE, moved);
        assert_eq!(restarts(&keys), 1, "{moved}: {keys:?}");
        let last = |key: &str| keys.iter().rposition(|sent| sent == key);
        assert!(last("site.env") < last("site.restart"), "{moved}: {keys:?}");
        assert!(site.environment_changes.is_empty(), "{moved}");
        assert!(!site.database_address_new, "{moved}");
        assert_eq!(site.environment_status(), None, "{moved}: nobody checked the app");

        let (_, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
        assert_eq!(restarts(&keys), 0, "{moved}: {keys:?}");
        site.delete().await?;
    }
    Ok(())
}

#[laravel::test]
async fn an_app_with_the_same_address_is_not_restarted_again(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let login = database_server(&runner);
    let shop = Box::pin(closed_shop(&app, &login)).await?;
    let (site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    assert!(can_sign_in(&login));
    assert_eq!(restarts(&keys), 0, "{keys:?}");
    Ok(())
}

/// The agent can restart running Rust and Go units in `site.apply` even when the panel lost track of the release.
#[laravel::test]
async fn without_a_known_release_setup_requests_no_additional_restart(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for lost in [false, true] {
        let runner = FakeRemote::new().install(&app);
        let login = database_server(&runner);
        let shop = Box::pin(new_shop(&app)).await?;
        private_network(&shop, false).await?;
        let mut site = shop.set_up(&app).await?;
        if lost {
            Live::Lost.save(&mut site).await?;
        }
        update!(site {
            database_login_unsure: true
        })
        .await?;
        login.lock().unwrap().password = None;
        private_network(&shop, true).await?;
        let (site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{lost}: {:?}", site.setup_error);
        assert_eq!(login.lock().unwrap().address, PRIVATE);
        assert!(keys.iter().any(|key| key == "site.apply"), "{keys:?}");
        assert_eq!(restarts(&keys), 0, "{lost}: {keys:?}");
        assert_eq!(!site.environment_changes.is_empty(), lost);
        site.delete().await?;
    }
    Ok(())
}

#[laravel::test]
async fn a_public_address_waits_for_a_known_release_and_then_gets_its_restart(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for agent in [true, false] {
        let runner = FakeRemote::new().install(&app);
        let login = database_server(&runner);
        let shop = Box::pin(live_shop(&app, false, Live::Lost)).await?;
        login.lock().unwrap().password = None;
        other_password(&shop).await?;
        let (mut site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
        assert_eq!(site.database_network.as_deref(), Some("public"));
        assert!(site.database_address_new);
        assert_eq!(restarts(&keys), 0, "{keys:?}");

        Live::Known.save(&mut site).await?;
        update!(site {
            database_login_unsure: false
        })
        .await?;
        if !agent {
            let mut server = Server::find_or_fail(site.server_id).await?;
            update!(server { ssh_user: "root" }).await?;
        }
        let (site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
        assert!(!keys.iter().any(|key| key == "database.grant"));
        assert!(keys.iter().any(|key| key == "site.env"));
        assert_eq!(restarts(&keys), 1, "{agent}: {keys:?}");
        assert!(!site.database_address_new);
        assert!(site.environment_changes.is_empty());
        site.delete().await?;
    }
    Ok(())
}

#[laravel::test]
async fn an_app_key_collected_during_setup_is_not_a_database_change(app: Application) -> laravel::Result<()> {
    use app::services::remote::Remote;

    let _queue = laravel::queue::fake();
    let login = database_server(&FakeRemote::new().install(&app));
    let shop = Box::pin(closed_shop(&app, &login)).await?;
    let server = Server::find_or_fail(shop.site.server_id).await?;
    let mut remote = FakeRemote::new();
    let login = database_server(&remote.runner);
    let connection = remote.connect(&server).await?;
    let pause = remote.pause("database.grant");
    let runner = remote.install(&app);
    let mut setup = Box::pin(sent(&app, &shop, &runner));
    tokio::select! {
        result = &mut setup => panic!("no grant: {:?}", result?.0.setup_error),
        () = pause.started.notified() => {}
    }
    let key = laravel::str::random(32);
    runner.on_key("site.app_key", FakeResponse::ok().stdout(format!("APP_KEY={key}")));
    app::actions::environments::take_app_keys(&connection, &server).await?;
    let collected = Site::find_or_fail(shop.site.id).await?;
    assert!(collected.environment.as_deref().unwrap().contains(&key));
    pause.resume.notify_one();
    let (site, keys) = setup.await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    assert!(can_sign_in(&login));
    assert!(login.lock().unwrap().delivered.contains(&key));
    assert_eq!(restarts(&keys), 0, "{keys:?}");
    assert!(site.environment_changes.is_empty());
    Ok(())
}

/// The address is saved by then, so the next setup finds the same one. The app still has the old one.
#[laravel::test]
async fn a_setup_without_its_restart_fails_and_the_next_one_restarts(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for (step, lost, says) in [
        ("site.restart", false, "did not restart to use it"),
        ("site.restart", true, "did not answer while the app restarted"),
        ("site.env", false, "shared/.env"),
    ] {
        let runner = FakeRemote::new().install(&app);
        let login = database_server(&runner);
        let shop = Box::pin(closed_shop(&app, &login)).await?;
        // The last change of a person was applied, and that says nothing about the new address.
        let mut site = Site::find_or_fail(shop.site.id).await?;
        update!(site {
            environment_id: laravel::str::uuid(),
            environment_restart: true
        })
        .await?;
        private_network(&shop, true).await?;
        if lost {
            login.lock().unwrap().lost = vec![step];
        } else {
            login.lock().unwrap().failing = vec![step];
        }
        let (failed, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
        let reason = failed.setup_error.clone().unwrap_or_default();
        assert_eq!(failed.setup_status, SetupStatus::Failed, "{step} {lost}");
        assert!(reason.contains(says), "{step} {lost}: {reason}");
        assert_eq!(restarts(&keys), usize::from(step == "site.restart"));
        assert!(login.lock().unwrap().password.is_some(), "a live app keeps its login");
        assert_eq!(failed.environment_status(), Some("saved"), "{step} {lost}");

        // A restart without an answer keeps its turn for eight minutes.
        app.travel(9.minutes());
        login.lock().unwrap().failing.clear();
        login.lock().unwrap().lost.clear();
        let (site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
        assert_eq!(
            site.setup_status,
            SetupStatus::Ok,
            "{step} {lost}: {:?}",
            site.setup_error
        );
        assert_eq!(restarts(&keys), 1, "{step} {lost}: {keys:?}");
        assert!(can_sign_in(&login), "{step} {lost}");
        assert!(site.environment_changes.is_empty(), "{step} {lost}");
        site.delete().await?;
    }
    Ok(())
}

/// A removal deleted the database on the app's own server and then stopped. The next one has another password.
#[laravel::test]
async fn a_new_database_on_the_own_server_reaches_the_app_too(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    removal_agent(&runner);
    let (owner, team) = support::owner().await?;
    let host = ready_server(&team, ServerRole::AppDatabase).await?;
    let site = shop(&app, &owner, &host, None).await?;
    let shop = Shop { owner, host, site };
    let mut site = shop.set_up(&app).await?;
    Live::Known.save(&mut site).await?;
    let (site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
    assert_eq!(restarts(&keys), 0, "{keys:?}");
    site.databases().delete().await?;
    let (site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    assert_eq!(restarts(&keys), 1, "{keys:?}");
    assert_eq!(keys.last().unwrap(), "site.restart");
    Ok(())
}

/// Laravel PHP does not read `.env` while its configuration is cached.
#[laravel::test]
async fn a_php_app_caches_its_configuration_before_the_restart(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let login = database_server(&runner);
    runner.on_key("php.status", versions(&["8.4"], None));
    let shop = Box::pin(closed_shop(&app, &login)).await?;
    let mut site = Site::find_or_fail(shop.site.id).await?;
    update!(site {
        runtime: Runtime::Php,
        php_version: "8.4",
        binary_name: PHP_PROGRAM,
    })
    .await?;
    private_network(&shop, true).await?;
    let (site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    assert!(can_sign_in(&login));
    assert_eq!(restarts(&keys), 1, "{keys:?}");
    let sent = runner.history();
    let restart = sent.iter().rfind(|command| command.key == "site.restart").unwrap();
    let at = |text: &str| restart.script.find(text);
    assert!(
        at("optimize").is_some() && at("optimize") < at("restart environment"),
        "{}",
        restart.script
    );
    Ok(())
}

/// An agent before 0.10.0 does not know the restart.
#[laravel::test]
async fn an_older_agent_is_named_and_the_address_still_waits(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let login = database_server(&FakeRemote::new().install(&app));
    let shop = Box::pin(closed_shop(&app, &login)).await?;
    other_password(&shop).await?;
    let runner = FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.9.0 protocol 1 configured"),
    );
    let login = database_server(&runner);
    let mut web = Server::find_or_fail(shop.site.server_id).await?;
    update!(web {
        agent_version: Some("0.9.0")
    })
    .await?;
    let (failed, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
    let reason = failed.setup_error.clone().unwrap_or_default();
    assert_eq!(failed.setup_status, SetupStatus::Failed);
    assert!(reason.contains("0.10.0"), "{reason}");
    assert_eq!(restarts(&keys), 0, "{keys:?}");
    assert!(!failed.environment_changes.is_empty());
    assert!(login.lock().unwrap().password.is_some());
    Ok(())
}

async fn save(app: &Application, shop: &Shop, key: &str, value: &str, restart: bool) -> laravel::Result<Site> {
    app.post(format!("/sites/{}/environment", shop.site.public_id))
        .signed_in_as(&shop.owner)
        .json(json!({"key": key, "value": value, "restart": restart}))
        .await
        .assert_redirect();
    Box::pin(app.job(support::environment_job(&shop.site).await?).into_future())
        .await
        .assert_succeeded();
    Site::find_or_fail(shop.site.id).await
}

/// A live app whose login is sure, beside its database or on another server.
async fn settled_shop(app: &Application, local: bool) -> laravel::Result<Shop> {
    let shop = if local {
        let (owner, team) = support::owner().await?;
        let host = ready_server(&team, ServerRole::AppDatabase).await?;
        let site = shop(app, &owner, &host, None).await?;
        let shop = Shop { owner, host, site };
        Live::Known.save(&mut shop.set_up(app).await?).await?;
        shop
    } else {
        Box::pin(live_shop(app, true, Live::Known)).await?
    };
    let mut site = Site::find_or_fail(shop.site.id).await?;
    update!(site {
        database_login_unsure: false
    })
    .await?;
    Ok(shop)
}

/// `site.apply` can restart Rust and Go units. A saved key alone never asks for an additional restart.
#[laravel::test(app = support::single_health_attempt)]
async fn a_saved_key_alone_requests_no_additional_restart(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for (php, local) in [(false, false), (true, false), (false, true), (true, true)] {
        let runner = FakeRemote::new().install(&app);
        let _login = database_server(&runner);
        runner.on_key("php.status", versions(&["8.4"], None));
        let shop = Box::pin(settled_shop(&app, local)).await?;
        if php {
            let mut site = Site::find_or_fail(shop.site.id).await?;
            update!(site {
                runtime: Runtime::Php,
                php_version: "8.4",
                binary_name: PHP_PROGRAM,
            })
            .await?;
        }
        Box::pin(save(&app, &shop, "DB_SSLMODE", "require", false)).await?;
        let (site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
        assert!(keys.iter().any(|key| key == "site.apply"), "{keys:?}");
        assert_eq!(restarts(&keys), 0, "{php} {local}: {keys:?}");
        assert_eq!(site.environment_changes.0, ["DB_SSLMODE"], "{php} {local}");
        assert_eq!(site.environment_status(), Some("saved"), "{php} {local}");
        site.delete().await?;
    }
    Ok(())
}

/// The login is made again and has the address from before, so the key of the person is no reason either.
#[laravel::test(app = support::single_health_attempt)]
async fn a_login_made_again_at_the_same_address_leaves_the_key_waiting(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let login = database_server(&runner);
    let shop = Box::pin(settled_shop(&app, false)).await?;
    let mut site = Box::pin(save(&app, &shop, "DB_SSLMODE", "require", false)).await?;
    update!(site {
        database_login_unsure: true
    })
    .await?;
    login.lock().unwrap().password = None;
    let (site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    assert!(can_sign_in(&login));
    assert_eq!(restarts(&keys), 0, "{keys:?}");
    assert_eq!(site.environment_changes.0, ["DB_SSLMODE"]);
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn a_change_that_failed_is_not_tried_by_each_setup(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new()
        .with_health(sokmo_engine::FakeHealthChecker::always(500))
        .install(&app);
    let _login = database_server(&runner);
    let shop = Box::pin(settled_shop(&app, false)).await?;
    let failed = Box::pin(save(&app, &shop, "DB_SSLMODE", "require", true)).await?;
    assert_eq!(failed.environment_status(), Some("failed"));
    for _ in 0..2 {
        let (site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
        assert_eq!(restarts(&keys), 0, "{keys:?}");
        assert_eq!(site.environment_status(), Some("failed"));
    }

    // A new address needs its restart, and the failed change is still for the person to end.
    other_password(&shop).await?;
    let mut site = Site::find_or_fail(shop.site.id).await?;
    update!(site {
        database_login_unsure: true
    })
    .await?;
    let (site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
    assert_eq!(restarts(&keys), 1, "{keys:?}");
    assert_eq!(site.environment_status(), Some("failed"));
    assert!(site.environment_changes.iter().any(|key| key == "DB_SSLMODE"));
    assert!(
        site.environment_restart,
        "its retry restarts the app, as the person asked"
    );
    let (_, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
    assert_eq!(restarts(&keys), 0, "{keys:?}");
    Ok(())
}

/// The app did not work with another database and has its own again. The new address of that one is no part of the
/// failed change, so the person can go on with other keys.
#[laravel::test(app = support::single_health_attempt)]
async fn a_new_address_does_not_join_a_failed_change_of_the_database(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new()
        .with_health(sokmo_engine::FakeHealthChecker::always(500))
        .install(&app);
    let login = database_server(&runner);
    let shop = Box::pin(settled_shop(&app, false)).await?;
    let elsewhere = "postgres://shop:other@db.example.com:5432/shop";
    let mut site = Box::pin(save(&app, &shop, "DATABASE_URL", elsewhere, false)).await?;
    assert_eq!(site.environment_status(), Some("failed"));
    update!(site {
        database_login_unsure: true
    })
    .await?;
    login.lock().unwrap().password = None;
    other_password(&shop).await?;
    let (site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    assert_eq!(restarts(&keys), 1, "{keys:?}");
    let site = Box::pin(save(&app, &shop, "REGION", "west", false)).await?;
    assert_eq!(site.environment_changes.0, ["REGION"]);
    assert!(can_sign_in(&login));
    Ok(())
}

/// The old login is still to close, and that is nothing that the app has to start with.
#[laravel::test(app = support::single_health_attempt)]
async fn an_app_that_left_its_database_needs_no_additional_restart(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let login = database_server(&runner);
    let shop = Box::pin(settled_shop(&app, false)).await?;
    login.lock().unwrap().lost = vec!["database.revoke"];
    let elsewhere = "postgres://shop:other@db.example.com:5432/shop";
    let left = Box::pin(save(&app, &shop, "DATABASE_URL", elsewhere, false)).await?;
    assert!(left.database_login_open);
    login.lock().unwrap().lost.clear();
    for _ in 0..2 {
        let (site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
        assert_eq!(restarts(&keys), 0, "{keys:?}");
    }
    Ok(())
}

/// The keys of the person and of the setup wait together while the restart does not work.
#[laravel::test(app = support::single_health_attempt)]
async fn a_new_address_keeps_the_keys_that_waited_before(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let login = database_server(&runner);
    let shop = Box::pin(settled_shop(&app, false)).await?;
    let mut site = Box::pin(save(&app, &shop, "REGION", "west", false)).await?;
    update!(site {
        database_login_unsure: true
    })
    .await?;
    other_password(&shop).await?;
    login.lock().unwrap().failing = vec!["site.restart"];
    let (failed, _) = Box::pin(sent(&app, &shop, &runner)).await?;
    assert_eq!(failed.setup_status, SetupStatus::Failed);
    assert_eq!(failed.environment_changes.0, ["REGION", "DATABASE_URL"]);
    // Refuse the intermediate state that a stopped worker could otherwise leave behind.
    laravel::db::default_connection()?
        .query(
            "ALTER TABLE sites ADD CONSTRAINT clear_saved_keys_together
             CHECK (database_address_new OR environment_changes = '[]'::jsonb)",
        )
        .statement()
        .await?;
    login.lock().unwrap().failing.clear();
    let (site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
    assert_eq!(restarts(&keys), 1, "{keys:?}");
    assert!(site.environment_changes.is_empty(), "the app started with both");
    Ok(())
}

/// The address waited for a deploy, and then the server named the release after all. A restart by a person is enough.
#[laravel::test(app = support::single_health_attempt)]
async fn a_restart_by_a_person_brings_the_new_address_too(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let login = database_server(&runner);
    let shop = Box::pin(live_shop(&app, false, Live::Lost)).await?;
    login.lock().unwrap().password = None;
    private_network(&shop, true).await?;
    let (mut site, _) = Box::pin(sent(&app, &shop, &runner)).await?;
    assert!(site.database_address_new);
    Live::Known.save(&mut site).await?;
    update!(site {
        database_login_unsure: false
    })
    .await?;
    let site = Box::pin(save(&app, &shop, "REGION", "east", false)).await?;
    assert!(site.database_address_new, "the app did not start with it yet");
    let site = Box::pin(save(&app, &shop, "REGION", "west", true)).await?;
    assert_eq!(
        site.environment_status(),
        Some("applied"),
        "{:?}",
        site.environment_error
    );
    let (_, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
    assert_eq!(restarts(&keys), 0, "{keys:?}");
    Ok(())
}

/// The setup outlasted its turn, and somebody else restarts the app now.
#[laravel::test]
async fn the_restart_waits_for_a_turn_that_somebody_else_took(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let login = database_server(&FakeRemote::new().install(&app));
    let shop = Box::pin(closed_shop(&app, &login)).await?;
    private_network(&shop, true).await?;
    let mut remote = FakeRemote::new();
    let _login = database_server(&remote.runner);
    let pause = remote.pause("site.env");
    let runner = remote.install(&app);
    let turn = laravel::cache::lock(&format!("site:restart:{}", shop.site.id), 8.minutes())?;
    let mut setup = Box::pin(shop.set_up(&app));
    tokio::select! {
        _ = &mut setup => panic!("the setup wrote nothing"),
        () = pause.started.notified() => {}
    }
    app.travel(481.seconds());
    assert!(turn.acquire().await?, "the setup took more than eight minutes");
    pause.resume.notify_one();
    tokio::select! {
        _ = &mut setup => panic!("the setup did not wait: {:?}", runner.keys()),
        () = tokio::time::sleep(std::time::Duration::from_secs(2)) => {}
    }
    assert_eq!(restarts(&runner.keys()), 0);
    turn.release().await?;
    assert_eq!(setup.await?.setup_status, SetupStatus::Ok);
    assert_eq!(restarts(&runner.keys()), 1);
    Ok(())
}

/// A server that Sokmo reaches as root, without its agent.
#[laravel::test]
async fn an_app_on_a_server_without_the_agent_restarts_too(app: Application) -> laravel::Result<()> {
    let runner = FakeRemote::new().install(&app);
    let (owner, _) = support::owner().await?;
    let site = Site::factory().create().await?;
    let host = Server::find_or_fail(site.server_id).await?;
    let shop = Shop { owner, host, site };
    let (mut site, _) = Box::pin(sent(&app, &shop, &runner)).await?;
    Live::Known.save(&mut site).await?;
    let (site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
    assert_eq!(restarts(&keys), 0, "{keys:?}");
    site.databases().delete().await?;
    let (site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    assert_eq!(keys.last().map(String::as_str), Some("site.restart"), "{keys:?}");
    assert_eq!(restarts(&keys), 1);
    Ok(())
}

/// A deploy or rollback uses the old file when setup stopped before writing the new one.
#[laravel::test]
async fn a_working_release_does_not_clear_an_unwritten_address(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for rollback in [false, true] {
        let (owner, team) = support::owner().await?;
        let (site, mut releases) = support::site_with_releases(&team, 2).await?;
        let host = Server::find_or_fail(site.server_id).await?;
        let shop = Shop { owner, host, site };
        let runner = FakeRemote::new().install(&app);
        runner.on_key("site.directories", FakeResponse::exit(1));
        let (failed, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
        assert_eq!(failed.setup_status, SetupStatus::Failed, "{keys:?}");
        assert!(failed.database_address_new);
        assert!(!keys.iter().any(|key| key == "site.env"));

        let runner = FakeRemote::new().install(&app);
        support::switch_from(&runner, &releases[1].sha);
        let actor = Actor::User(&shop.owner);
        let deployment = if rollback {
            support::deployed(&failed, &releases[0], DeploymentStatus::Succeeded).await?;
            deployments::rollback(&failed, &releases[0], actor).await?
        } else {
            support::github_app(&team).await?;
            support::built_by_run(&mut releases[0], 555).await?;
            let http = Arc::new(sokmo_github::FakeHttpClient::new());
            support::github_answers_for_deploy(&http, &releases[0].sha);
            app.swap(app::services::github::GitHub::fake(http));
            deployments::deploy(&failed, &releases[0], Trigger::Manual, actor).await?
        };
        let id = deployment.id;
        app.job(app::jobs::RunDeployment { deployment })
            .await
            .assert_succeeded();
        assert_eq!(Deployment::find_or_fail(id).await?.status, DeploymentStatus::Succeeded);
        let site = Site::find_or_fail(failed.id).await?;
        assert!(site.database_address_new);
        assert_eq!(site.environment_changes.0, ["DATABASE_URL"]);

        let (site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
        let address = failed
            .environment
            .as_deref()
            .unwrap()
            .lines()
            .find(|line| line.starts_with("DATABASE_URL="))
            .unwrap();
        let sent = runner.history();
        let write = sent.iter().rfind(|command| command.key == "site.env").unwrap();
        assert!(stdin(write).lines().any(|line| line == address));
        assert_eq!(keys.last().map(String::as_str), Some("site.restart"), "{keys:?}");
        assert!(!site.database_address_new);
        assert!(site.environment_changes.is_empty());
    }
    Ok(())
}

/// Setup wrote the address before the deploy. Only a release that works clears it.
#[laravel::test]
async fn only_a_deploy_that_works_brings_the_new_address(app: Application) -> laravel::Result<()> {
    for works in [true, false] {
        let (mut site, releases, deployment, _http) = support::queued_deploy(&app).await?;
        let _queue = laravel::queue::fake();
        update!(site {
            environment_id: laravel::str::uuid(),
            environment_changes: vec!["DATABASE_URL".to_owned()],
            database_address_new: true,
        })
        .await?;
        let remote = FakeRemote::new();
        let health = sokmo_engine::FakeHealthChecker::always(if works { 200 } else { 500 });
        let runner = remote.with_health(health).install(&app);
        support::switch_from(&runner, &releases[0].sha);
        app.job(app::jobs::RunDeployment { deployment })
            .await
            .assert_succeeded();
        let site = Site::find_or_fail(site.id).await?;
        assert_eq!(site.database_address_new, !works);
        assert_eq!(site.environment_changes.is_empty(), works);
        site.delete().await?;
    }
    Ok(())
}

/// The worker died in the setup that moves the address. Whatever it did by then, the next one brings it to the app.
#[laravel::test]
async fn a_setup_after_one_that_was_cut_off_restarts_the_app(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for step in ["database.grant", "site.directories", "site.env", "site.restart"] {
        let login = database_server(&FakeRemote::new().install(&app));
        let shop = Box::pin(closed_shop(&app, &login)).await?;
        private_network(&shop, true).await?;
        let mut remote = FakeRemote::new();
        let login = database_server(&remote.runner);
        let pause = remote.pause(step);
        remote.install(&app);
        tokio::select! {
            site = shop.set_up(&app) => panic!("{step}: no pause {:?}", site?.setup_error),
            () = pause.started.notified() => {}
        }
        let made = login.lock().unwrap().password.clone();
        app.travel((recovery::SETUP_LOST_AFTER_MINUTES + 1).minutes());
        assert_eq!(recovery::recover_lost_runs().await?.setups, 1, "{step}");

        let runner = FakeRemote::new().install(&app);
        let login = database_server(&runner);
        login.lock().unwrap().password = made;
        login.lock().unwrap().address = PRIVATE.to_owned();
        let (site, keys) = Box::pin(sent(&app, &shop, &runner)).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{step}: {:?}", site.setup_error);
        assert!(can_sign_in(&login), "{step}");
        assert_eq!(restarts(&keys), 1, "{step}: {keys:?}");
        assert!(!site.database_address_new, "{step}");
        site.delete().await?;
    }
    Ok(())
}
