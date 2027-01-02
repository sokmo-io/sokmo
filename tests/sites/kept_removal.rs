//! A successful retry can find the site or its database already gone.

use crate::site_setup_job::{CA, TAKEN, ask_and_remove, kept_on, ready_server, shop, stdin};
use crate::support::{self, FakeRemote};
use app::jobs::SetUpSite;
use app::models::{
    AuditLog, BackupRestore, KeptDatabase, RestoreStatus, Server, ServerRole, SetupStatus, Site, SiteDatabase, User,
};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use sokmo_engine::{FakeResponse, FakeRunner};

fn version(number: &str) -> FakeResponse {
    FakeResponse::ok().stdout(format!("sokmo-agent {number} protocol 1 configured"))
}

async fn store(app: &Application, separate: bool, kind: &str) -> laravel::Result<(User, Server, Site)> {
    let (owner, team) = support::owner().await?;
    let role = if separate {
        ServerRole::App
    } else {
        ServerRole::AppDatabase
    };
    let web = ready_server(&team, role).await?;
    let host = if separate {
        Some(ready_server(&team, ServerRole::Database).await?)
    } else {
        None
    };
    let mut site = shop(app, &owner, &web, host.as_ref()).await?;
    update!(site {
        setup_status: SetupStatus::Ok,
        database_kind: kind
    })
    .await?;
    create!(SiteDatabase {
        site: &site,
        name: "shop",
        username: "shop"
    })
    .await?;
    Ok((owner, host.unwrap_or(web), site))
}

/// A restore is live, and the database from before it stands beside it.
pub(super) async fn restored(site: &Site, host: &Server, copy: &str) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    create!(BackupRestore {
        team_id: site.team_id,
        site_id: Some(site.id),
        server_id: Some(host.id),
        site_name: &site.name,
        domain: &site.domain,
        database_name: "shop",
        restored_name: "shop_restored_20261223_040500",
        kept_name: Some(copy.to_owned()),
        actor: "Ada",
        status: RestoreStatus::Live,
        backup_at: now,
        backup_bytes: 1_i64,
        ready_at: Some(now),
        switched_at: Some(now),
    })
    .await?;
    Ok(())
}

async fn lost_answer(app: &Application, runner: &FakeRunner, owner: &User, site: &Site) -> laravel::Result<()> {
    let separate = site.database_server_id.is_some();
    let operation = if separate { "database.revoke" } else { "site.remove" };
    runner.on_key("agent.version", version("0.21.0"));
    runner.on_key("db.copies", FakeResponse::ok().stdout(r#"{"live":true,"copies":[]}"#));
    runner.on_key(operation, FakeResponse::exit(255));
    runner.on_key(
        "site.removal",
        FakeResponse::ok().stdout(json!({"begun":false,"registered":separate}).to_string()),
    );
    Box::pin(ask_and_remove(app, owner, site, true)).await?;
    let history = runner.history();
    let drop = history.iter().find(|command| command.key == operation).unwrap();
    if separate {
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&stdin(drop))?["drop_database"],
            true
        );
    } else {
        assert!(drop.script.ends_with("--drop-database"));
    }
    let failed = Site::find_or_fail(site.id).await?;
    assert!(failed.removal_error.is_some());
    assert_eq!(failed.removal_begun, Some(!separate));
    runner.forget_answers();
    Ok(())
}

#[laravel::test]
async fn an_earlier_attempt_does_not_speak_for_one_without_an_answer(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let (owner, _, site) = Box::pin(store(&app, true, "postgresql")).await?;
    Box::pin(lost_answer(&app, &runner, &owner, &site)).await?;
    runner.on_key("agent.version", version("0.21.0"));
    runner.on_key("database.revoke", FakeResponse::exit(255));
    runner.on_key("site.removal", FakeResponse::exit(255));
    Box::pin(ask_and_remove(&app, &owner, &site, false)).await?;
    let failed = Site::find_or_fail(site.id).await?;
    assert!(failed.removal_error.is_some());
    assert_eq!(failed.removal_begun, None);
    Ok(())
}

