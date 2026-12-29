use super::*;
use crate::support::SignsIn as _;
use app::actions::database_passwords;

fn key_from(runner: &FakeRunner, nth: usize, answer: FakeResponse) {
    let looks = AtomicUsize::new(0);
    runner.on(
        move |command| command.key == "site.app_key" && looks.fetch_add(1, Ordering::Relaxed) + 1 >= nth,
        answer,
    );
}

fn retry(site: &Site, change: &SitePasswordChange) -> String {
    format!("/sites/{}/database/password/{}/retry", site.public_id, change.id)
}

fn no_secrets(text: &str, new: &str) {
    for value in [OLD, new, "abc#note", "other-key", "private-output", "postgres://"] {
        assert!(!text.contains(value));
    }
}

async fn still_open(site: &Site, new: &str) -> laravel::Result<()> {
    let open = change(site).await?;
    assert_eq!(open.state, PasswordChangeState::Undoing);
    assert!(open.finished_at.is_none() && !open.holds_site && open.claim_id.is_none());
    assert!(open.password.as_deref().is_some_and(|password| password == new));
    let site = Site::find_or_fail(site.id).await?;
    assert!(site.environment_pending_at.is_none() && !site.environment_claimed);
    assert!(site.environment.as_deref().unwrap().contains(OLD));
    no_secrets(open.error.as_deref().unwrap(), new);
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn a_bad_line_keeps_both_passwords_until_one_press_puts_the_old_one_back(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, site) = live().await?;
    hears_of_trouble(site.team_id).await?;
    let runner = support::FakeRemote::new()
        .with_health(FakeHealthChecker::new([200, 503].map(FakeHealth::Status)))
        .install(&app);
    agent(&runner, "0.15.0");
    takes_it(&runner);
    key_from(&runner, 4, FakeResponse::ok().stdout("4:APP_KEY=abc#note"));
    let (first, new) = asked(&app, &owner, &site).await?;
    run(&app, &first).await;
    still_open(&site, &new).await?;
    assert_places(&runner, &new);
    press(&app, &owner, &site).await.assert_invalid(&["password"]);

    let path = format!("/sites/{}/database", site.public_id);
    let page = support::assert_page_hides(&app, &owner, &path, &[&new, OLD, "abc#note", "postgres://"]).await;
    let shown = &page.json()["props"]["database_login_change"];
    assert_eq!(shown["waiting"], true);
    assert_eq!(shown["repair"], true);
    let notice = Delivery::query().first_or_fail().await?;
    no_secrets(&serde_json::to_string(&notice.message)?, &new);
    for text in [shown["error"].as_str().unwrap(), &notice.message.text] {
        assert!(text.contains("APP_KEY line 4") && text.contains("APP_KEY=value") && text.contains("then try again"));
        assert!(text.starts_with("The app may be without its database. "));
    }

    app.travel(29.minutes());
    database_passwords::move_along().await?;
    queue.assert_pushed_times::<ChangeDatabasePassword>(1);
    app.travel(1.minute());
    database_passwords::move_along().await?;
    queue.assert_pushed_times::<ChangeDatabasePassword>(2);
    run(&app, &first).await;
    assert_eq!(Delivery::query().count().await?, 1);
    assert_eq!(runner.keys().iter().filter(|key| *key == "site.env").count(), 2);
    assert_eq!(runner.keys().iter().filter(|key| *key == SWITCH).count(), 1);
    still_open(&site, &new).await?;

    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    takes_it(&runner);
    key_from(&runner, 1, FakeResponse::ok().stdout("4:APP_KEY=kept"));
    for _ in 0..2 {
        app.post(retry(&site, &first))
            .signed_in_as(&owner)
            .await
            .assert_redirect();
    }
    queue.assert_pushed_times::<ChangeDatabasePassword>(3);
    run(&app, &first).await;
    assert_places(&runner, OLD);
    assert_kept(&site, "The old password is back, and the app works with it.").await?;
    let entries = diary(&site).await?;
    let raw = serde_json::to_string(&entries)?;
    no_secrets(&raw, &new);
    assert!(!raw.contains("line 4"));
    let lines = DiaryEntry::for_team(site.team_id, entries, true).await?;
    no_secrets(&serde_json::to_string(&lines)?, &new);
    assert_eq!(Delivery::query().count().await?, 1);
    Ok(())
}

