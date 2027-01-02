//! The app left its own database, nobody knows whether the login there is closed, and then the app comes back.

use super::*;
use app::models::LoginProblem;
use sokmo_engine::database::DatabaseKind;

const ELSEWHERE: &str = "postgres://shop:other@db.example.com:5432/shop";
const THIRD: &str = "postgres://shop:third@db3.example.com:5432/shop";
const TRIED: &str = "Sokmo tried to close the login";

/// A live app in its own database, at the public or the private address.
async fn at_home(app: &Application, private: bool) -> laravel::Result<Shop> {
    let shop = Box::pin(live_shop(app, private, Live::Known)).await?;
    let mut site = Site::find_or_fail(shop.site.id).await?;
    update!(site {
        database_login_unsure: false
    })
    .await?;
    Ok(shop)
}

fn address(site: &Site) -> String {
    let environment = site.environment.as_deref().unwrap();
    let line = environment.lines().find_map(|line| line.strip_prefix("DATABASE_URL="));
    line.unwrap().trim_matches('"').to_owned()
}

async fn save(app: &Application, shop: &Shop, key: &str, value: &str) -> laravel::Result<Site> {
    app.post(format!("/sites/{}/environment", shop.site.public_id))
        .signed_in_as(&shop.owner)
        .json(json!({"key": key, "value": value}))
        .await
        .assert_redirect();
    work(app, shop).await
}

/// The change is not taken at all, and the answer says why.
async fn refused(app: &Application, shop: &Shop, url: &str, reason: &str) {
    app.post(format!("/sites/{}/environment", shop.site.public_id))
        .signed_in_as(&shop.owner)
        .json(json!({"key": "DATABASE_URL", "value": url}))
        .await
        .assert_invalid_messages(&[("key", reason)]);
}

async fn retry(app: &Application, shop: &Shop) -> laravel::Result<Site> {
    app.post(format!("/sites/{}/environment/apply", shop.site.public_id))
        .signed_in_as(&shop.owner)
        .await
        .assert_redirect();
    work(app, shop).await
}

async fn work(app: &Application, shop: &Shop) -> laravel::Result<Site> {
    Box::pin(app.job(support::environment_job(&shop.site).await?).into_future())
        .await
        .assert_succeeded();
    Site::find_or_fail(shop.site.id).await
}

/// The server closes the login, and its answer is lost.
async fn leave(app: &Application, shop: &Shop, login: &Shared) -> laravel::Result<()> {
    login.lock().unwrap().lost = vec!["database.revoke"];
    let left = save(app, shop, "DATABASE_URL", ELSEWHERE).await?;
    assert_eq!(left.environment_status(), Some("failed"));
    assert!(login.lock().unwrap().password.is_none());
    assert!(login.lock().unwrap().delivered.contains(ELSEWHERE));
    login.lock().unwrap().lost.clear();
    Ok(())
}

fn grants(runner: &FakeRunner) -> usize {
    runner.keys().iter().filter(|key| *key == "database.grant").count()
}