#[laravel::test]
async fn retrying_without_delete_does_not_offer_a_deleted_database(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for kind in ["postgresql", "mysql", "mariadb"] {
        let runner = FakeRemote::new().install(&app);
        let (owner, server, site) = Box::pin(store(&app, false, kind)).await?;
        Box::pin(lost_answer(&app, &runner, &owner, &site)).await?;
        let before_retry = runner.keys().len();
        runner.on_key("agent.version", version("0.21.0"));
        runner.on_key("database.exists", FakeResponse::ok().stdout("false"));
        Box::pin(ask_and_remove(&app, &owner, &site, false)).await?;
        app.assert_model_missing(&site).await;
        create!(KeptDatabase {
            server_id: server.id,
            name: "blog",
            kind,
            domain: "blog.example.com",
        })
        .await?;
        app.get(format!("/servers/{}/databases", server.public_id))
            .acting_as(&owner)
            .await
            .assert_inertia()
            .has_count("kept_databases", 1)
            .equals("kept_databases.0.name", "blog");
        let history = runner.history();
        let retry = &history[before_retry..];
        let removal = retry.iter().find(|command| command.key == "site.remove").unwrap();
        assert!(!removal.script.contains("--drop-database"));
        let check = retry.iter().find(|command| command.key == "database.exists").unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&stdin(check))?,
            json!({"kind":kind,"name":"shop"})
        );
        let log = AuditLog::query()
            .filter(AuditLog::team_id.eq(site.team_id) & AuditLog::action.eq("site.delete"))
            .order_by(AuditLog::id.desc())
            .first_or_fail()
            .await?;
        assert_eq!(log.meta.unwrap()["database"], "gone");
    }
    Ok(())
}

#[laravel::test]
async fn the_database_server_can_have_deleted_it_before_the_app_server_heard(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let (owner, host, site) = Box::pin(store(&app, true, "postgresql")).await?;
    Box::pin(lost_answer(&app, &runner, &owner, &site)).await?;
    // Only the second server, the database host, can answer.
    let first = std::sync::atomic::AtomicBool::new(true);
    runner.on(
        move |cmd| cmd.key == "agent.version" && first.swap(false, std::sync::atomic::Ordering::Relaxed),
        version("0.20.0"),
    );
    runner.on_key("agent.version", version("0.21.0"));
    runner.on_key("database.exists", FakeResponse::ok().stdout("false"));
    Box::pin(ask_and_remove(&app, &owner, &site, false)).await?;
    app.assert_model_missing(&site).await;
    assert!(kept_on(&host).await?.is_empty());
    let history = runner.history();
    let revoke = history.iter().rev().find(|cmd| cmd.key == "database.revoke").unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&stdin(revoke))?["drop_database"],
        false
    );
    Ok(())
}