#[laravel::test]
async fn each_new_repair_gets_one_alert_and_a_slow_retry_can_finish(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, site) = live().await?;
    hears_of_trouble(site.team_id).await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    runner.on_key(SWITCH, FakeResponse::exit(255));
    let (first, new) = asked(&app, &owner, &site).await?;
    run(&app, &first).await;
    assert_eq!(Delivery::query().count().await?, 1);

    let mut long = FakeResponse::ok().stdout("4:APP_KEY=private-output");
    long.output[0].cut = true;
    let several = FakeResponse::ok()
        .stdout("3:APP_KEY=kept")
        .stdout("7:APP_KEY=other-key");
    for (answer, words, count) in [
        (several, "line 7", 2),
        (long, "too long", 3),
        (
            FakeResponse::exit(4).stderr("private-output"),
            "Check who owns shared/.env",
            4,
        ),
    ] {
        let runner = support::FakeRemote::new().install(&app);
        agent(&runner, "0.15.0");
        key_from(&runner, 1, answer);
        for _ in 0..2 {
            app.travel(31.minutes());
            run(&app, &first).await;
            still_open(&site, &new).await?;
            assert!(change(&site).await?.error.unwrap().contains(words));
            assert_eq!(Delivery::query().count().await?, count);
        }
        assert!(!runner.keys().iter().any(|key| key == "site.env" || key == SWITCH));
    }
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    takes_it(&runner);
    app.travel(31.minutes());
    run(&app, &first).await;
    assert_places(&runner, OLD);
    assert_kept(&site, "The old password is back").await
}

#[laravel::test]
async fn sudo_refusal_before_a_password_change_names_the_site_user(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    runner.on_key("site.app_key", FakeResponse::exit(1).stderr("private-output"));
    let (first, new) = asked(&app, &owner, &site).await?;
    run(&app, &first).await;
    assert_kept(&site, "Sokmo could not act as the user of this site.").await?;
    no_secrets(&change(&site).await?.error.unwrap(), &new);
    Ok(())
}

#[laravel::test]
async fn uncertain_answers_and_failed_writes_retry_without_a_repair(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for (key, code) in [
        ("site.app_key", 1),
        ("site.app_key", 2),
        ("site.app_key", 255),
        ("site.app_key", 124),
        ("site.app_key", 99),
        ("site.env", 1),
    ] {
        let (owner, site) = live().await?;
        let runner = support::FakeRemote::new().install(&app);
        agent(&runner, "0.15.0");
        at_time(&runner, SWITCH, 1, FakeResponse::exit(1));
        let nth = if key == "site.env" { 3 } else { 4 };
        at_time(&runner, key, nth, FakeResponse::exit(code).stderr("private-output"));
        takes_it(&runner);
        let (first, new) = asked(&app, &owner, &site).await?;
        run(&app, &first).await;
        still_open(&site, &new).await?;
        app.travel(1.minute());
        run(&app, &first).await;
        assert_places(&runner, OLD);
        assert_kept(&site, "The old password is back").await?;
    }
    Ok(())
}

#[laravel::test]
async fn only_the_initial_checks_ask_for_a_repair_when_the_way_back_works(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for nth in 1..=3 {
        let (owner, site) = live().await?;
        let runner = support::FakeRemote::new().install(&app);
        agent(&runner, "0.15.0");
        at_time(
            &runner,
            "site.app_key",
            nth,
            FakeResponse::ok().stdout("4:APP_KEY=abc#note"),
        );
        takes_it(&runner);
        let (first, new) = asked(&app, &owner, &site).await?;
        run(&app, &first).await;
        let error = change(&site).await?.error.unwrap();
        if nth == 3 {
            assert_kept(&site, "The old password is back").await?;
            assert!(!error.contains("APP_KEY=value") && !error.contains("try again"));
        } else {
            assert_kept(&site, "APP_KEY line 4").await?;
            assert!(error.contains("APP_KEY=value") && error.contains("then try again"));
        }
        no_secrets(&serde_json::to_string(&diary(&site).await?)?, &new);
        assert!(!runner.history().iter().any(|command| stdin(command).contains(&new)));
    }
    Ok(())
}

