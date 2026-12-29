//! Closing a login cannot tell us whether the preceding setup made the database.

use super::*;
use app::actions::{databases, kept_databases};
use app::services::remote::Remote;
use sokmo_engine::{Runner, RunnerError, RunningCommand, agent::DATABASE_LEFT};

fn current(runner: &FakeRunner) {
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.21.0 protocol 1 configured"),
    );
}

async fn cut_off(app: &Application) -> laravel::Result<Shop> {
    interrupt(app, Box::pin(new_shop(app)).await?).await
}

async fn interrupt(app: &Application, shop: Shop) -> laravel::Result<Shop> {
    let mut remote = FakeRemote::new();
    let pause = remote.pause("database.grant");
    current(&remote.install(app));
    tokio::select! {
        _ = shop.set_up(app) => panic!("the setup did not pause"),
        () = pause.started.notified() => {}
    }
    app.travel((recovery::SETUP_LOST_AFTER_MINUTES + 1).minutes());
    assert_eq!(recovery::recover_lost_runs().await?.setups, 1);
    assert!(Site::find_or_fail(shop.site.id).await?.database_login_unsure);
    assert!(kept_on(&shop.host).await?.is_empty());
    Ok(shop)
}

#[laravel::test]
async fn an_early_failure_after_a_cut_off_setup_keeps_the_name_for_the_next_setup(
    app: Application,
) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let shop = Box::pin(cut_off(&app)).await?;
    let other = Box::pin(new_shop(&app)).await?;
    kept_databases::remember(other.host.id, &other.site).await?;
    let runner = FakeRemote::new().install(&app);
    removal_agent(&runner);
    runner.on_key("database.grant", FakeResponse::exit(1).stderr("Enable ufw first"));
    let failed = shop.set_up(&app).await?;
    assert_eq!(failed.setup_status, SetupStatus::Failed);
    assert!(failed.setup_error.unwrap().contains("did not finish setting up"));
    assert!(!failed.database_login_unsure);
    assert!(runner.keys().contains(&"database.revoke".into()));
    assert_eq!(kept_on(&shop.host).await?, ["shop"]);

    runner.forget_answers();
    current(&runner);
    runner.on_key("database.grant", FakeResponse::ok().stdout(CA));
    let ready = shop.set_up(&app).await?;
    assert_eq!(ready.setup_status, SetupStatus::Ok, "{:?}", ready.setup_error);
    assert_eq!(ready.database_name(), "shop");
    assert!(ready.databases().exists().await?);
    assert!(kept_on(&shop.host).await?.is_empty());
    assert_eq!(kept_on(&other.host).await?, ["shop"]);
    Ok(())
}

struct NeverRan {
    runner: FakeRunner,
    after_close: bool,
}

#[async_trait::async_trait]
impl Runner for NeverRan {
    async fn run(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        if command.key == "database.grant"
            && (!self.after_close || self.runner.keys().contains(&"database.revoke".into()))
        {
            return Err(RunnerError::Refused("could not start the grant".into()));
        }
        self.runner.run(command).await
    }
}

#[laravel::test]
async fn a_grant_that_never_runs_cannot_lose_the_database_at_the_previous_address(
    app: Application,
) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for (unsure, after_close, listed, open, kept) in [
        (false, false, None, false, false),
        (true, false, None, true, false),
        // The panel did not know of an earlier setup, and the server told it.
        (false, true, Some("true"), false, true),
        (false, true, Some("false"), false, false),
        (true, true, Some("true"), false, true),
        (true, true, Some("false"), false, false),
        (true, true, Some(""), false, true),
    ] {
        let mut remote = FakeRemote::new();
        remote.custom_runner = Some(Arc::new(NeverRan {
            runner: remote.runner(),
            after_close,
        }));
        let runner = remote.install(&app);
        current(&runner);
        runner.on_key("database.grant", FakeResponse::exit(1).stderr(KEPT));
        if let Some(answer) = listed {
            runner.on_key("database.exists", FakeResponse::ok().stdout(answer));
        }
        let mut shop = Box::pin(new_shop(&app)).await?;
        update!(shop.site { database_login_unsure: unsure }).await?;
        let failed = shop.set_up(&app).await?;
        assert!(failed.setup_error.unwrap().contains("could not start the grant"));
        assert_eq!(runner.keys().contains(&"database.revoke".into()), after_close);
        assert_eq!(runner.keys().contains(&"database.exists".into()), listed.is_some());
        assert_eq!(failed.database_login_unsure, open);
        assert_eq!(kept_on(&shop.host).await?.len(), usize::from(kept));
    }
    Ok(())
}