#[laravel::test]
async fn a_later_answer_can_clear_a_name_reserved_when_the_database_server_was_silent(
    app: Application,
) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let (owner, host, site) = Box::pin(store(&app, true, "postgresql")).await?;
    Box::pin(lost_answer(&app, &runner, &owner, &site)).await?;
    runner.on_key("agent.version", version("0.21.0"));
    runner.on_key("database.exists", FakeResponse::exit(255));
    runner.on_key("site.remove", FakeResponse::exit(255));
    Box::pin(ask_and_remove(&app, &owner, &site, false)).await?;
    assert_eq!(kept_on(&host).await?, ["shop"]);
    runner.forget_answers();
    runner.on_key("agent.version", version("0.21.0"));
    runner.on_key("database.exists", FakeResponse::ok().stdout("false"));
    Box::pin(ask_and_remove(&app, &owner, &site, false)).await?;
    app.assert_model_missing(&site).await;
    assert!(kept_on(&host).await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn an_unknown_answer_and_an_old_agent_both_reserve_the_name(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for (agent, answer) in [
        ("0.21.0", FakeResponse::exit(255).stdout("false")),
        ("0.21.0", FakeResponse::ok().stdout("null")),
        ("0.20.0", FakeResponse::ok().stdout("false")),
    ] {
        let runner = FakeRemote::new().install(&app);
        let (owner, server, site) = Box::pin(store(&app, false, "postgresql")).await?;
        Box::pin(lost_answer(&app, &runner, &owner, &site)).await?;
        runner.on_key("agent.version", version(agent));
        runner.on_key("database.exists", answer);
        Box::pin(ask_and_remove(&app, &owner, &site, false)).await?;
        app.assert_model_missing(&site).await;
        assert_eq!(kept_on(&server).await?, ["shop"]);
        assert_eq!(runner.keys().contains(&"database.exists".into()), agent == "0.21.0");
    }
    Ok(())
}

#[laravel::test]
async fn a_silent_server_is_asked_once(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let (owner, server, site) = Box::pin(store(&app, false, "postgresql")).await?;
    let copy = "shop_before_20261223_040506";
    Box::pin(restored(&site, &server, copy)).await?;
    runner.on_key("agent.version", version("0.21.0"));
    runner.on_key("database.exists", FakeResponse::exit(255));
    Box::pin(ask_and_remove(&app, &owner, &site, false)).await?;
    app.assert_model_missing(&site).await;
    assert_eq!(kept_on(&server).await?.len(), 2);
    let asked = runner.keys().into_iter().filter(|key| *key == "database.exists");
    assert_eq!(asked.count(), 1);
    Ok(())
}

#[laravel::test]
async fn each_name_after_a_restore_counts_on_its_own(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let copy = "shop_before_20261223_040506";
    for separate in [false, true] {
        let runner = FakeRemote::new().install(&app);
        let (owner, host, site) = Box::pin(store(&app, separate, "postgresql")).await?;
        Box::pin(restored(&site, &host, copy)).await?;
        runner.on_key("agent.version", version("0.21.0"));
        let kept = if separate { copy } else { "shop" };
        runner.on(
            move |cmd| cmd.key == "database.exists" && stdin(cmd).contains(&format!("\"{kept}\"")),
            FakeResponse::ok().stdout("true"),
        );
        runner.on_key("database.exists", FakeResponse::ok().stdout("false"));
        Box::pin(ask_and_remove(&app, &owner, &site, false)).await?;
        app.assert_model_missing(&site).await;
        assert_eq!(kept_on(&host).await?, [kept]);
    }
    Ok(())
}

#[tokio::test]
async fn only_a_complete_successful_answer_can_free_a_name() {
    use app::actions::kept_databases;
    use sokmo_engine::database::DatabaseKind;

    let mut cut = FakeResponse::ok().stdout("false");
    cut.output[0].cut = true;
    for (answer, expected) in [
        (cut, None),
        (FakeResponse::ok().stdout("false"), Some(false)),
        (FakeResponse::ok().stdout("true"), Some(true)),
        (FakeResponse::exit(255).stdout("false"), None),
        (FakeResponse::exit(124).stdout("false"), None),
        (FakeResponse::ok().stdout("false").stdout("true"), None),
        (FakeResponse::ok().stdout("[false]"), None),
        (FakeResponse::ok(), None),
    ] {
        let runner = FakeRemote::new().runner();
        runner.on_key("database.exists", answer);
        assert_eq!(
            kept_databases::exists(&runner, DatabaseKind::Postgresql, "shop").await,
            expected
        );
    }
}

async fn removal_entry(site: &Site) -> laravel::Result<serde_json::Value> {
    let log = AuditLog::query()
        .filter(AuditLog::team_id.eq(site.team_id) & AuditLog::action.eq("site.delete"))
        .filter(AuditLog::result.eq("succeeded") & AuditLog::target.eq(&site.domain))
        .first_or_fail()
        .await?;
    Ok(log.meta.unwrap())
}

async fn lost_grant(app: &Application, runner: &FakeRunner) -> laravel::Result<(User, Server, Site)> {
    let (owner, team) = support::owner().await?;
    let web = ready_server(&team, ServerRole::App).await?;
    let host = ready_server(&team, ServerRole::Database).await?;
    let site = shop(app, &owner, &web, Some(&host)).await?;
    runner.on_key("agent.version", version("0.21.0"));
    runner.on_key("database.grant", FakeResponse::exit(255));
    runner.on_key("database.revoke", FakeResponse::ok());
    Box::pin(app.job(SetUpSite { site_id: site.id }).into_future())
        .await
        .assert_succeeded();
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, SetupStatus::Failed);
    assert!(!site.database_login_unsure);
    assert!(runner.keys().contains(&"database.revoke".into()));
    assert_eq!(kept_on(&host).await?, ["shop"]);
    let reason = format!(
        "{} did not say whether it made the database. Check that it is online, then retry setup.",
        host.name
    );
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("site.setup_error", reason)
        .equals("database_host.may_be_open", false);
    runner.forget_answers();
    runner.on_key("agent.version", version("0.21.0"));
    Ok((owner, host, site))
}

