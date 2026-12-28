//! What can read or replace shared/.env while an app restarts.

use crate::site_changes::{NEW, OLD, shop_with_agent};
use crate::site_setup_job::{NEW_URL, live_with_remote_database, stdin};
use crate::support::{self, SignsIn as _};
use app::jobs::SetUpSite;
use app::models::{DomainChangeState, SetupStatus, Site, SiteStatus, User};
use laravel::model::update;
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use sokmo_engine::{ENV_UNCHANGED, FakeHealth, FakeHealthChecker, FakeResponse};

async fn switch(app: &Application, owner: &User, site: &Site) -> laravel::Result<()> {
    app.post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(owner)
        .json(json!({"key": "DATABASE_URL", "value": NEW_URL}))
        .await
        .assert_redirect();
    Box::pin(app.job(support::environment_job(site).await?).into_future())
        .await
        .assert_succeeded();
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn a_lost_restart_with_the_old_address_keeps_the_change_open(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live_with_remote_database(&team).await?;
    let runner = support::FakeRemote::new()
        .with_health(FakeHealthChecker::always(500))
        .install(&app);
    let first = std::sync::atomic::AtomicBool::new(true);
    runner.on(
        move |command| command.key == "site.restart" && !first.swap(false, std::sync::atomic::Ordering::Relaxed),
        FakeResponse::exit(255),
    );
    switch(&app, &owner, &site).await?;
    let history = runner.history();
    assert_eq!(history[5].key, "site.restart");
    assert!(stdin(&history[4]).contains(support::DATABASE_URL));
    let mut failed = Site::find_or_fail(site.id).await?;
    assert!(
        !failed.database_switch_open,
        "a setup would write the new address again"
    );
    assert!(failed.pending_database_url.as_deref().is_some_and(|url| url == NEW_URL));
    assert!(
        failed
            .environment
            .as_deref()
            .is_some_and(|text| text.contains(support::DATABASE_URL))
    );
    assert_eq!(failed.environment_changes.0, ["DATABASE_URL"]);
    assert_eq!(failed.database_server_id, site.database_server_id);
    assert!(
        failed
            .environment_error
            .as_deref()
            .is_some_and(|said| said.contains("may still use"))
    );
    let remote = support::FakeRemote::new();
    let web = app::models::Server::find_or_fail(site.server_id).await?;
    let connection = app::services::remote::Remote::connect(&remote, &web).await?;
    app::actions::environments::push(&connection, &mut failed).await?;
    assert!(stdin(&remote.runner.history()[1]).contains(support::DATABASE_URL));
    app.post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(&owner)
        .json(json!({"key": "REGION", "value": "west"}))
        .await
        .assert_invalid(&["key"]);
    Ok(())
}

#[laravel::test]
async fn an_unchanged_file_closes_the_switch_together_with_its_key(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live_with_remote_database(&team).await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("site.env", FakeResponse::exit(1).stderr(ENV_UNCHANGED));
    let db = laravel::db::default_connection()?;
    db.query(
        "CREATE FUNCTION refuse_separate_close() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN RAISE EXCEPTION 'could not save the close alone'; END $$",
    )
    .statement()
    .await?;
    db.query(
        "CREATE TRIGGER refuse_separate_close BEFORE UPDATE ON sites FOR EACH ROW
         WHEN (OLD.database_switch_open AND NOT NEW.database_switch_open
               AND NEW.environment_changes @> '[\"DATABASE_URL\"]'::jsonb)
         EXECUTE FUNCTION refuse_separate_close()",
    )
    .statement()
    .await?;
    switch(&app, &owner, &site).await?;
    let mut failed = Site::find_or_fail(site.id).await?;
    assert!(failed.environment_error.is_some());
    assert!(!failed.database_switch_open && failed.environment_changes.is_empty());
    assert!(failed.pending_database_url.is_some(), "an explicit retry still works");

    let remote = support::FakeRemote::new();
    let web = app::models::Server::find_or_fail(site.server_id).await?;
    let connection = app::services::remote::Remote::connect(&remote, &web).await?;
    app::actions::environments::push(&connection, &mut failed).await?;
    assert!(stdin(&remote.runner.history()[1]).contains(support::DATABASE_URL));
    Ok(())
}

#[laravel::test]
async fn a_lost_apply_answer_still_puts_the_old_domain_and_environment_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop_with_agent(&app, vec![FakeHealth::Status(200)], "0.13.0").await?;
    shop.with_names(&[NEW], &[]).await?;
    shop.make_main(&app, NEW, "serve", true).await.assert_redirect();
    shop.runner.on(
        |command| command.key == "site.apply" && stdin(command).contains(&format!(r#""domain":"{NEW}""#)),
        FakeResponse::exit(255),
    );

    let change = shop.run(&app).await?;
    assert_eq!(change.state, DomainChangeState::Failed);
    let site = shop.fresh().await?;
    assert_eq!((site.domain.as_str(), site.setup_status), (OLD, SetupStatus::Ok));
    assert!(site.setup_error.is_none());
    assert_eq!(site.environment.as_deref(), shop.site.environment.as_deref());
    let written = shop.sent("site.env");
    assert_eq!(written.len(), 2);
    assert!(written[0].contains(&format!("APP_URL=https://{NEW}")));
    assert_eq!(&written[1], site.environment.as_deref().unwrap());
    let applied = shop.sent("site.apply");
    assert_eq!(applied.len(), 2);
    assert!(applied[1].contains(&format!(r#""domain":"{OLD}""#)));
    let turn = laravel::cache::lock(&format!("site:restart:{}", site.id), 1.minutes())?;
    assert!(!turn.acquire().await?, "the first apply may still run");
    app.travel(481.seconds());
    assert!(turn.acquire().await?);
    Ok(())
}

#[laravel::test]
async fn a_main_domain_change_holds_the_turn_while_writing_and_applying_both_names(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop_with_agent(&app, vec![FakeHealth::Status(200)], "0.13.0").await?;
    shop.with_names(&[NEW], &[]).await?;
    shop.make_main(&app, NEW, "serve", true).await.assert_redirect();
    let mut remote = support::FakeRemote::new().with_health(FakeHealthChecker::always(400));
    let pause = remote.pause("site.env");
    let runner = remote.install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.13.0 protocol 1 configured"),
    );
    let turn = laravel::cache::lock(&format!("site:restart:{}", shop.site.id), 1.minutes())?;
    let mut change = Box::pin(shop.run(&app));
    for first in [true, false] {
        tokio::select! {
            _ = &mut change => panic!("the domain change missed a write"),
            () = pause.started.notified() => {}
        }
        assert!(!turn.acquire().await?, "another restart could read a different APP_URL");
        if first {
            app.travel(481.seconds());
            assert!(turn.acquire().await?, "the change took more than eight minutes");
            turn.release().await?;
        }
        pause.resume.notify_one();
    }
    assert_eq!(change.await?.state, DomainChangeState::Failed);
    assert_eq!(runner.keys().iter().filter(|key| *key == "site.apply").count(), 2);
    assert!(turn.acquire().await?);
    Ok(())
}

#[laravel::test]
async fn live_setup_holds_the_turn_until_a_lost_write_has_ended(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop_with_agent(&app, vec![FakeHealth::Status(200)], "0.13.0").await?;
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("site.apply");
    let runner = remote.install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.13.0 protocol 1 configured"),
    );
    runner.on_key("site.env", FakeResponse::exit(255));
    let turn = laravel::cache::lock(&format!("site:restart:{}", shop.site.id), 1.minutes())?;
    let mut setup = Box::pin(
        app.job(SetUpSite {
            site: shop.site.clone(),
        })
        .into_future(),
    );
    tokio::select! {
        _ = &mut setup => panic!("the setup did not apply the site"),
        () = pause.started.notified() => {}
    }
    assert!(!turn.acquire().await?);
    app.travel(481.seconds());
    assert!(turn.acquire().await?, "the setup took more than eight minutes");
    turn.release().await?;
    pause.resume.notify_one();
    setup.await.assert_succeeded();
    assert!(runner.keys().contains(&"site.env".to_owned()));
    assert!(!turn.acquire().await?, "the server can still be writing");
    app.travel(91.seconds());
    assert!(turn.acquire().await?);
    Ok(())
}

#[laravel::test]
async fn retrying_the_first_setup_needs_no_restart_turn(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let mut site = Site::factory().create().await?;
    update!(site {
        status: SiteStatus::Waiting,
        setup_status: SetupStatus::Failed,
        database: "none",
    })
    .await?;
    let turn = laravel::cache::lock(&format!("site:restart:{}", site.id), 8.minutes())?;
    assert!(turn.acquire().await?);
    let setup = app.job(SetUpSite { site: site.clone() }).into_future();
    tokio::time::timeout(std::time::Duration::from_secs(5), Box::pin(setup))
        .await?
        .assert_succeeded();
    assert_eq!(Site::find_or_fail(site.id).await?.setup_status, SetupStatus::Ok);
    assert!(runner.keys().contains(&"site.env".to_owned()));
    assert!(turn.release().await?);
    Ok(())
}

#[laravel::test]
async fn live_setup_without_an_agent_renews_before_restarting_units(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site { database: "none" }).await?;
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("site.directories");
    let runner = remote.install(&app);
    runner.on_key("site.units", FakeResponse::exit(255));
    let turn = laravel::cache::lock(&format!("site:restart:{}", site.id), 1.minutes())?;
    let mut setup = Box::pin(app.job(SetUpSite { site: site.clone() }).into_future());
    tokio::select! {
        _ = &mut setup => panic!("the setup did not start the site plan"),
        () = pause.started.notified() => {}
    }
    app.travel(7.minutes());
    pause.resume.notify_one();
    setup.await.assert_succeeded();
    assert_eq!(Site::find_or_fail(site.id).await?.setup_status, SetupStatus::Failed);
    assert!(runner.keys().contains(&"site.units".to_owned()));
    app.travel(2.minutes());
    assert!(!turn.acquire().await?, "the restart may still run");
    app.travel(361.seconds());
    assert!(turn.acquire().await?);
    Ok(())
}
