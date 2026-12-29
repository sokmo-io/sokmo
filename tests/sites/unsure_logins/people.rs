use super::*;
use crate::support::SignsIn as _;
use app::http::resources::{AuditDetail, DiaryEntry};
use app::models::{BackupRestore, RestoreStatus};

async fn rows(shop: &Shop, app: &Application) -> Value {
    let page = app
        .get(format!("/sites/{}/database", shop.site.public_id))
        .acting_as(&shop.owner)
        .await;
    page.assert_inertia().prop("database_logins").unwrap()["logins"].clone()
}

async fn gone(site: &Site) -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::target.eq(&site.domain) & AuditLog::action.eq("site.database_login.gone"))
        .get()
        .await
}

#[laravel::test]
async fn a_lost_answer_leaves_reports_for_its_owner_to_remove_and_replace(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    runner.on_key(
        "db.copies",
        FakeResponse::ok().stdout(r#"{"live":true,"copies":[],"logins":[]}"#),
    );
    let login = database_server(&runner);
    let shop = Box::pin(ready_shop(&app, "public")).await?;
    Box::pin(stop_a_removal(&app, &login, &shop, true)).await?;
    let mut site = shop.set_up(&app).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok);
    let listed = rows(&shop, &app).await;
    assert_eq!(listed[0]["ready"], false);
    assert_eq!(listed[0]["problem"], "gone");
    assert!(!runner.keys().iter().any(|key| key.starts_with("database.login.")));
    let entries = gone(&site).await?;
    assert_eq!(entries.len(), 1);
    let detail = AuditDetail::of(&entries[0], true).unwrap();
    let lines = DiaryEntry::for_team(site.team_id, entries, true).await?;
    assert!(lines[0].text.contains("Reports") && lines[0].text.contains("gone"));
    assert_eq!(detail.words.as_ref(), Some(&lines[0].text));

    update!(site {
        database_login_unsure: true
    })
    .await?;
    assert_eq!(shop.set_up(&app).await?.setup_status, SetupStatus::Ok);
    assert_eq!(gone(&site).await?.len(), 1);

    let path = format!("/sites/{}/database/logins", site.public_id);
    app.delete(format!("{path}/{}", listed[0]["id"].as_str().unwrap()))
        .signed_in_as(&shop.owner)
        .await
        .assert_redirect();
    app.post(path)
        .signed_in_as(&shop.owner)
        .json(json!({"label": "Reports", "access": "read"}))
        .await
        .assert_ok();
    let again = rows(&shop, &app).await;
    assert_eq!(again[0]["username"], "shop_reports");
    assert_ne!(again[0]["id"], listed[0]["id"]);
    assert_eq!(again[0]["ready"], true);
    Ok(())
}