#[laravel::test]
async fn retry_after_a_lost_grant_reclaims_the_name_unless_it_was_refused(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for refused in [false, true] {
        let runner = FakeRemote::new().install(&app);
        let (_, host, site) = Box::pin(lost_grant(&app, &runner)).await?;
        if refused {
            runner.on(
                |cmd| cmd.key == "database.grant" && stdin(cmd).contains("\"name\":\"shop\""),
                FakeResponse::exit(1).stderr(TAKEN),
            );
        }
        runner.on_key("database.grant", FakeResponse::ok().stdout(CA));
        Box::pin(app.job(SetUpSite { site_id: site.id }).into_future())
            .await
            .assert_succeeded();
        let site = Site::find_or_fail(site.id).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
        assert_eq!(site.database_name(), if refused { "shop_2" } else { "shop" });
        assert!(kept_on(&host).await?.is_empty());
    }
    Ok(())
}

#[laravel::test]
async fn removal_after_a_lost_grant_checks_the_name_for_the_list_and_diary(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for (answer, outcome) in [
        (FakeResponse::ok().stdout("true"), "kept"),
        (FakeResponse::ok().stdout("false"), "gone"),
        (FakeResponse::exit(255), "kept"),
    ] {
        let runner = FakeRemote::new().install(&app);
        let (owner, host, site) = Box::pin(lost_grant(&app, &runner)).await?;
        runner.on_key("database.exists", answer);
        Box::pin(ask_and_remove(&app, &owner, &site, false)).await?;
        app.assert_model_missing(&site).await;
        assert!(runner.keys().contains(&"database.exists".into()));
        assert_eq!(removal_entry(&site).await?["database"], outcome);
        let web = Server::find_or_fail(site.server_id).await?;
        let next = Box::pin(shop(&app, &owner, &web, Some(&host))).await?;
        if outcome == "kept" {
            assert_eq!(kept_on(&host).await?, ["shop"]);
            assert_eq!(next.database_name(), "shop_2");
        } else {
            assert!(kept_on(&host).await?.is_empty());
            assert_eq!(next.database_name(), "shop");
        }
    }
    Ok(())
}

#[laravel::test]
async fn silence_on_a_third_try_does_not_turn_a_missing_database_into_a_kept_one(
    app: Application,
) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for unreachable in [false, true] {
        let runner = FakeRemote::new().install(&app);
        let (owner, mut host, site) = Box::pin(store(&app, true, "postgresql")).await?;
        Box::pin(lost_answer(&app, &runner, &owner, &site)).await?;
        runner.on_key("agent.version", version("0.21.0"));
        runner.on_key("database.exists", FakeResponse::ok().stdout("false"));
        runner.on_key("site.remove", FakeResponse::exit(255));
        Box::pin(ask_and_remove(&app, &owner, &site, false)).await?;
        assert!(Site::find_or_fail(site.id).await?.removal_error.is_some());
        assert!(kept_on(&host).await?.is_empty());

        if unreachable {
            update!(host {
                metrics_failures: 3,
                metrics_failed_at: laravel::now()
            })
            .await?;
        }
        runner.forget_answers();
        runner.on_key("agent.version", version("0.21.0"));
        runner.on_key("database.exists", FakeResponse::exit(255));
        Box::pin(ask_and_remove(&app, &owner, &site, false)).await?;
        app.assert_model_missing(&site).await;
        assert!(kept_on(&host).await?.is_empty());
        assert_eq!(removal_entry(&site).await?["database"], "none");
    }
    Ok(())
}

#[laravel::test]
async fn the_diary_names_the_restore_copy_kept_without_the_main_database(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let (owner, host, site) = Box::pin(store(&app, true, "postgresql")).await?;
    let copy = "shop_before_20261223_040506";
    Box::pin(restored(&site, &host, copy)).await?;
    runner.on_key("agent.version", version("0.21.0"));
    runner.on(
        move |cmd| cmd.key == "database.exists" && stdin(cmd).contains(copy),
        FakeResponse::ok().stdout("true"),
    );
    runner.on_key("database.exists", FakeResponse::ok().stdout("false"));
    Box::pin(ask_and_remove(&app, &owner, &site, false)).await?;
    assert_eq!(kept_on(&host).await?, [copy]);
    let entry = removal_entry(&site).await?;
    assert_eq!(entry["database"], "gone");
    assert_eq!(entry["names"], json!([copy]));
    Ok(())
}