#[laravel::test(app = support::single_health_attempt)]
async fn a_login_is_opened_again_before_the_app_gets_its_address_back(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for private in [false, true] {
        let runner = FakeRemote::new().install(&app);
        let login = database_server(&runner);
        let shop = Box::pin(at_home(&app, private)).await?;
        let own = address(&Site::find_or_fail(shop.site.id).await?);
        Box::pin(leave(&app, &shop, &login)).await?;

        let before = runner.keys().len();
        let mut away = Site::find_or_fail(shop.site.id).await?;
        let version = away.ssh_keys_synced_version + 1;
        update!(away {
            ssh_keys_version: version
        })
        .await?;
        let site = Box::pin(save(&app, &shop, "DATABASE_URL", &own)).await?;
        assert!(can_sign_in(&login), "{private}: {:?}", site.environment_error);
        assert!(
            site.ssh_keys_version > version,
            "{private}: the tunnel leads there again"
        );
        assert_eq!(site.environment_status(), Some("applied"), "{private}");
        let keys = runner.keys().split_off(before);
        let at = |key: &str| keys.iter().position(|sent| sent == key);
        assert!(at("database.grant") < at("site.env"), "{private}: {keys:?}");
        assert!(at("site.env") < at("site.restart"), "{private}: {keys:?}");
        assert!(!keys.contains(&"database.revoke".to_owned()), "{private}: {keys:?}");
        let sent = runner.history();
        let grant = sent.iter().rfind(|command| command.key == "database.grant").unwrap();
        let grant: Value = serde_json::from_str(&stdin(grant)).unwrap();
        assert_eq!(grant["public"], !private, "it opens the way that the app takes");
        assert!(site.pending_database_url.is_none() && !site.database_login_open);
        assert_eq!(address(&site), own);
        assert!(
            app::actions::databases::tunnel_address(&site).await?.is_some(),
            "{private}"
        );

        // It is sure now, so the same address asks for nothing more.
        let asked = grants(&runner);
        let more = format!("{own}{}application_name=till", if private { '?' } else { '&' });
        Box::pin(save(&app, &shop, "DATABASE_URL", &more)).await?;
        assert_eq!(grants(&runner), asked, "{private}");
        site.delete().await?;
    }
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn the_app_keeps_the_address_that_works_until_the_login_is_open(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for lost in [false, true] {
        let runner = FakeRemote::new().install(&app);
        let login = database_server(&runner);
        let shop = Box::pin(at_home(&app, false)).await?;
        let own = address(&Site::find_or_fail(shop.site.id).await?);
        Box::pin(leave(&app, &shop, &login)).await?;

        if lost {
            login.lock().unwrap().lost = vec!["database.grant"];
        } else {
            login.lock().unwrap().failing = vec!["database.grant"];
        }
        let restarts = || runner.keys().iter().filter(|key| *key == "site.restart").count();
        let before = restarts();
        let waits = Box::pin(save(&app, &shop, "DATABASE_URL", &own)).await?;
        let reason = waits.environment_error.clone().unwrap_or_default();
        assert!(
            reason.contains(TRIED) && reason.contains(&shop.host.name),
            "{lost}: {reason}"
        );
        assert_eq!(restarts(), before, "{lost}");
        assert!(login.lock().unwrap().delivered.contains(ELSEWHERE), "{lost}");
        assert_eq!(address(&waits), ELSEWHERE, "{lost}");

        login.lock().unwrap().lost.clear();
        login.lock().unwrap().failing.clear();
        let site = Box::pin(retry(&app, &shop)).await?;
        assert_eq!(
            site.environment_status(),
            Some("applied"),
            "{:?}",
            site.environment_error
        );
        assert!(can_sign_in(&login), "{lost}");
        site.delete().await?;
    }
    Ok(())
}

/// The app has the other database again, so the login that Sokmo opened for it ends too.
#[laravel::test(app = support::single_health_attempt)]
async fn a_login_that_did_not_help_is_closed_again(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for refuses in [false, true] {
        let login = database_server(&FakeRemote::new().install(&app));
        let shop = Box::pin(at_home(&app, false)).await?;
        let own = address(&Site::find_or_fail(shop.site.id).await?);
        Box::pin(leave(&app, &shop, &login)).await?;

        let runner = FakeRemote::new()
            .with_health(sokmo_engine::FakeHealthChecker::always(500))
            .install(&app);
        let login = database_server(&runner);
        if refuses {
            login.lock().unwrap().failing = vec!["database.revoke"];
        }
        let failed = Box::pin(save(&app, &shop, "DATABASE_URL", &own)).await?;
        assert_eq!(failed.environment_status(), Some("failed"), "{refuses}");
        assert_eq!(grants(&runner), 1, "{refuses}");
        assert_eq!(login.lock().unwrap().password.is_some(), refuses);
        assert!(login.lock().unwrap().delivered.contains(ELSEWHERE), "{refuses}");
        assert!(
            !runner.keys().contains(&"db.copies".to_owned()),
            "no person has a login there"
        );

        // The next change closes it for good.
        let runner = FakeRemote::new().install(&app);
        let login = database_server(&runner);
        login.lock().unwrap().password = Some("still open".to_owned());
        let site = Box::pin(save(&app, &shop, "REGION", "west")).await?;
        assert_eq!(site.environment_status(), Some("applied"), "{refuses}");
        assert!(login.lock().unwrap().password.is_none(), "{refuses}");
        assert_eq!(site.database_server_id, None, "{refuses}");
        site.delete().await?;
    }
    Ok(())
}

/// PHP keeps its settings until it restarts, so with the old address only in `.env` it may still use the own database.
#[laravel::test(app = support::single_health_attempt)]
async fn a_login_stays_open_while_the_app_may_still_use_it(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for (exit, reason) in [
        (1, "did not restart with it"),
        (255, "did not answer while the app restarted"),
    ] {
        let login = database_server(&FakeRemote::new().install(&app));
        let shop = Box::pin(at_home(&app, false)).await?;
        let own = address(&Site::find_or_fail(shop.site.id).await?);
        Box::pin(leave(&app, &shop, &login)).await?;

        let runner = FakeRemote::new()
            .with_health(sokmo_engine::FakeHealthChecker::always(500))
            .install(&app);
        // The first restart brings the own address, and the second one the other address again.
        let restarts = Mutex::new(0);
        runner.on(
            move |command| {
                let mut restarts = restarts.lock().unwrap();
                *restarts += i32::from(command.key == "site.restart");
                command.key == "site.restart" && *restarts == 2
            },
            FakeResponse::exit(exit).stderr("no"),
        );
        let login = database_server(&runner);
        let failed = Box::pin(save(&app, &shop, "DATABASE_URL", &own)).await?;
        let said = failed.environment_error.unwrap_or_default();
        assert!(
            said.contains(reason) && said.contains("save it again"),
            "{exit}: {said}"
        );
        assert!(login.lock().unwrap().delivered.contains(ELSEWHERE), "{exit}");
        assert!(login.lock().unwrap().password.is_some(), "{exit}");

        // What the answer says to do, and the change after it closes the login.
        app.travel(9.minutes());
        let login = database_server(&FakeRemote::new().install(&app));
        login.lock().unwrap().password = Some("still open".to_owned());
        Box::pin(save(&app, &shop, "DATABASE_URL", ELSEWHERE)).await?;
        let site = Box::pin(save(&app, &shop, "REGION", "west")).await?;
        assert_eq!(site.environment_status(), Some("applied"), "{exit}");
        assert!(login.lock().unwrap().password.is_none(), "{exit}");
        site.delete().await?;
    }
    Ok(())
}

/// `.env` stayed as it was, so the app never had the address that the login is for.
#[laravel::test(app = support::single_health_attempt)]
async fn a_way_back_that_wrote_nothing_closes_the_login_again(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let login = database_server(&runner);
    let shop = Box::pin(at_home(&app, false)).await?;
    let own = address(&Site::find_or_fail(shop.site.id).await?);
    Box::pin(leave(&app, &shop, &login)).await?;
    let asked = grants(&runner);
    login.lock().unwrap().failing = vec!["site.app_key"];
    let failed = Box::pin(save(&app, &shop, "DATABASE_URL", &own)).await?;
    assert_eq!(failed.environment_status(), Some("failed"));
    assert_eq!(grants(&runner), asked + 1);
    assert!(login.lock().unwrap().password.is_none());
    assert!(login.lock().unwrap().delivered.contains(ELSEWHERE));
    Ok(())
}

/// While nobody knows how a change ended, every write to `.env` brings its address. The own one would be there before
/// its login is.
#[laravel::test(app = support::single_health_attempt)]
async fn a_change_that_was_cut_off_ends_before_the_way_back(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let login = database_server(&runner);
    let shop = Box::pin(at_home(&app, false)).await?;
    let own = address(&Site::find_or_fail(shop.site.id).await?);
    Box::pin(leave(&app, &shop, &login)).await?;
    login.lock().unwrap().lost = vec!["site.restart"];
    let third = Box::pin(save(&app, &shop, "DATABASE_URL", THIRD)).await?;
    assert!(third.database_switch_open);
    login.lock().unwrap().lost.clear();
    app.travel(9.minutes());

    refused(&app, &shop, &own, "was cut off").await;
    let mut site = shop.set_up(&app).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    assert!(login.lock().unwrap().delivered.contains(THIRD));
    // A deploy writes the same.
    let remote = FakeRemote::new();
    let web = Server::find_or_fail(site.server_id).await?;
    let connection = app::services::remote::Remote::connect(&remote, &web).await?;
    app::actions::environments::push(&connection, &mut site).await?;
    let sent = remote.runner.history();
    assert!(sent.iter().any(|command| stdin(command).contains(THIRD)));
    assert!(!sent.iter().any(|command| stdin(command).contains(&own)));

    // What the answer says to do.
    let site = Box::pin(save(&app, &shop, "DATABASE_URL", ELSEWHERE)).await?;
    assert_eq!(
        site.environment_status(),
        Some("applied"),
        "{:?}",
        site.environment_error
    );
    let site = Site::find_or_fail(site.id).await?;
    assert!(!site.database_switch_open);
    Ok(())
}

/// The way back itself was cut off. The same address is no other change, and its login is open.
#[laravel::test(app = support::single_health_attempt)]
async fn a_way_back_that_was_cut_off_can_be_saved_again(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let login = database_server(&runner);
    let shop = Box::pin(at_home(&app, false)).await?;
    let own = address(&Site::find_or_fail(shop.site.id).await?);
    Box::pin(leave(&app, &shop, &login)).await?;
    login.lock().unwrap().lost = vec!["site.restart"];
    let cut = Box::pin(save(&app, &shop, "DATABASE_URL", &own)).await?;
    assert!(cut.database_switch_open);
    assert!(can_sign_in(&login), "the app may use it, so nothing closes it");
    login.lock().unwrap().lost.clear();
    app.travel(9.minutes());
    let site = Box::pin(save(&app, &shop, "DATABASE_URL", &own)).await?;
    assert_eq!(
        site.environment_status(),
        Some("applied"),
        "{:?}",
        site.environment_error
    );
    assert!(can_sign_in(&login));
    Ok(())
}

/// Sokmo replaces a password that somebody else knew. The one from before must not open the login again.
#[laravel::test(app = support::single_health_attempt)]
async fn an_older_password_does_not_come_back(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let login = database_server(&runner);
    let shop = Box::pin(at_home(&app, false)).await?;
    let own = address(&Site::find_or_fail(shop.site.id).await?);
    let now = login.lock().unwrap().password.clone().unwrap();
    Box::pin(leave(&app, &shop, &login)).await?;
    let asked = grants(&runner);
    let old = own.replace(&now, "OldOldOldOldOldOldOldOldOldOld12");
    refused(&app, &shop, &old, "the last password").await;
    assert_eq!(grants(&runner), asked);
    let site = Box::pin(save(&app, &shop, "DATABASE_URL", &own)).await?;
    assert_eq!(
        site.environment_status(),
        Some("applied"),
        "{:?}",
        site.environment_error
    );
    assert_eq!(login.lock().unwrap().password.as_deref(), Some(now.as_str()));
    Ok(())
}

/// Laravel PHP reads the authority of MySQL from a line beside the address, and that went when the app left.
#[laravel::test(app = support::single_health_attempt)]
async fn a_php_app_gets_the_authority_of_mysql_back(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let login = database_server(&runner);
    runner.on_key("php.status", versions(&["8.4"], None));
    let shop = Box::pin(at_home(&app, false)).await?;
    let mut site = Site::find_or_fail(shop.site.id).await?;
    let password = login.lock().unwrap().password.clone().unwrap();
    let name = site.database_name();
    let file = format!(
        "{}/shared/{}",
        site.base_dir(),
        sokmo_engine::agent::database_ca_file(DatabaseKind::Mysql)
    );
    let own = format!(
        "mysql://{name}:{password}@{}:3306/{name}?ssl-mode=verify_identity&ssl-ca={file}",
        shop.host.ip_address
    );
    let line = format!("MYSQL_ATTR_SSL_CA={file}\n");
    let key = "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    update!(site {
        runtime: Runtime::Php,
        php_version: "8.4",
        binary_name: PHP_PROGRAM,
        database_kind: "mysql",
        environment: format!("APP_KEY={key}\nDATABASE_URL=\"{own}\"\nDB_URL=\"${{DATABASE_URL}}\"\n{line}"),
        environment_config_keys: vec!["MYSQL_ATTR_SSL_CA".to_owned()],
    })
    .await?;
    login.lock().unwrap().lost = vec!["database.revoke"];
    let other = "mysql://shop:other@db.example.com:3306/shop?ssl-ca=/etc/ssl/other.pem";
    Box::pin(save(&app, &shop, "DATABASE_URL", other)).await?;
    assert!(login.lock().unwrap().delivered.contains(other));
    assert!(!login.lock().unwrap().delivered.contains("MYSQL_ATTR_SSL_CA"));

    // A deploy writes the address of a way back that was cut off, and the app needs the line for it.
    login.lock().unwrap().lost = vec!["site.restart"];
    assert!(
        Box::pin(save(&app, &shop, "DATABASE_URL", &own))
            .await?
            .database_switch_open
    );
    login.lock().unwrap().lost.clear();
    app.travel(9.minutes());
    let remote = FakeRemote::new();
    let web = Server::find_or_fail(shop.site.server_id).await?;
    let connection = app::services::remote::Remote::connect(&remote, &web).await?;
    let mut site = Site::find_or_fail(shop.site.id).await?;
    app::actions::environments::push(&connection, &mut site).await?;
    let sent = remote.runner.history();
    let written = stdin(sent.iter().find(|command| command.key == "site.env").unwrap());
    assert!(written.contains(&own) && written.contains(&line), "{written}");

    let back = Box::pin(save(&app, &shop, "DATABASE_URL", &own)).await?;
    assert_eq!(
        back.environment_status(),
        Some("applied"),
        "{:?}",
        back.environment_error
    );
    let delivered = login.lock().unwrap().delivered.clone();
    assert!(delivered.contains(&own) && delivered.contains(&line), "{delivered}");
    assert!(back.environment.as_deref().unwrap().contains(&line));
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn a_database_that_has_to_restart_first_is_named(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let login = database_server(&FakeRemote::new().install(&app));
    let shop = Box::pin(at_home(&app, false)).await?;
    let own = address(&Site::find_or_fail(shop.site.id).await?);
    Box::pin(leave(&app, &shop, &login)).await?;
    let runner = FakeRemote::new().install(&app);
    runner.on_key(
        "database.grant",
        FakeResponse::exit(1).stderr("Error: Restart PostgreSQL to use it"),
    );
    database_server(&runner);
    let waits = Box::pin(save(&app, &shop, "DATABASE_URL", &own)).await?;
    let reason = format!(
        "Restart PostgreSQL on {} to bind its public address, then retry.",
        shop.host.name
    );
    assert_eq!(waits.environment_error.as_deref(), Some(reason.as_str()));
    assert!(Server::find_or_fail(shop.host.id).await?.postgres_restart_pending);
    assert!(!runner.keys().contains(&"site.env".to_owned()));

    let login = database_server(&FakeRemote::new().install(&app));
    let site = Box::pin(retry(&app, &shop)).await?;
    assert_eq!(
        site.environment_status(),
        Some("applied"),
        "{:?}",
        site.environment_error
    );
    assert!(can_sign_in(&login));
    Ok(())
}

