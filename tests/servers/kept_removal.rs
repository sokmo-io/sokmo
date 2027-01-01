//! An app server stops answering after the reply to a database deletion was lost.

use crate::support::{self, FakeRemote, SignsIn as _};
use app::actions::{kept_databases, server_removal};
use app::jobs::RemoveSite;
use app::models::{BackupRestore, KeptDatabase, RestoreStatus, Server, ServerRole, Site, SiteDatabase, Team, User};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use sokmo_engine::FakeResponse;

async fn server(team: &Team, role: ServerRole) -> laravel::Result<Server> {
    let mut server = Server::factory().recycle(team).create().role(role).await?;
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: &keys.private_key,
        agent_version: "0.21.0",
    })
    .await?;
    Ok(server)
}

async fn lost_answer(app: &Application) -> laravel::Result<(User, Server, Server, Site)> {
    let (owner, team) = support::owner().await?;
    let mut web = server(&team, ServerRole::App).await?;
    let host = server(&team, ServerRole::Database).await?;
    let mut site = Site::factory().recycle(&team).create().server_id(web.id).await?;
    update!(site {
        database: "server",
        database_server_id: Some(host.id),
        database_role: "shop",
        database_network: "private",
    })
    .await?;
    create!(SiteDatabase {
        site: &site,
        name: "shop",
        username: "shop"
    })
    .await?;
    let runner = FakeRemote::new().install(app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.21.0 protocol 1 configured"),
    );
    runner.on_key("db.copies", FakeResponse::ok().stdout(r#"{"live":true,"copies":[]}"#));
    runner.on_key("database.revoke", FakeResponse::exit(255));
    let login = json!({"site": site.public_id, "domain": site.domain, "server": host.name});
    app.delete(format!("/sites/{}", site.public_id))
        .signed_in_as(&owner)
        .json(json!({"confirmation": site.name, "forget": false, "drop_database": true, "logins": [login]}))
        .await
        .assert_redirect();
    let removal_id = Site::find_or_fail(site.id).await?.removal_id.unwrap();
    Box::pin(
        app.job(RemoveSite {
            site_id: site.id,
            removal_id,
            instead: None,
        })
        .into_future(),
    )
    .await
    .assert_succeeded();
    assert!(runner.keys().contains(&"database.revoke".into()));
    let failed = Site::find_or_fail(site.id).await?;
    assert!(failed.removal_error.is_some() && failed.database_login_unsure);
    update!(web {
        metrics_failures: 3,
        metrics_failed_at: laravel::now()
    })
    .await?;
    Ok((owner, web, host, failed))
}

async fn remove(app: &Application, owner: &User, web: &Server) -> laravel::Result<()> {
    let logins = server_removal::logins_elsewhere(web).await?;
    app.delete(format!("/servers/{}", web.public_id))
        .signed_in_as(owner)
        .json(json!({"confirmation": web.name, "logins": logins}))
        .await
        .assert_redirect_to("/servers");
    app.assert_model_missing(web).await;
    Ok(())
}

#[laravel::test]
async fn a_deleted_database_is_not_kept_when_its_app_server_goes(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, web, host, _) = Box::pin(lost_answer(&app)).await?;
    let remote = FakeRemote::new();
    let asked = remote.asked.clone();
    let runner = remote.install(&app);
    runner.on_key("database.exists", FakeResponse::ok().stdout("false"));
    Box::pin(remove(&app, &owner, &web)).await?;
    assert!(kept_databases::names_on(host.id).await?.is_empty());
    assert_eq!(
        asked.lock().unwrap().as_slice(),
        [(host.ip_address.to_string(), host.ssh_port, host.host_key)]
    );
    Ok(())
}

#[laravel::test]
async fn a_name_reserved_after_a_lost_setup_is_asked_about_too(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for (answer, left) in [
        (FakeResponse::ok().stdout("false"), 0),
        (FakeResponse::ok().stdout("true"), 1),
        (FakeResponse::exit(255), 1),
    ] {
        let (owner, web, host, mut site) = Box::pin(lost_answer(&app)).await?;
        // The setup closed the login, so only the reserved name is left of it.
        update!(site {
            database_login_unsure: false,
            database_network: None::<String>,
        })
        .await?;
        site.databases().delete().await?;
        kept_databases::remember(host.id, &site).await?;
        let runner = FakeRemote::new().install(&app);
        runner.on_key("database.exists", answer);
        Box::pin(remove(&app, &owner, &web)).await?;
        assert_eq!(runner.keys(), ["database.exists"]);
        assert_eq!(kept_databases::names_on(host.id).await?.len(), left);
    }
    Ok(())
}

#[laravel::test]
async fn silence_does_not_bring_back_a_name_beside_its_restore_copy(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let copy = "shop_replaced_20261223_040500";
    let (owner, web, host, mut site) = Box::pin(lost_answer(&app)).await?;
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
    // An earlier try closed the login and heard that only the copy is there.
    update!(site {
        database_login_unsure: false,
        database_network: None::<String>,
    })
    .await?;
    site.databases().delete().await?;
    kept_databases::remember(host.id, &site).await?;
    KeptDatabase::query()
        .filter(KeptDatabase::name.eq("shop"))
        .delete()
        .await?;
    assert_eq!(kept_databases::names_on(host.id).await?, [copy]);
    let runner = FakeRemote::new().install(&app);
    runner.on_key("database.exists", FakeResponse::exit(255));
    Box::pin(remove(&app, &owner, &web)).await?;
    assert_eq!(runner.keys(), ["database.exists"]);
    assert_eq!(kept_databases::names_on(host.id).await?, [copy]);
    Ok(())
}

#[laravel::test]
async fn one_unanswered_question_reserves_both_sites_names(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, web, host, _) = Box::pin(lost_answer(&app)).await?;
    let mut other = Site::factory().create().team_id(web.team_id).server_id(web.id).await?;
    update!(other {
        database: "server",
        database_server_id: Some(host.id),
        database_role: "blog",
        database_login_unsure: true,
    })
    .await?;
    let runner = FakeRemote::new().install(&app);
    runner.on_key("database.exists", FakeResponse::exit(255));
    Box::pin(remove(&app, &owner, &web)).await?;
    let mut names = kept_databases::names_on(host.id).await?;
    names.sort();
    assert_eq!(names, ["blog", "shop"]);
    assert_eq!(runner.keys(), ["database.exists"]);
    Ok(())
}