#[laravel::test]
async fn the_grant_answer_and_the_login_are_independent(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    // Each row gives the reservation after a first attempt and after an interrupted one.
    for (exit, words, first, retry) in [
        (1, DATABASE_LEFT, true, true),
        (255, "", true, true),
        (1, TAKEN, false, false),
        (1, "Enable ufw first", false, true),
    ] {
        for (unsure, reserve) in [(false, first), (true, retry)] {
            for closed in [false, true] {
                let check = unsure && closed && reserve;
                let answers: &[Option<bool>] = if check {
                    &[Some(true), Some(false), None]
                } else {
                    &[None]
                };
                for &listed in answers {
                    let remote = FakeRemote::new();
                    let runner = remote.runner();
                    current(&runner);
                    runner.on_key("database.grant", FakeResponse::exit(exit).stderr(words));
                    runner.on_key("database.revoke", FakeResponse::exit(if closed { 0 } else { 255 }));
                    if let Some(listed) = listed {
                        runner.on_key("database.exists", FakeResponse::ok().stdout(listed.to_string()));
                    }
                    let Shop { mut site, host, .. } = Box::pin(new_shop(&app)).await?;
                    update!(site {
                        database_login_unsure: unsure
                    })
                    .await?;
                    let mut web = Server::find_or_fail(site.server_id).await?;
                    let connection = remote.connect(&web).await?;
                    let case = format!("{words}, unsure {unsure}, closed {closed}, listed {listed:?}");
                    let result = Box::pin(databases::create(&remote, &mut web, &connection, &mut site)).await;
                    assert!(result.is_err(), "{case}");
                    let failed = Site::find_or_fail(site.id).await?;
                    let history = runner.history();
                    let revoke = history.iter().find(|cmd| cmd.key == "database.revoke").unwrap();
                    let sent: Value = serde_json::from_str(&stdin(revoke))?;
                    assert_eq!(sent["drop_database"], false, "{case}");
                    assert_eq!(sent["site"]["owner"], site.public_id.to_string(), "{case}");
                    assert_eq!(runner.keys().contains(&"database.exists".into()), check, "{case}");
                    assert_eq!(
                        failed.database_login_unsure,
                        !closed && (unsure || words != TAKEN),
                        "{case}"
                    );
                    let kept = reserve && listed != Some(false);
                    assert_eq!(kept_on(&host).await?.len(), usize::from(kept), "{case}");
                }
            }
        }
    }
    Ok(())
}

#[laravel::test]
async fn only_a_confirmed_absence_frees_the_name_and_silence_cannot_bring_it_back(
    app: Application,
) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for (answer, left) in [
        (FakeResponse::ok().stdout("false"), 0),
        (FakeResponse::ok().stdout("true"), 1),
        (FakeResponse::exit(255), 1),
    ] {
        let shop = Box::pin(cut_off(&app)).await?;
        let runner = FakeRemote::new().install(&app);
        current(&runner);
        runner.on_key("database.grant", FakeResponse::exit(1).stderr("Enable ufw first"));
        runner.on_key("database.exists", answer);
        let failed = shop.set_up(&app).await?;
        assert!(!failed.database_login_unsure);
        assert!(runner.keys().contains(&"database.exists".into()));
        assert_eq!(kept_on(&shop.host).await?.len(), left);
        runner.forget_answers();
        current(&runner);
        runner.on_key("database.exists", FakeResponse::exit(255));
        Box::pin(ask_and_remove(&app, &shop.owner, &failed, false)).await?;
        app.assert_model_missing(&failed).await;
        assert_eq!(kept_on(&shop.host).await?.len(), left);
    }
    Ok(())
}

#[laravel::test]
async fn a_late_answer_cannot_free_another_name(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let mut remote = FakeRemote::new();
    let pause = remote.pause("database.exists");
    let runner = remote.runner();
    current(&runner);
    runner.on_key("database.grant", FakeResponse::exit(1).stderr("Enable ufw first"));
    runner.on_key("database.exists", FakeResponse::ok().stdout("false"));
    let Shop { mut site, host, .. } = Box::pin(new_shop(&app)).await?;
    update!(site {
        database_login_unsure: true
    })
    .await?;
    let mut web = Server::find_or_fail(site.server_id).await?;
    let connection = remote.connect(&web).await?;
    let mut latest = site.clone();
    let mut setup = Box::pin(databases::create(&remote, &mut web, &connection, &mut site));
    tokio::select! {
        _ = &mut setup => panic!("the setup did not ask about the database"),
        () = pause.started.notified() => {}
    }
    update!(latest {
        database_role: "shop_2"
    })
    .await?;
    kept_databases::remember(host.id, &latest).await?;
    pause.resume.notify_one();
    assert!(setup.await.is_err());
    assert_eq!(kept_on(&host).await?, ["shop_2"]);
    assert!(Site::find_or_fail(latest.id).await?.database_login_unsure);
    Ok(())
}