#[laravel::test]
async fn retry_checks_the_site_and_never_takes_over_a_live_claim(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, site) = live().await?;
    let (first, _) = asked(&app, &owner, &site).await?;
    let path = retry(&site, &first);
    app.post(&path).json(json!({})).await.assert_status(401);
    let (stranger, _) = support::owner().await?;
    app.post(&path).signed_in_as(&stranger).await.assert_not_found();
    let (viewer, team) = support::member(TeamRole::Viewer).await?;
    let theirs = live_in(&team).await?;
    app.post(retry(&theirs, &first))
        .signed_in_as(&viewer)
        .await
        .assert_forbidden();
    let other = live_in(&Team::find_or_fail(site.team_id).await?).await?;
    app.post(retry(&other, &first))
        .signed_in_as(&owner)
        .await
        .assert_not_found();

    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    runner.on_key(SWITCH, FakeResponse::exit(1));
    key_from(&runner, 4, FakeResponse::ok().stdout("4:APP_KEY=abc#note"));
    run(&app, &first).await;
    let mut open = change(&site).await?;
    let claim = laravel::str::uuid();
    update!(open {
        holds_site: true,
        claim_id: Some(claim)
    })
    .await?;
    app.post(&path).signed_in_as(&owner).await.assert_redirect();
    let still = change(&site).await?;
    assert_eq!((still.claim_id, still.seen_at), (Some(claim), open.seen_at));
    queue.assert_pushed_times::<ChangeDatabasePassword>(1);
    Ok(())
}

async fn stopped_at_line(
    app: &Application,
    owner: &User,
    site: &Site,
) -> laravel::Result<(SitePasswordChange, String)> {
    let runner = support::FakeRemote::new().install(app);
    agent(&runner, "0.15.0");
    runner.on_key(SWITCH, FakeResponse::exit(1));
    key_from(&runner, 4, FakeResponse::ok().stdout("4:APP_KEY=abc#note"));
    let (first, new) = asked(app, owner, site).await?;
    run(app, &first).await;
    still_open(site, &new).await?;
    Ok((first, new))
}

async fn save_other_database(app: &Application, owner: &User, site: &Site, restart: bool) -> laravel::Result<()> {
    app.post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(owner)
        .json(json!({
            "key": "DATABASE_URL",
            "value": "postgres://shop:other@db.example.com/shop",
            "restart": restart,
        }))
        .await
        .assert_redirect();
    app.job(support::environment_job(site).await?).await.assert_succeeded();
    Ok(())
}

async fn apply_environment(app: &Application, owner: &User, site: &Site) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(app);
    agent(&runner, "0.15.0");
    app.post(format!("/sites/{}/environment/apply", site.public_id))
        .signed_in_as(owner)
        .await
        .assert_redirect();
    app.job(support::environment_job(site).await?).await.assert_succeeded();
    assert!(runner.keys().iter().any(|key| key == "site.restart"));
    Ok(())
}

const FINISH_ENVIRONMENT: &str = "The change on the Environment tab is not finished. Finish it there, then try again.";

async fn assert_waits_for_environment(site: &Site, new: &str) -> laravel::Result<()> {
    let open = change(site).await?;
    assert_eq!(open.state, PasswordChangeState::Undoing);
    assert!(open.password.as_deref().is_some_and(|password| password == new));
    assert!(open.finished_at.is_none() && !open.holds_site);
    assert!(open.error.unwrap().ends_with(FINISH_ENVIRONMENT));
    let site = Site::find_or_fail(site.id).await?;
    assert!(site.environment_before.as_deref().unwrap().contains(OLD));
    Ok(())
}

#[laravel::test]
async fn a_new_database_ends_a_repair_only_after_its_environment_is_in_use(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, site) = live().await?;
    hears_of_trouble(site.team_id).await?;
    let (first, new) = stopped_at_line(&app, &owner, &site).await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    save_other_database(&app, &owner, &site, false).await?;
    assert_eq!(Site::find_or_fail(site.id).await?.environment_status(), Some("saved"));
    app.post(retry(&site, &first))
        .signed_in_as(&owner)
        .await
        .assert_redirect();
    run(&app, &first).await;
    assert_waits_for_environment(&site, &new).await?;

    database_passwords::move_along().await?;
    let notice = Delivery::query().order_by(Delivery::id.desc()).first_or_fail().await?;
    assert_eq!(
        notice.message.text,
        format!("{FINISH_ENVIRONMENT} Sokmo tries again every 30 minutes.")
    );

    apply_environment(&app, &owner, &site).await?;
    app.post(retry(&site, &first))
        .signed_in_as(&owner)
        .await
        .assert_redirect();
    run(&app, &first).await;
    let last = change(&site).await?;
    assert_eq!(last.state, PasswordChangeState::Kept);
    assert!(last.password.is_none() && last.finished_at.is_some());
    Ok(())
}