#[laravel::test]
async fn reports_stays_ready_when_closing_never_reached_the_server(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    runner.on_key(
        "db.copies",
        FakeResponse::ok().stdout(r#"{"live":true,"copies":[],"logins":["shop_reports"]}"#),
    );
    let login = database_server(&runner);
    let shop = Box::pin(ready_shop(&app, "public")).await?;
    login.lock().unwrap().failing = vec!["database.revoke"];
    Box::pin(ask_and_remove(&app, &shop.owner, &shop.site, false)).await?;
    assert!(login.lock().unwrap().password.is_some());
    login.lock().unwrap().failing.clear();
    let before = runner.keys().len();
    let site = shop.set_up(&app).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok);
    assert!(runner.keys()[before..].iter().any(|key| key == "db.copies"));
    assert_eq!(rows(&shop, &app).await[0]["ready"], true);
    assert!(gone(&site).await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn only_a_complete_answer_can_say_that_reports_is_gone(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for answer in [
        FakeResponse::ok().stdout(r#"{"live":true,"copies":[]}"#),
        FakeResponse::ok().stdout(r#"{"live":true,"copies":[],"logins":["other_reports"]}"#),
        FakeResponse::exit(255).stdout(r#"{"live":true,"copies":[],"logins":[]}"#),
    ] {
        let runner = FakeRemote::new().install(&app);
        runner.on_key("db.copies", answer);
        let login = database_server(&runner);
        let shop = Box::pin(ready_shop(&app, "private")).await?;
        Box::pin(stop_a_removal(&app, &login, &shop, true)).await?;
        let site = shop.set_up(&app).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok);
        let listed = rows(&shop, &app).await;
        assert_eq!(listed[0]["ready"], false);
        assert_eq!(listed[0]["problem"], "unconfirmed");
        assert!(gone(&site).await?.is_empty());
        site.delete().await?;
    }
    Ok(())
}

#[laravel::test]
async fn a_late_answer_cannot_mark_a_replacement_with_the_same_name(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let login = database_server(&FakeRemote::new().install(&app));
    let shop = Box::pin(ready_shop(&app, "public")).await?;
    Box::pin(stop_a_removal(&app, &login, &shop, true)).await?;
    let mut remote = FakeRemote::new();
    let pause = remote.pause("db.copies");
    let runner = remote.install(&app);
    runner.on_key(
        "db.copies",
        FakeResponse::ok().stdout(r#"{"live":true,"copies":[],"logins":[]}"#),
    );
    database_server(&runner);
    let meanwhile = async {
        pause.started.notified().await;
        let old = SiteDatabaseLogin::query().first_or_fail().await?;
        old.delete().await?;
        create!(SiteDatabaseLogin {
            site_id: shop.site.id,
            label: "Reports",
            username: "shop_reports",
            access: LoginAccess::Write,
            ready_at: laravel::now(),
        })
        .await?;
        pause.resume.notify_one();
        Ok::<_, laravel::Error>(())
    };
    let (site, changed) = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        tokio::join!(Box::pin(shop.set_up(&app)), Box::pin(meanwhile))
    })
    .await
    .expect("setup never asked about logins");
    changed?;
    let site = site?;
    assert_eq!(site.setup_status, SetupStatus::Ok);
    assert_eq!(rows(&shop, &app).await[0]["ready"], true);
    assert!(gone(&site).await?.is_empty());
    Ok(())
}

const PRESENT: &str = r#"{"live":true,"copies":[],"logins":["shop_reports"]}"#;
const ABSENT: &str = r#"{"live":true,"copies":[],"logins":[]}"#;

fn checks(runner: &FakeRunner) -> usize {
    runner.keys().iter().filter(|key| *key == "db.copies").count()
}

#[laravel::test]
async fn a_later_setup_retries_only_while_a_login_needs_an_answer(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let login = database_server(&runner);
    let shop = Box::pin(ready_shop(&app, "private")).await?;
    Box::pin(stop_a_removal(&app, &login, &shop, true)).await?;
    let site = shop.set_up(&app).await?;
    assert!(!site.database_login_unsure);
    assert_eq!(rows(&shop, &app).await[0]["problem"], "unconfirmed");

    let before = checks(&runner);
    runner
        .forget_answers()
        .on_key("db.copies", FakeResponse::ok().stdout(PRESENT));
    // The same server as before: it still has the login of the app.
    let kept = std::mem::take(&mut *login.lock().unwrap());
    *database_server(&runner).lock().unwrap() = kept;
    assert_eq!(shop.set_up(&app).await?.setup_status, SetupStatus::Ok);
    assert_eq!(rows(&shop, &app).await[0]["ready"], true);
    assert_eq!(shop.set_up(&app).await?.setup_status, SetupStatus::Ok);
    assert_eq!(checks(&runner), before + 1);
    Ok(())
}

#[laravel::test]
async fn losing_another_answer_does_not_lose_the_first_gone_or_repeat_its_diary_line(
    app: Application,
) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    runner.on_key("db.copies", FakeResponse::ok().stdout(ABSENT));
    let login = database_server(&runner);
    let shop = Box::pin(ready_shop(&app, "private")).await?;
    Box::pin(stop_a_removal(&app, &login, &shop, true)).await?;
    let mut site = shop.set_up(&app).await?;
    assert_eq!(gone(&site).await?.len(), 1);
    for answer in [FakeResponse::exit(255), FakeResponse::ok().stdout(ABSENT)] {
        runner.forget_answers().on_key("db.copies", answer);
        database_server(&runner);
        update!(site {
            database_login_unsure: true
        })
        .await?;
        site = shop.set_up(&app).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok);
        assert_eq!(rows(&shop, &app).await[0]["problem"], "gone");
        assert_eq!(gone(&site).await?.len(), 1);
    }
    Ok(())
}

#[laravel::test]
async fn a_busy_login_lock_defers_the_question_and_never_decides_setup(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    runner.on_key("db.copies", FakeResponse::ok().stdout(ABSENT));
    let login = database_server(&runner);
    let shop = Box::pin(ready_shop(&app, "private")).await?;
    Box::pin(stop_a_removal(&app, &login, &shop, true)).await?;
    let before = checks(&runner);
    let turn = laravel::cache::lock(&format!("site:logins:{}", shop.site.id), 15.minutes())?;
    assert!(turn.acquire().await?);
    let site = shop.set_up(&app).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok);
    let listed = rows(&shop, &app).await;
    assert_eq!(listed[0]["problem"], "unconfirmed");
    let path = check_path(&shop, &listed);
    app.post(&path)
        .acting_as(&shop.owner)
        .await
        .assert_invalid_messages(&[("login", "Try again in a moment")]);
    assert_eq!(checks(&runner), before);
    assert!(gone(&site).await?.is_empty());
    turn.release().await?;
    let back = app.post(path).acting_as(&shop.owner).await;
    back.assert_redirect();
    let page = app
        .get(format!("/sites/{}/database", site.public_id))
        .acting_as(&shop.owner)
        .with_cookies_from(&back)
        .await;
    page.assert_inertia()
        .flash("success", "The login for Reports is gone. Remove it and add it again.");
    assert_eq!(rows(&shop, &app).await[0]["problem"], "gone");
    assert_eq!(gone(&site).await?.len(), 1);
    Ok(())
}