/// The helper of the server changes just now, so nothing may be asked of it.
#[laravel::test(app = support::single_health_attempt)]
async fn a_database_server_that_is_not_ready_is_not_asked(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let login = database_server(&runner);
    let mut shop = Box::pin(at_home(&app, false)).await?;
    let own = address(&Site::find_or_fail(shop.site.id).await?);
    Box::pin(leave(&app, &shop, &login)).await?;
    let asked = grants(&runner);
    update!(shop.host { switching_agent: true }).await?;
    let waits = Box::pin(save(&app, &shop, "DATABASE_URL", &own)).await?;
    assert!(waits.environment_error.unwrap_or_default().contains(TRIED));
    assert_eq!(grants(&runner), asked);
    assert!(login.lock().unwrap().delivered.contains(ELSEWHERE));
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn an_indirect_address_cannot_close_the_login_it_may_still_use(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let login = database_server(&FakeRemote::new().install(&app));
    let shop = Box::pin(at_home(&app, false)).await?;
    let mut site = Site::find_or_fail(shop.site.id).await?;
    let file = format!("OTHER={}\n{}", address(&site), site.environment.as_deref().unwrap());
    update!(site { environment: file }).await?;
    refused(&app, &shop, "${OTHER}", "Write the whole address in DATABASE_URL").await;
    assert!(can_sign_in(&login));
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn an_unrelated_edit_leaves_an_unknown_or_literal_address_alone(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for url in [
        "${OTHER}",
        "postgres://shop:$PASS@db.example.com/shop",
        "'postgres://shop:${PASS}@db.example.com/shop'",
    ] {
        let runner = FakeRemote::new().install(&app);
        database_server(&runner);
        let shop = Box::pin(at_home(&app, false)).await?;
        let mut site = Site::find_or_fail(shop.site.id).await?;
        let file = format!("OTHER={ELSEWHERE}\nDATABASE_URL={url}\n");
        update!(site {
            environment: file.clone(),
            database_login_open: true
        })
        .await?;
        let saved = Box::pin(save(&app, &shop, "COLOR", "green")).await?;
        assert_eq!(saved.environment.as_deref(), Some(&format!("{file}COLOR=green\n")));
        assert!(saved.database_login_open && saved.pending_database_url.is_none());
        assert!(saved.environment_error.is_none());
        assert!(!runner.keys().iter().any(|key| key == "database.revoke"));
    }
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn retry_of_an_indirect_address_names_the_key_to_fix(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let login = database_server(&FakeRemote::new().install(&app));
    let shop = Box::pin(at_home(&app, false)).await?;
    Box::pin(leave(&app, &shop, &login)).await?;
    let mut site = Site::find_or_fail(shop.site.id).await?;
    update!(site {
        environment: format!("OTHER={ELSEWHERE}\nDATABASE_URL=${{OTHER}}\n"),
        pending_database_url: Some("${OTHER}".to_owned()),
    })
    .await?;
    let failed = Box::pin(retry(&app, &shop)).await?;
    assert!(
        failed
            .environment_error
            .unwrap()
            .contains("Write the whole address in DATABASE_URL")
    );
    assert!(failed.database_login_open);
    Ok(())
}

/// Nothing tells Sokmo which login to open, so the app does not get the address at all.
#[laravel::test(app = support::single_health_attempt)]
async fn an_address_without_the_login_of_sokmo_is_refused(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let login = database_server(&FakeRemote::new().install(&app));
    let shop = Box::pin(at_home(&app, false)).await?;
    let own = address(&Site::find_or_fail(shop.site.id).await?);
    Box::pin(leave(&app, &shop, &login)).await?;
    let password = own.split([':', '@']).nth(2).unwrap().to_owned();
    let other_user = own.replacen(&format!("//{}:", shop.site.database_name()), "//postgres:", 1);
    assert_ne!(other_user, own);
    for url in [own.replace(&password, "short"), other_user] {
        app.post(format!("/sites/{}/environment", shop.site.public_id))
            .signed_in_as(&shop.owner)
            .json(json!({"key": "DATABASE_URL", "value": url}))
            .await
            .assert_invalid(&["key"]);
        assert_eq!(address(&Site::find_or_fail(shop.site.id).await?), ELSEWHERE, "{url}");
    }
    Ok(())
}

/// Closing the login takes the logins of people with it.
#[laravel::test(app = support::single_health_attempt)]
async fn the_logins_of_people_are_checked_when_the_app_is_back(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    runner.on_key(
        "db.copies",
        FakeResponse::ok().stdout(r#"{"live":true,"copies":[],"logins":[]}"#),
    );
    let login = database_server(&runner);
    let shop = Box::pin(at_home(&app, false)).await?;
    create!(SiteDatabaseLogin {
        site_id: shop.site.id,
        label: "Reports",
        username: "shop_reports",
        access: LoginAccess::Read,
        ready_at: laravel::now(),
    })
    .await?;
    let own = address(&Site::find_or_fail(shop.site.id).await?);
    Box::pin(leave(&app, &shop, &login)).await?;
    Box::pin(save(&app, &shop, "DATABASE_URL", &own)).await?;
    let reports = SiteDatabaseLogin::query()
        .filter(SiteDatabaseLogin::site_id.eq(shop.site.id))
        .first_or_fail()
        .await?;
    assert_eq!(reports.problem, Some(LoginProblem::Gone));
    Ok(())
}

/// Nothing runs yet, so the setup opens the login again, and the first deploy waits for that.
#[laravel::test(app = support::single_health_attempt)]
async fn a_site_without_a_release_waits_for_its_setup(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let login = database_server(&FakeRemote::new().install(&app));
    let shop = Box::pin(new_shop(&app)).await?;
    let own = address(&shop.set_up(&app).await?);
    login.lock().unwrap().lost = vec!["database.revoke"];
    let left = Box::pin(save(&app, &shop, "DATABASE_URL", ELSEWHERE)).await?;
    assert_eq!(left.environment_status(), Some("failed"));
    login.lock().unwrap().lost.clear();

    let site = Box::pin(save(&app, &shop, "DATABASE_URL", &own)).await?;
    assert_eq!(site.environment_status(), Some("saved"), "{:?}", site.environment_error);
    assert!(login.lock().unwrap().password.is_none());
    assert!(shop.waits_for_setup(&app).await);
    assert_eq!(shop.set_up(&app).await?.setup_status, SetupStatus::Ok);
    assert!(can_sign_in(&login));
    assert!(!shop.waits_for_setup(&app).await);
    Ok(())
}

/// Sokmo never closes the login of a database on the app's own server.
#[laravel::test(app = support::single_health_attempt)]
async fn a_database_on_the_own_server_was_never_closed(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    removal_agent(&runner);
    let (owner, team) = support::owner().await?;
    let host = ready_server(&team, ServerRole::AppDatabase).await?;
    let site = shop(&app, &owner, &host, None).await?;
    let shop = Shop { owner, host, site };
    let mut site = shop.set_up(&app).await?;
    let own = address(&site);
    let release = Release::factory().for_(Release::site, &site).create().await?;
    update!(site {
        current_release_id: release.id
    })
    .await?;
    let before = runner.keys().len();
    Box::pin(save(&app, &shop, "DATABASE_URL", ELSEWHERE)).await?;
    let site = Box::pin(save(&app, &shop, "DATABASE_URL", &own)).await?;
    assert_eq!(address(&site), own);
    let keys = runner.keys().split_off(before);
    assert!(!keys.iter().any(|key| key.contains("database")), "{keys:?}");
    Ok(())
}