#[laravel::test]
async fn retrying_setup_cannot_bring_back_a_missing_restore_copy(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let (_, host, mut site) = Box::pin(store(&app, true, "postgresql")).await?;
    let copy = "shop_before_20261223_040506";
    Box::pin(restored(&site, &host, copy)).await?;
    update!(site {
        database_login_unsure: true,
        database_network: "private"
    })
    .await?;
    runner.on_key("agent.version", version("0.21.0"));
    runner.on_key("database.grant", FakeResponse::exit(1).stderr("Enable ufw first"));
    runner.on(
        move |cmd| cmd.key == "database.exists" && stdin(cmd).contains(copy),
        FakeResponse::ok().stdout("false"),
    );
    runner.on_key("database.exists", FakeResponse::ok().stdout("true"));
    Box::pin(app.job(SetUpSite { site_id: site.id }).into_future())
        .await
        .assert_succeeded();
    let mut failed = Site::find_or_fail(site.id).await?;
    assert!(!failed.database_login_unsure && failed.database_network.is_none());
    assert_eq!(kept_on(&host).await?, ["shop"]);

    // Another setup was cut off. It could make the main database, but never a restore copy.
    update!(failed {
        database_login_unsure: true
    })
    .await?;
    runner.forget_answers();
    runner.on_key("agent.version", version("0.21.0"));
    runner.on_key("database.grant", FakeResponse::exit(1).stderr("Enable ufw first"));
    runner.on_key("database.exists", FakeResponse::exit(255));
    Box::pin(app.job(SetUpSite { site_id: failed.id }).into_future())
        .await
        .assert_succeeded();
    assert!(!Site::find_or_fail(site.id).await?.database_login_unsure);
    assert_eq!(kept_on(&host).await?, ["shop"]);
    Ok(())
}

async fn upkeep(app: &Application, server: &Server) {
    app.job(app::jobs::ServerUpkeep { server_id: server.id })
        .await
        .assert_succeeded();
}

async fn listed(app: &Application, owner: &User, server: &Server, confirmed: bool) {
    app.get(format!("/servers/{}/databases", server.public_id))
        .acting_as(owner)
        .await
        .assert_inertia()
        .has_count("kept_databases", 1)
        .equals("kept_databases.0.name", "shop")
        .equals("kept_databases.0.confirmed", confirmed);
}

#[laravel::test]
async fn upkeep_frees_a_name_kept_in_doubt_for_the_next_site(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let (owner, server, site) = Box::pin(store(&app, false, "postgresql")).await?;
    runner.on_key("agent.version", version("0.21.0"));
    runner.on_key("database.exists", FakeResponse::exit(255));
    Box::pin(ask_and_remove(&app, &owner, &site, false)).await?;
    app.assert_model_missing(&site).await;
    listed(&app, &owner, &server, false).await;

    runner.forget_answers();
    runner.on_key("agent.version", version("0.21.0"));
    runner.on_key("database.exists", FakeResponse::ok().stdout("false"));
    Box::pin(upkeep(&app, &server)).await;
    assert!(kept_on(&server).await?.is_empty());
    let next = Box::pin(shop(&app, &owner, &server, None)).await?;
    assert_eq!(next.database_name(), "shop");
    Ok(())
}

#[laravel::test]
async fn upkeep_keeps_the_name_and_only_a_clear_yes_confirms_it(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let (owner, host, site) = Box::pin(store(&app, true, "mysql")).await?;
    runner.on_key("agent.version", version("0.21.0"));
    runner.on_key("database.exists", FakeResponse::ok().stdout("true"));
    Box::pin(ask_and_remove(&app, &owner, &site, false)).await?;
    listed(&app, &owner, &host, true).await;

    let mut cut = FakeResponse::ok().stdout("false");
    cut.output[0].cut = true;
    for (agent, answer, confirmed) in [
        ("0.21.0", FakeResponse::exit(255).stdout("false"), false),
        ("0.20.0", FakeResponse::ok().stdout("false"), false),
        ("0.21.0", cut, false),
        ("0.21.0", FakeResponse::ok().stdout("null"), false),
        ("0.21.0", FakeResponse::ok().stdout("true"), true),
    ] {
        app.travel(61.minutes());
        runner.forget_answers();
        runner.on_key("agent.version", version(agent));
        runner.on_key("database.exists", answer);
        let before = runner.history().len();
        Box::pin(upkeep(&app, &host)).await;
        let history = runner.history();
        let mut checks = history[before..].iter().filter(|cmd| cmd.key == "database.exists");
        if agent == "0.21.0" {
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&stdin(checks.next().unwrap()))?,
                json!({"kind":"mysql","name":"shop"})
            );
        }
        assert!(checks.next().is_none());
        listed(&app, &owner, &host, confirmed).await;
    }
    Ok(())
}