fn check_path(shop: &Shop, listed: &Value) -> String {
    format!(
        "/sites/{}/database/logins/{}/check",
        shop.site.public_id,
        listed[0]["id"].as_str().unwrap()
    )
}

#[laravel::test]
async fn a_login_that_cannot_be_read_does_not_leave_setup_running(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let login = database_server(&runner);
    let shop = Box::pin(ready_shop(&app, "private")).await?;
    Box::pin(stop_a_removal(&app, &login, &shop, true)).await?;
    let db = laravel::db::default_connection()?;
    db.query("UPDATE site_database_logins SET access = 'unknown'")
        .statement()
        .await?;
    let site = shop.set_up(&app).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok);
    assert!(site.setup_started_at.is_none());
    assert!(!site.database_login_unsure);
    db.query("UPDATE site_database_logins SET access = 'read'")
        .statement()
        .await?;
    assert_eq!(rows(&shop, &app).await[0]["problem"], "unconfirmed");
    Ok(())
}

#[laravel::test]
async fn only_a_finished_login_waits_for_confirmation_before_setup(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let login = database_server(&runner);
    let shop = Box::pin(ready_shop(&app, "private")).await?;
    create!(SiteDatabaseLogin {
        site_id: shop.site.id,
        label: "Tool",
        username: "shop_tool",
        access: LoginAccess::Read,
    })
    .await?;
    Box::pin(stop_a_removal(&app, &login, &shop, true)).await?;
    let page = app
        .get(format!("/sites/{}/database", shop.site.public_id))
        .acting_as(&shop.owner)
        .await;
    let card = page.assert_inertia().prop("database_logins").unwrap().clone();
    let listed = &card["logins"];
    assert_eq!(listed[0]["problem"], "unconfirmed");
    assert_eq!(listed[1]["ready"], false);
    assert!(listed[1]["problem"].is_null());
    assert_eq!(card["needs_setup"], true);
    let before = checks(&runner);
    app.post(check_path(&shop, listed))
        .acting_as(&shop.owner)
        .await
        .assert_invalid(&["login"]);
    assert_eq!(checks(&runner), before);
    // Somebody must lose their access now, not after the next setup.
    app.delete(format!(
        "/sites/{}/database/logins/{}",
        shop.site.public_id,
        listed[1]["id"].as_str().unwrap()
    ))
    .signed_in_as(&shop.owner)
    .await
    .assert_redirect()
    .assert_valid(&["login"]);
    assert_eq!(rows(&shop, &app).await.as_array().unwrap().len(), 1);

    let mut site = shop.site.fresh().await?.unwrap();
    update!(site { removal_begun: true }).await?;
    app.get(format!("/sites/{}/database", site.public_id))
        .acting_as(&shop.owner)
        .await
        .assert_inertia()
        .equals("database_logins", Value::Null);
    app.post(check_path(&shop, listed))
        .acting_as(&shop.owner)
        .await
        .assert_invalid_messages(&[("login", Site::FINISH_REMOVAL)]);
    assert_eq!(checks(&runner), before);
    Ok(())
}