async fn rename_after_interruption(app: &Application, answer: FakeResponse, kept: &[&str]) -> laravel::Result<()> {
    let mut shop = Box::pin(new_shop(app)).await?;
    update!(shop.site { user_name: "shopweb" }).await?;
    let shop = Box::pin(interrupt(app, shop)).await?;
    let runner = FakeRemote::new().install(app);
    current(&runner);
    runner.on(
        |cmd| cmd.key == "site.apply" && stdin(cmd).contains("\"database\":\"shop\""),
        FakeResponse::exit(1).stderr("Error: Database role shop matches another Unix account"),
    );
    runner.on_key("database.exists", answer);
    runner.on_key("database.grant", FakeResponse::ok().stdout(CA));

    let site = shop.set_up(app).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    assert_eq!(site.unix_user(), "shopweb");
    assert_eq!(site.database_name(), "shop_2");
    assert!(!site.database_login_unsure);
    assert_eq!(kept_on(&shop.host).await?, kept);
    let commands = runner.history();
    let asked = commands.iter().find(|cmd| cmd.key == "database.exists").unwrap();
    assert!(stdin(asked).contains("\"name\":\"shop\""));
    let close = commands.iter().find(|cmd| cmd.key == "database.revoke").unwrap();
    let old: Value = serde_json::from_str(&stdin(close))?;
    assert_eq!(old["site"]["name"], "shop");
    assert_eq!(old["drop_database"], false);

    // A name in the catalogue alone could be a database made by hand.
    runner.on_key("db.copies", FakeResponse::ok().stdout(r#"{"live":true,"copies":[]}"#));
    Box::pin(ask_and_remove(app, &shop.owner, &site, true)).await?;
    app.assert_model_missing(&site).await;
    let commands = runner.history();
    let drop = commands.iter().rfind(|cmd| cmd.key == "database.revoke").unwrap();
    let sent: Value = serde_json::from_str(&stdin(drop))?;
    assert_eq!(sent["drop_database"], true);
    assert_eq!(sent["site"]["owner"], site.public_id.to_string());
    assert_eq!(sent["site"]["name"], "shop_2");
    assert_eq!(kept_on(&shop.host).await?, kept);
    Ok(())
}

#[laravel::test]
async fn a_conflict_on_the_app_server_keeps_the_old_database_unless_it_is_gone(
    app: Application,
) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    Box::pin(rename_after_interruption(
        &app,
        FakeResponse::ok().stdout("true"),
        &["shop"],
    ))
    .await?;
    Box::pin(rename_after_interruption(&app, FakeResponse::ok().stdout("false"), &[])).await
}

#[laravel::test]
async fn changing_the_name_keeps_the_old_one_when_the_database_server_is_silent(
    app: Application,
) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    Box::pin(rename_after_interruption(&app, FakeResponse::exit(255), &["shop"])).await
}

#[laravel::test]
async fn a_refusal_by_the_database_server_still_counts_when_closing_takes_two_tries(
    app: Application,
) -> laravel::Result<()> {
    use std::sync::atomic::{AtomicBool, Ordering};
    let _queue = laravel::queue::fake();
    let shop = Box::pin(cut_off(&app)).await?;
    let runner = FakeRemote::new().install(&app);
    current(&runner);
    runner.on(
        |cmd| cmd.key == "database.grant" && stdin(cmd).contains("\"name\":\"shop\""),
        FakeResponse::exit(1).stderr(TAKEN),
    );
    let first = AtomicBool::new(true);
    runner.on(
        move |cmd| cmd.key == "database.revoke" && first.swap(false, Ordering::Relaxed),
        FakeResponse::exit(255),
    );
    runner.on_key("database.grant", FakeResponse::ok().stdout(CA));
    let ready = shop.set_up(&app).await?;
    assert_eq!(ready.setup_status, SetupStatus::Ok, "{:?}", ready.setup_error);
    assert_eq!(ready.database_name(), "shop_2");
    assert!(!runner.keys().contains(&"database.exists".into()));
    assert!(kept_on(&shop.host).await?.is_empty());
    Ok(())
}

const COPY: &str = "shop_before_20261223_040506";