#[laravel::test]
async fn an_answer_for_the_old_name_cannot_free_the_new_one(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, web, host, site) = Box::pin(lost_answer(&app)).await?;
    let rename = async || {
        update!(Site::query().filter(Site::id.eq(site.id)) { database_role: "shop_2" }).await?;
        Ok(())
    };
    Box::pin(remove_during(&app, &owner, &web, rename)).await?;
    assert_eq!(kept_databases::names_on(host.id).await?, ["shop_2"]);
    Ok(())
}

/// Starts the removal, changes something while the database server is asked, and lets it end.
async fn remove_during(
    app: &Application,
    owner: &User,
    web: &Server,
    change: impl AsyncFnOnce() -> laravel::Result<()>,
) -> laravel::Result<()> {
    let mut remote = FakeRemote::new();
    let paused = remote.pause("database.exists");
    remote
        .install(app)
        .on_key("database.exists", FakeResponse::ok().stdout("false"));
    let mut removal = Box::pin(remove(app, owner, web));
    tokio::select! {
        () = paused.started.notified() => {}
        _ = &mut removal => panic!("removed the server without asking about the database"),
    }
    change().await?;
    paused.resume.notify_one();
    removal.await
}

#[laravel::test]
async fn an_answer_from_before_a_setup_frees_nothing(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, web, host, mut site) = Box::pin(lost_answer(&app)).await?;
    let setup = async || {
        app.travel(1.minutes());
        update!(site {
            database_login_unsure: false
        })
        .await?;
        Ok(())
    };
    Box::pin(remove_during(&app, &owner, &web, setup)).await?;
    assert_eq!(kept_databases::names_on(host.id).await?, ["shop"]);
    Ok(())
}

#[laravel::test]
async fn a_server_that_hangs_does_not_hold_the_removal(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, web, host, _) = Box::pin(lost_answer(&app)).await?;
    let mut remote = FakeRemote::new();
    let paused = remote.pause("database.exists");
    remote.install(&app);
    let mut removal = Box::pin(remove(&app, &owner, &web));
    tokio::select! {
        () = paused.started.notified() => {}
        _ = &mut removal => panic!("removed the server without asking about the database"),
    }
    tokio::time::pause();
    tokio::time::advance(std::time::Duration::from_secs(21)).await;
    tokio::time::resume();
    removal.await?;
    assert_eq!(kept_databases::names_on(host.id).await?, ["shop"]);
    Ok(())
}

#[laravel::test]
async fn a_silent_server_does_not_take_the_answer_of_another(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, web, host, site) = Box::pin(lost_answer(&app)).await?;
    let team = Team::find_or_fail(web.team_id).await?;
    let second = server(&team, ServerRole::Database).await?;
    let mut other = Site::factory().create().team_id(web.team_id).server_id(web.id).await?;
    update!(other {
        database: "server",
        database_server_id: Some(second.id),
        database_role: "blog",
        database_login_unsure: true,
    })
    .await?;
    let runner = FakeRemote::new().install(&app);
    let asks = |name: &'static str| {
        move |cmd: &sokmo_engine::RemoteCommand| {
            let stdin = cmd.stdin.as_deref().unwrap_or_default();
            cmd.key == "database.exists" && String::from_utf8_lossy(stdin).contains(name)
        }
    };
    runner.on(asks("shop"), FakeResponse::exit(255));
    runner.on(asks("blog"), FakeResponse::ok().stdout("false"));
    Box::pin(remove(&app, &owner, &web)).await?;
    assert_eq!(kept_databases::names_on(host.id).await?, [site.database_name()]);
    assert!(kept_databases::names_on(second.id).await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn a_site_of_a_newer_version_stops_the_removal_before_any_server_is_asked(
    app: Application,
) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, web, _, site) = Box::pin(lost_answer(&app)).await?;
    let id = site.id.cast_signed();
    laravel::db::query!("UPDATE sites SET runtime = 'future' WHERE id = {id}")
        .update()
        .await?;
    let runner = FakeRemote::new().install(&app);
    app.delete(format!("/servers/{}", web.public_id))
        .signed_in_as(&owner)
        .json(json!({"confirmation": web.name, "logins": []}))
        .await
        .assert_invalid_messages(&[(
            "server",
            "Sokmo cannot read the language of a site on this server. Update Sokmo before removing the server.",
        )]);
    assert!(runner.keys().is_empty());
    Ok(())
}