#[laravel::test]
async fn checking_again_explains_an_old_agent_then_confirms_the_login_and_records_who_asked(
    app: Application,
) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let login = database_server(&runner);
    let shop = Box::pin(ready_shop(&app, "private")).await?;
    Box::pin(stop_a_removal(&app, &login, &shop, true)).await?;
    let site = shop.set_up(&app).await?;
    let path = check_path(&shop, &rows(&shop, &app).await);
    let check = async || {
        let back = app.post(&path).acting_as(&shop.owner).await;
        back.assert_redirect();
        let page = app
            .get(format!("/sites/{}/database", site.public_id))
            .acting_as(&shop.owner)
            .with_cookies_from(&back)
            .await;
        page.assert_inertia().page().flash.clone()
    };
    let told = check().await;
    assert!(
        told["error"]
            .as_str()
            .unwrap()
            .contains("Update the agent on the server page.")
    );
    assert_eq!(rows(&shop, &app).await[0]["problem"], "unconfirmed");
    runner
        .forget_answers()
        .on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.21.0 protocol 1 configured"),
        )
        .on_key("db.copies", FakeResponse::exit(255).stdout(ABSENT));
    assert_eq!(
        check().await["error"],
        "The server did not confirm the login for Reports. Try again in a moment."
    );
    assert_eq!(rows(&shop, &app).await[0]["problem"], "unconfirmed");
    assert!(gone(&site).await?.is_empty());
    runner
        .forget_answers()
        .on_key("db.copies", FakeResponse::ok().stdout(PRESENT));

    // The names of the databases change now. Once nobody knows how that ended, the logins can still be checked.
    let mut switch = create!(BackupRestore {
        team_id: site.team_id,
        site_id: Some(site.id),
        server_id: Some(site.server_id),
        site_name: &site.name,
        domain: &site.domain,
        database_name: "shop",
        restored_name: "shop_restored",
        actor: "Ada",
        status: RestoreStatus::Switching,
        backup_at: laravel::now().timestamp(),
        backup_bytes: 1_i64,
    })
    .await?;
    app.post(&path).acting_as(&shop.owner).await.assert_invalid(&["login"]);
    update!(switch {
        error: Some("web-1 has lost its record of this job.")
    })
    .await?;
    assert_eq!(check().await["success"], "The server confirmed the login for Reports.");
    assert_eq!(rows(&shop, &app).await[0]["ready"], true);
    let entries = AuditLog::query()
        .filter(AuditLog::action.eq("site.database_login.check"))
        .order_by(AuditLog::id)
        .get()
        .await?;
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].result, "failed");
    assert_eq!(entries[1].result, "failed");
    assert_eq!(entries[2].result, "succeeded");
    assert_eq!(entries[2].actor_name, shop.owner.name);
    assert!(
        AuditDetail::of(&entries[2], true)
            .unwrap()
            .words
            .unwrap()
            .contains("Reports")
    );
    let lines = DiaryEntry::for_team(site.team_id, entries, true).await?;
    assert!(lines.iter().all(|line| line.text.contains("Reports")));
    let before = checks(&runner);
    app.post(&path).acting_as(&shop.owner).await.assert_invalid(&["login"]);
    assert_eq!(checks(&runner), before);
    Ok(())
}