async fn undo_after_retry(app: &Application, answer: FakeResponse, kept: &[&str]) -> laravel::Result<()> {
    let runner = FakeRemote::new().install(app);
    current(&runner);
    runner.on_key("database.grant", FakeResponse::ok().stdout(CA));
    let shop = Box::pin(new_shop(app)).await?;
    let mut site = shop.set_up(app).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok);
    Box::pin(crate::kept_removal::restored(&site, &shop.host, COPY)).await?;
    update!(site {
        database_login_unsure: true
    })
    .await?;

    runner.forget_answers();
    current(&runner);
    runner.on_key("database.grant", FakeResponse::exit(1).stderr("Enable ufw first"));
    runner.on(
        |cmd| cmd.key == "database.exists" && stdin(cmd).contains(COPY),
        FakeResponse::ok().stdout("false"),
    );
    runner.on_key("database.exists", FakeResponse::ok().stdout("true"));
    let failed = shop.set_up(app).await?;
    assert!(!failed.database_login_unsure && failed.database_network.is_none());
    assert_eq!(kept_on(&shop.host).await?, ["shop"]);

    let runner = FakeRemote::new().install(app);
    current(&runner);
    runner.on_key("database.grant", FakeResponse::ok().stdout(CA));
    runner.on_key("site.env", FakeResponse::exit(1).stderr("no room for it"));
    runner.on(|cmd| cmd.key == "database.exists" && stdin(cmd).contains(COPY), answer);
    runner.on_key("database.exists", FakeResponse::ok().stdout("true"));
    let failed = shop.set_up(app).await?;
    assert_eq!(failed.setup_status, SetupStatus::Failed);
    assert!(!failed.database_login_unsure && failed.database_network.is_none());
    assert_eq!(kept_on(&shop.host).await?, kept);
    let keys = runner.keys();
    assert!(keys.contains(&"site.env".into()));
    assert_eq!(keys.iter().filter(|key| *key == "database.exists").count(), 2);

    runner.forget_answers();
    current(&runner);
    runner.on_key("database.grant", FakeResponse::ok().stdout(CA));
    let ready = shop.set_up(app).await?;
    assert_eq!(ready.setup_status, SetupStatus::Ok, "{:?}", ready.setup_error);
    assert_eq!(ready.database_name(), "shop");
    assert!(kept_on(&shop.host).await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn undoing_setup_after_writing_the_environment_failed_leaves_a_missing_copy_off_the_list(
    app: Application,
) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    Box::pin(undo_after_retry(&app, FakeResponse::ok().stdout("false"), &["shop"])).await
}

#[laravel::test]
async fn undoing_setup_keeps_both_names_when_the_server_does_not_answer_about_the_copy(
    app: Application,
) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    Box::pin(undo_after_retry(&app, FakeResponse::exit(255), &["shop", COPY])).await
}

/// Somebody changes the site while the setup waits for the database server.
async fn close_late(shop: &Shop, change: impl AsyncFnOnce(Site) -> laravel::Result<()>) -> laravel::Result<bool> {
    let mut site = Site::find_or_fail(shop.site.id).await?;
    let latest = site.clone();
    let mut remote = FakeRemote::new();
    let pause = remote.pause("database.revoke");
    current(&remote.runner());
    remote
        .runner()
        .on_key("database.exists", FakeResponse::ok().stdout("true"));
    let error = laravel::Error::msg("Database role shop matches another Unix account");
    let mut tried = kept_databases::Tried::default();
    let mut rename = Box::pin(kept_databases::take_next_name(&remote, &mut site, &error, &mut tried));
    tokio::select! {
        _ = &mut rename => panic!("the setup did not close the old login"),
        () = pause.started.notified() => {}
    }
    change(latest).await?;
    pause.resume.notify_one();
    rename.await
}

#[laravel::test]
async fn a_late_close_cannot_rename_a_different_database(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let shop = Box::pin(cut_off(&app)).await?;
    let renamed = Box::pin(close_late(&shop, async |mut latest| {
        update!(latest {
            database_role: "orders"
        })
        .await?;
        Ok(())
    }))
    .await?;
    assert!(!renamed);
    let saved = Site::find_or_fail(shop.site.id).await?;
    assert_eq!(saved.database_name(), "orders");
    assert!(saved.database_login_unsure);
    assert!(kept_on(&shop.host).await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn an_edit_that_has_nothing_to_do_with_the_database_does_not_stop_the_new_name(
    app: Application,
) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let shop = Box::pin(cut_off(&app)).await?;
    let renamed = Box::pin(close_late(&shop, async |mut latest| {
        update!(latest { health_path: "/ready" }).await?;
        Ok(())
    }))
    .await?;
    assert!(renamed);
    let saved = Site::find_or_fail(shop.site.id).await?;
    assert_eq!(saved.database_name(), "shop_2");
    assert_eq!(saved.health_path, "/ready");
    assert_eq!(kept_on(&shop.host).await?, ["shop"]);
    Ok(())
}