#[laravel::test]
async fn upkeep_asks_twenty_then_starts_with_the_oldest_even_after_silence(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let (_, team) = support::owner().await?;
    let host = ready_server(&team, ServerRole::Database).await?;
    for i in 0..22 {
        create!(KeptDatabase {
            server_id: host.id,
            name: format!("shop_{i}"),
            kind: "postgresql",
            domain: "shop.example.com"
        })
        .await?;
    }
    runner.on_key("agent.version", version("0.21.0"));
    runner.on_key("database.exists", FakeResponse::ok().stdout("true"));
    let asked = || {
        runner
            .history()
            .iter()
            .filter(|cmd| cmd.key == "database.exists")
            .map(stdin)
            .collect::<Vec<_>>()
    };
    Box::pin(upkeep(&app, &host)).await;
    Box::pin(upkeep(&app, &host)).await;
    assert_eq!(asked().len(), 20);
    assert!(asked()[0].contains("\"shop_0\""));

    runner.forget_answers();
    runner.on_key("agent.version", version("0.21.0"));
    runner.on_key("database.exists", FakeResponse::exit(255));
    for (i, name) in [(20, "shop_20"), (21, "shop_21")] {
        app.travel(61.minutes());
        Box::pin(upkeep(&app, &host)).await;
        assert!(asked()[i].contains(name));
        assert_eq!(asked().len(), i + 1);
    }
    assert_eq!(kept_on(&host).await?.len(), 22);
    Ok(())
}

#[laravel::test]
async fn one_silent_database_program_does_not_hold_up_the_other(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let (_, team) = support::owner().await?;
    let host = ready_server(&team, ServerRole::Database).await?;
    for (name, kind) in [("shop", "postgresql"), ("news", "postgresql"), ("blog", "mysql")] {
        create!(KeptDatabase {
            server_id: host.id,
            name,
            kind,
            domain: "shop.example.com"
        })
        .await?;
    }
    runner.on_key("agent.version", version("0.21.0"));
    runner.on(
        |cmd| cmd.key == "database.exists" && stdin(cmd).contains("postgresql"),
        FakeResponse::exit(255),
    );
    runner.on(
        |cmd| cmd.key == "database.exists" && stdin(cmd).contains("mysql"),
        FakeResponse::ok().stdout("true"),
    );
    Box::pin(upkeep(&app, &host)).await;
    let asked = runner
        .history()
        .iter()
        .filter(|cmd| cmd.key == "database.exists")
        .count();
    assert_eq!(asked, 2, "shop and blog, but not news");
    let kept = KeptDatabase::query()
        .filter(KeptDatabase::confirmed.eq(true))
        .get()
        .await?;
    assert_eq!(kept.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(), ["blog"]);
    Ok(())
}

#[laravel::test]
async fn upkeep_cannot_undo_a_new_reservation_or_a_setup_using_the_name(app: Application) -> laravel::Result<()> {
    use app::actions::kept_databases;

    app.freeze_second();
    let _queue = laravel::queue::fake();
    for use_name in [false, true] {
        let mut remote = FakeRemote::new();
        let pause = remote.pause("database.exists");
        let runner = remote.install(&app);
        runner.on_key("agent.version", version("0.21.0"));
        runner.on_key("database.exists", FakeResponse::ok().stdout("false"));
        let (owner, team) = support::owner().await?;
        let web = ready_server(&team, ServerRole::App).await?;
        let host = ready_server(&team, ServerRole::Database).await?;
        let mut site = Box::pin(shop(&app, &owner, &web, Some(&host))).await?;
        kept_databases::remember(host.id, &site).await?;
        let original = site.clone();
        update!(site {
            database_role: "shop_2"
        })
        .await?;
        let mut check = Box::pin(upkeep(&app, &host));
        tokio::select! {
            _ = &mut check => panic!("upkeep did not ask about the name"),
            () = pause.started.notified() => {}
        }
        if use_name {
            update!(site { database_role: "shop" }).await?;
        } else {
            kept_databases::remember(host.id, &original).await?;
        }
        pause.resume.notify_one();
        check.await;
        assert_eq!(kept_on(&host).await?, ["shop"]);
    }
    Ok(())
}