#[laravel::test]
async fn a_failed_push_keeps_both_passwords_even_without_a_key_repair(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    runner.on_key(SWITCH, FakeResponse::exit(255));
    let (first, new) = asked(&app, &owner, &site).await?;
    run(&app, &first).await;

    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    runner.on_key(
        "site.env",
        FakeResponse::exit(1)
            .stderr("private-output No space left on device")
            .stderr(ENV_UNCHANGED),
    );
    save_other_database(&app, &owner, &site, true).await?;
    let error = Site::find_or_fail(site.id).await?.environment_error.unwrap();
    assert!(error.contains("The disk of the server is full.") && !error.contains("private-output"));
    app.travel(1.minute());
    run(&app, &first).await;
    assert_waits_for_environment(&site, &new).await?;

    apply_environment(&app, &owner, &site).await?;
    app.travel(30.minutes());
    run(&app, &first).await;
    let last = change(&site).await?;
    assert_eq!(last.state, PasswordChangeState::Kept);
    assert!(last.password.is_none() && last.finished_at.is_some());
    Ok(())
}

#[laravel::test]
async fn a_repair_survives_a_full_disk_and_different_settings(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, site) = live().await?;
    hears_of_trouble(site.team_id).await?;
    let (first, new) = stopped_at_line(&app, &owner, &site).await?;
    let disk = "The disk of the server is full. Free some space, then try again.";
    for (key, answer, words, count) in [
        (
            "site.env",
            FakeResponse::exit(1).stderr("private-output No space left on device"),
            disk,
            2,
        ),
        (
            "site.env",
            FakeResponse::exit(1).stderr("No space left on device"),
            disk,
            2,
        ),
        (
            "site.app_key",
            FakeResponse::ok().stdout("4:APP_KEY=abc#note"),
            "APP_KEY line 4",
            3,
        ),
        (
            "site.env",
            FakeResponse::exit(1).stderr("No space left on device"),
            disk,
            4,
        ),
    ] {
        let runner = support::FakeRemote::new().install(&app);
        agent(&runner, "0.15.0");
        runner.on_key(key, answer);
        app.travel(30.minutes());
        run(&app, &first).await;
        still_open(&site, &new).await?;
        let error = change(&site).await?.error.unwrap();
        assert!(error.contains(words));
        assert_eq!(error.contains("line 4"), key == "site.app_key");
        assert_eq!(Delivery::query().count().await?, count);
        let notice = Delivery::query().order_by(Delivery::id.desc()).first_or_fail().await?;
        assert!(notice.message.text.contains(words));
        no_secrets(&notice.message.text, &new);
    }
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    runner.on_key("site.env", FakeResponse::exit(6).stderr(ENV_NOT_KNOWN));
    app.travel(30.minutes());
    run(&app, &first).await;
    still_open(&site, &new).await?;
    let error = change(&site).await?.error.unwrap();
    assert!(error.contains("Copy the settings from the server to the Environment tab and save"));
    assert_eq!(Delivery::query().count().await?, 5);
    Ok(())
}

#[laravel::test]
async fn a_failed_repair_alert_is_saved_later_without_another_attempt(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, site) = live().await?;
    hears_of_trouble(site.team_id).await?;
    statement("ALTER TABLE notification_deliveries ADD CONSTRAINT refused CHECK (false) NOT VALID").await?;
    let (_, new) = stopped_at_line(&app, &owner, &site).await?;
    database_passwords::move_along().await?;
    assert!(change(&site).await?.to_tell);
    assert_eq!(Delivery::query().count().await?, 0);
    statement("ALTER TABLE notification_deliveries DROP CONSTRAINT refused").await?;
    for _ in 0..2 {
        database_passwords::move_along().await?;
    }
    still_open(&site, &new).await?;
    assert!(!change(&site).await?.to_tell);
    queue.assert_pushed_times::<ChangeDatabasePassword>(1);
    assert_eq!(Delivery::query().count().await?, 1);
    let alert = Delivery::query().first_or_fail().await?;
    assert!(alert.message.text.contains("APP_KEY line 4"));
    no_secrets(&alert.message.text, &new);
    Ok(())
}

#[laravel::test]
async fn a_retry_during_a_deploy_stays_queued(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, mut site) = live().await?;
    let (first, new) = stopped_at_line(&app, &owner, &site).await?;
    update!(site {
        status: app::models::SiteStatus::Deploying
    })
    .await?;
    app.post(retry(&site, &first))
        .signed_in_as(&owner)
        .await
        .assert_redirect();
    run(&app, &first).await;
    still_open(&site, &new).await?;
    let path = format!("/sites/{}/database", site.public_id);
    let page = support::assert_page_hides(&app, &owner, &path, &[&new, OLD]).await;
    let shown = &page.json()["props"]["database_login_change"];
    assert_eq!(shown["retry_queued"], true);
    assert_eq!(shown["waiting"], false);
    Ok(())
}
