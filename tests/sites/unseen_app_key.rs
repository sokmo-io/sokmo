//! The first deploy makes an app key on the server. When it fails after that, or the server cannot be read, the panel
//! does not know that key, and must not replace it.

use crate::site_changes::{NEW, shop_with_agent};
use crate::site_setup_job::{NEW_URL, live_with_remote_database};
use crate::support;
use crate::support::SignsIn as _;

use std::sync::atomic::{AtomicU32, Ordering};

use app::jobs::{PushEnvironment, SetUpSite};
use app::models::{AccessToken, AuditLog, DomainChangeState, SetupStatus, Site, Team, TokenScope, User};
use laravel::model::update;
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::Value;
use sokmo_engine::{FakeHealth, FakeHealthChecker, FakeResponse, FakeRunner};

const SERVER: &str = "base64:c2VydmVyLXNlcnZlci1zZXJ2ZXItc2VydmVyLTAwMDE=";
const ENTERED: &str = "base64:ZW50ZXJlZC1lbnRlcmVkLWVudGVyZWQtZW50ZXJlZDE=";

/// A site whose first deploy failed after the migrations, and nobody could read what is on the server.
async fn failed_first_deploy(app: &Application) -> laravel::Result<(User, Team, Site)> {
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let (mut site, mut releases) = support::site_with_releases(&team, 1).await?;
    update!(site {
        setup_status: SetupStatus::Ok,
        environment: "APP_NAME=Shop\n",
        current_release_id: None::<u64>,
    })
    .await?;
    support::built_by_run(&mut releases[0], 555).await?;
    support::fails_before_the_switch(app, &site, &releases[0]).await?;
    Ok((user, team, Site::find_or_fail(site.id).await?))
}

/// The server with this line in its `.env`.
fn server_with(app: &Application, line: &str) -> FakeRunner {
    let runner = support::FakeRemote::new().install(app);
    if !line.is_empty() {
        runner.on_key("site.app_key", FakeResponse::ok().stdout(line));
    }
    runner
}

fn server(app: &Application) -> FakeRunner {
    server_with(app, &format!("APP_KEY={SERVER}"))
}

/// What the last command wrote into `.env`.
fn written(runner: &FakeRunner) -> Option<String> {
    let commands = runner.history();
    let write = commands.iter().rev().find(|command| command.key == "site.env")?;
    Some(String::from_utf8(write.stdin.clone()?).unwrap())
}

async fn save(app: &Application, user: &User, site: &Site, input: Value) -> TestResponse {
    app.post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(user)
        .json(input)
        .await
}

fn typed(value: &str) -> Value {
    json!({"key": "APP_KEY", "value": value, "restart": false})
}

/// The answer to the question. It belongs to the key that the site had when it was asked.
fn confirmation(asked: &TestResponse) -> Value {
    asked.assert_status(422).assert_invalid(&["replace_app_key"]);
    let errors = asked.json()["errors"].clone();
    let revision = errors["app_key_revision"][0].clone();
    if revision.is_null() { json!(true) } else { revision }
}

/// The same for a client of the MCP server, which reads it in the sentence.
fn confirmation_in(refused: &Value) -> Value {
    assert_eq!(refused["isError"], true);
    let said = refused.to_string();
    assert!(!said.contains(ENTERED) && !said.contains(SERVER));
    let answer = said.split_once("replace_app_key set to ").expect("what to send").1;
    if answer.starts_with("true") {
        json!(true)
    } else {
        json!(answer[..36])
    }
}

/// Asks first, and then sends the answer with the key.
async fn confirmed(app: &Application, user: &User, site: &Site, value: &str) -> Value {
    let mut input = typed(value);
    input["replace_app_key"] = confirmation(&save(app, user, site, typed(value)).await);
    input
}

async fn import(app: &Application, user: &User, site: &Site, entries: &[(&str, &str)], replace: Value) -> TestResponse {
    let entries: Vec<_> = entries
        .iter()
        .map(|(key, value)| json!({"key": key, "value": value, "expand": false}))
        .collect();
    app.post(format!("/sites/{}/environment/import", site.public_id))
        .signed_in_as(user)
        .json(json!({"entries": entries, "replace_app_key": replace}))
        .await
}

async fn set_env(app: &Application, user: &User, site: &Site, more: Value) -> laravel::Result<Value> {
    let token = AccessToken::issue(user, "env", TokenScope::Admin).await?;
    let mut arguments = json!({"site_id": site.id, "key": "APP_KEY", "value": ENTERED});
    arguments
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "set_env", "arguments": arguments}});
    let answer = app
        .post("/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .token(&token.plain_text)
        .body(body.to_string())
        .await;
    Ok(answer.assert_ok().json()["result"].clone())
}

async fn write(app: &Application, site: &Site) -> laravel::Result<Site> {
    let job: PushEnvironment = support::environment_job(site).await?;
    app.job(job).await.assert_succeeded();
    Site::find_or_fail(site.id).await
}

fn text(site: &Site) -> &str {
    site.environment.as_deref().map(String::as_str).unwrap_or_default()
}

/// Whether the Environment page asks about the key. No key may stand on that page.
async fn asks(app: &Application, user: &User, site: &Site) -> laravel::Result<bool> {
    let path = format!("/sites/{}/environment", site.public_id);
    let page = support::assert_page_hides(app, user, &path, &[SERVER, ENTERED]).await;
    Ok(page.json()["props"]["site"]["app_key_kept"] == true)
}

async fn assert_no_key_in_the_diary() -> laravel::Result<()> {
    let diary = json!(AuditLog::query().get().await?).to_string();
    for key in [SERVER, ENTERED] {
        assert!(!diary.contains(key), "a key is in the Diary");
    }
    Ok(())
}

/// The migrations of that deploy can have encrypted something with a key that nobody knows.
#[laravel::test]
async fn a_key_that_did_not_reach_the_server_is_not_sure_before_the_first_release(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, _, site) = failed_first_deploy(&app).await?;
    save(&app, &user, &site, typed(ENTERED)).await.assert_redirect();
    support::FakeRemote::new().refusing("no route to host").install(&app);
    let site = write(&app, &site).await?;
    assert!(site.environment_error.is_some() && !site.may_be_running());
    app.get(format!("/sites/{}/backups", site.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("backups.app_key", "changing");
    let file = app
        .post(format!("/sites/{}/app-key/file", site.public_id))
        .signed_in_as(&user)
        .json(json!({}))
        .await;
    let file = file.assert_ok().json()["content"].to_string();
    assert!(file.contains("The server may still have the old ones"));
    Ok(())
}

#[laravel::test]
async fn a_deploy_that_fails_after_it_made_the_key_brings_it_to_the_panel(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let (mut site, mut releases) = support::site_with_releases(&team, 1).await?;
    update!(site {
        environment: "APP_NAME=Shop\n",
        current_release_id: None::<u64>,
    })
    .await?;
    support::built_by_run(&mut releases[0], 555).await?;
    let http = std::sync::Arc::new(sokmo_github::FakeHttpClient::new());
    support::github_answers_for_deploy(&http, &releases[0].sha);
    app.swap(app::services::github::GitHub::fake(http));
    let runner = server(&app);
    runner.on_key("deploy.migrate", FakeResponse::exit(1));
    let deployment = app::actions::deployments::deploy(
        &site,
        &releases[0],
        app::models::Trigger::Manual,
        app::actions::deployments::Actor::GitHub,
    )
    .await?;
    app.job(app::jobs::RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();
    let failed = app::models::Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(failed.status, app::models::DeploymentStatus::Failed);
    let site = Site::find_or_fail(site.id).await?;
    assert!(text(&site).contains(SERVER), "the panel does not have the key");
    assert_no_key_in_the_diary().await
}

/// Typed on the page, in a pasted `.env`, and sent by an AI client.
#[laravel::test]
async fn a_key_that_nobody_has_seen_stays_on_the_server(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for way in ["typed", "imported", "mcp"] {
        let (user, _, site) = failed_first_deploy(&app).await?;
        assert!(!text(&site).contains("APP_KEY"));
        match way {
            "typed" => drop(save(&app, &user, &site, typed(ENTERED)).await.assert_redirect()),
            "imported" => {
                let entries = [("APP_KEY", ENTERED), ("APP_TIMEZONE", "Asia/Kuala_Lumpur")];
                import(&app, &user, &site, &entries, Value::Null)
                    .await
                    .assert_redirect();
            }
            _ => assert_ne!(set_env(&app, &user, &site, json!({})).await?["isError"], true),
        }
        let runner = server(&app);
        let site = write(&app, &site).await?;
        let file = written(&runner);
        assert!(
            !file.as_deref().unwrap_or_default().contains(ENTERED),
            "{way}: the server lost its key"
        );
        assert!(text(&site).contains(SERVER) && !text(&site).contains(ENTERED), "{way}");
        assert!(asks(&app, &user, &site).await?, "{way}");
        // The rest of the paste is there already.
        if way == "imported" {
            assert!(file.unwrap().contains("APP_TIMEZONE=Asia/Kuala_Lumpur"));
            assert_eq!(site.environment_status(), Some("saved"));
        } else {
            assert_eq!(site.environment_status(), None, "{way}: nothing of it is new");
        }
    }
    assert_no_key_in_the_diary().await
}

#[laravel::test]
async fn no_key_or_the_same_key_on_the_server_is_no_question(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for line in [
        String::new(),
        "APP_KEY=".to_owned(),
        "APP_KEY=\"\"".to_owned(),
        format!("APP_KEY={ENTERED}"),
        format!("APP_KEY=\"{ENTERED}\""),
        format!("APP_KEY='{ENTERED}'"),
    ] {
        let (user, _, site) = failed_first_deploy(&app).await?;
        save(&app, &user, &site, typed(ENTERED)).await.assert_redirect();
        let runner = server_with(&app, &line);
        let site = write(&app, &site).await?;
        let kind = line.replace(ENTERED, "same");
        assert!(written(&runner).unwrap().contains(ENTERED), "{kind}");
        assert!(text(&site).contains(ENTERED), "{kind}");
        assert_eq!(site.environment_error, None, "{kind}");
        assert!(!asks(&app, &user, &site).await?, "{kind}");
    }
    Ok(())
}

#[laravel::test]
async fn nothing_is_written_while_the_server_does_not_answer(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, _, site) = failed_first_deploy(&app).await?;
    save(&app, &user, &site, typed(ENTERED)).await.assert_redirect();
    let again = async || {
        app.post(format!("/sites/{}/environment/apply", site.public_id))
            .signed_in_as(&user)
            .await
            .assert_redirect();
    };

    support::FakeRemote::new().refusing("no route to host").install(&app);
    let failed = write(&app, &site).await?;
    let said = failed.environment_error.unwrap();
    assert!(said.contains("nothing was written"), "{said}");

    for (answer, words) in [
        (
            FakeResponse::exit(255).stderr("Connection timed out"),
            "because the server did not answer. So that file was not updated",
        ),
        (
            FakeResponse::exit(4).stderr("unreadable"),
            "could not read the APP_KEY in shared/.env, so that file was not updated",
        ),
    ] {
        again().await;
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key("site.app_key", answer);
        let failed = write(&app, &site).await?;
        let said = failed.environment_error.clone().unwrap();
        assert!(said.contains(words), "{said}");
        assert_eq!(runner.keys(), ["site.app_key"]);
        assert!(!asks(&app, &user, &failed).await?);
    }

    // It answers now, and has a key.
    again().await;
    let runner = server(&app);
    let site = write(&app, &site).await?;
    assert!(!written(&runner).unwrap_or_default().contains(ENTERED));
    assert!(asks(&app, &user, &site).await?);
    Ok(())
}

/// The way for a site that was moved in, or whose database came from a copy.
#[laravel::test]
async fn a_known_key_is_replaced_only_after_a_confirmation(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for way in ["typed", "a Config key", "imported", "mcp", "removed first"] {
        let (user, _, mut site) = failed_first_deploy(&app).await?;
        update!(site {
            environment: format!("APP_NAME=Shop\nAPP_KEY={SERVER}\n")
        })
        .await?;
        if way == "a Config key" {
            update!(site {
                environment_config_keys: vec!["APP_KEY".to_owned()]
            })
            .await?;
        }
        let entries = [("APP_KEY", ENTERED)];
        if way == "removed first" {
            let remove = json!({"key": "APP_KEY", "remove": true, "restart": false});
            save(&app, &user, &site, remove).await.assert_redirect();
        }
        match way {
            "typed" | "a Config key" | "removed first" => {
                let confirmed = confirmed(&app, &user, &site, ENTERED).await;
                let same = Site::find_or_fail(site.id).await?;
                assert!(!text(&same).contains(ENTERED), "{way}");
                save(&app, &user, &site, confirmed).await.assert_redirect();
            }
            "imported" => {
                let asked = import(&app, &user, &site, &entries, Value::Null).await;
                import(&app, &user, &site, &entries, confirmation(&asked))
                    .await
                    .assert_redirect();
            }
            _ => {
                let refused = set_env(&app, &user, &site, json!({})).await?;
                let answer = json!({"replace_app_key": confirmation_in(&refused)});
                let done = set_env(&app, &user, &site, answer).await?;
                assert_ne!(done["isError"], true);
            }
        }
        let runner = server(&app);
        let site = write(&app, &site).await?;
        assert!(written(&runner).unwrap().contains(ENTERED), "{way}");
        assert!(text(&site).contains(ENTERED), "{way}");
        assert!(!asks(&app, &user, &site).await?, "{way}");
    }
    assert_no_key_in_the_diary().await
}

#[laravel::test]
async fn the_question_ends_with_a_decision_and_does_not_come_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for decision in ["keep", "replace"] {
        let (user, team, site) = failed_first_deploy(&app).await?;
        save(&app, &user, &site, typed(ENTERED)).await.assert_redirect();
        server(&app);
        let site = write(&app, &site).await?;

        // Another change is no decision.
        let other = json!({"key": "APP_TIMEZONE", "value": "UTC", "restart": false});
        save(&app, &user, &site, other.clone()).await.assert_redirect();
        let site = write(&app, &site).await?;
        assert!(asks(&app, &user, &site).await?);

        let keep = format!("/sites/{}/app-key/keep", site.public_id);
        let viewer = User::factory()
            .recycle(&team)
            .with_role(app::models::TeamRole::Viewer)
            .create()
            .await?;
        app.post(&keep).signed_in_as(&viewer).await.assert_status(403);
        let (stranger, _) = support::owner().await?;
        app.post(&keep).signed_in_as(&stranger).await.assert_status(404);
        assert!(asks(&app, &user, &site).await?);

        let expected = if decision == "keep" {
            app.post(&keep).signed_in_as(&user).await.assert_redirect();
            SERVER
        } else {
            let confirmed = confirmed(&app, &user, &site, ENTERED).await;
            save(&app, &user, &site, confirmed).await.assert_redirect();
            let runner = server(&app);
            write(&app, &site).await?;
            assert!(written(&runner).unwrap().contains(ENTERED));
            ENTERED
        };
        assert!(!asks(&app, &user, &site).await?, "{decision}");
        for value in ["UTC", "Asia/Tokyo"] {
            let mut change = other.clone();
            change["value"] = json!(value);
            save(&app, &user, &site, change).await.assert_redirect();
            let runner = server_with(&app, &format!("APP_KEY={expected}"));
            let site = write(&app, &site).await?;
            assert!(written(&runner).unwrap().contains(expected), "{decision}");
            assert!(!asks(&app, &user, &site).await?, "{decision}");
        }
    }
    assert_no_key_in_the_diary().await
}

/// Nobody is there to answer, so the work goes on with the key of the server.
#[laravel::test]
async fn a_setup_goes_on_with_the_key_of_the_server(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, _, mut site) = failed_first_deploy(&app).await?;
    update!(site {
        setup_status: SetupStatus::Failed
    })
    .await?;
    save(&app, &user, &site, typed(ENTERED)).await.assert_redirect();
    let mut site = Site::find_or_fail(site.id).await?;
    assert!(text(&site).contains(ENTERED));
    update!(site {
        setup_status: SetupStatus::Pending
    })
    .await?;
    let runner = server(&app);
    app.job(SetUpSite { site: site.clone() }).await.assert_succeeded();
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    let file = written(&runner).unwrap();
    assert!(file.contains(SERVER) && !file.contains(ENTERED));
    assert!(text(&site).contains(SERVER));
    assert!(asks(&app, &user, &site).await?);
    Ok(())
}

/// Nobody knows which key the running app has: the file can be newer than its last start.
#[laravel::test]
async fn a_restart_that_was_asked_for_happens_with_either_key(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    for more in [false, true] {
        let (mut site, _) = support::site_with_releases(&team, 1).await?;
        update!(site {
            setup_status: SetupStatus::Ok,
            environment: "APP_NAME=Shop\n",
        })
        .await?;
        if more {
            let other = json!({"key": "APP_TIMEZONE", "value": "UTC", "restart": false});
            save(&app, &user, &site, other).await.assert_redirect();
        }
        let mut input = typed(ENTERED);
        input["restart"] = json!(true);
        save(&app, &user, &site, input).await.assert_redirect();
        let runner = server(&app);
        let site = write(&app, &site).await?;
        assert!(!written(&runner).unwrap_or_default().contains(ENTERED));
        assert!(runner.keys().contains(&"site.restart".to_owned()), "more: {more}");
        assert_eq!(site.environment_status(), more.then_some("applied"));
        assert!(asks(&app, &user, &site).await?);
    }
    Ok(())
}

/// The app cannot read its data with the new key, so somebody put the old one back over SSH.
#[laravel::test]
async fn an_old_key_that_came_back_by_hand_stays(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    for restart in [true, false] {
        let (mut site, _) = support::site_with_releases(&team, 1).await?;
        update!(site {
            setup_status: SetupStatus::Ok,
            environment: format!("APP_KEY={SERVER}\n"),
        })
        .await?;
        let mut replace = confirmed(&app, &user, &site, ENTERED).await;
        replace["restart"] = json!(restart);
        save(&app, &user, &site, replace).await.assert_redirect();
        let runner = server(&app);
        let site = write(&app, &site).await?;
        assert!(written(&runner).unwrap().contains(ENTERED));
        assert_eq!(
            site.environment_status(),
            Some(if restart { "applied" } else { "saved" })
        );

        let runner = server(&app);
        let other = json!({"key": "APP_TIMEZONE", "value": "UTC", "restart": false});
        save(&app, &user, &site, other).await.assert_redirect();
        let site = write(&app, &site).await?;
        let file = written(&runner).unwrap();
        assert!(
            file.contains(SERVER) && file.contains("APP_TIMEZONE=UTC"),
            "restart: {restart}"
        );
        assert!(text(&site).contains(SERVER));
        assert!(asks(&app, &user, &site).await?);
    }
    Ok(())
}

#[laravel::test]
async fn a_new_main_domain_and_a_new_database_go_on_with_the_key_of_the_server(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop_with_agent(&app, vec![FakeHealth::Status(200)], "0.13.0").await?;
    shop.runner
        .on_key("site.app_key", FakeResponse::ok().stdout(format!("APP_KEY={SERVER}")));
    shop.with_names(&[], &[NEW]).await?;
    shop.make_main(&app, NEW, "redirect", true).await.assert_redirect();
    let change = shop.run(&app).await?;
    assert_eq!(change.state, DomainChangeState::Done);
    let site = shop.fresh().await?;
    let sent = shop.sent("site.env").concat();
    assert!(sent.contains(SERVER) && sent.contains(NEW));
    assert!(text(&site).contains(SERVER));
    assert!(asks(&app, &shop.owner, &site).await?);

    let (user, team) = support::owner().await?;
    let site = live_with_remote_database(&team).await?;
    let runner = support::FakeRemote::new()
        .with_health(FakeHealthChecker::always(200))
        .install(&app);
    runner.on_key("site.app_key", FakeResponse::ok().stdout(format!("APP_KEY={SERVER}")));
    let address = json!({"key": "DATABASE_URL", "value": NEW_URL});
    save(&app, &user, &site, address).await.assert_redirect();
    let site = write(&app, &site).await?;
    let sent = written(&runner).unwrap();
    assert!(sent.contains(SERVER) && sent.contains(NEW_URL));
    assert_eq!(
        site.environment_status(),
        Some("applied"),
        "{:?}",
        site.environment_error
    );
    assert!(asks(&app, &user, &site).await?);
    Ok(())
}

/// The preview says what a change does, also before the first release is live.
#[laravel::test]
async fn a_pasted_key_is_held_back_as_soon_as_sokmo_knows_another_one(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, _, mut site) = failed_first_deploy(&app).await?;
    let path = format!("/sites/{}/environment/import/preview", site.public_id);
    let preview = async |value: &str| {
        let response = app
            .post(&path)
            .signed_in_as(&user)
            .json(json!({"entries": [{"key": "APP_KEY", "value": value, "expand": false}]}))
            .await;
        let row = response.assert_ok().json()["keys"][0].clone();
        (
            row["state"].as_str().unwrap_or_default().to_owned(),
            row["hold"].is_string(),
        )
    };
    assert_eq!(preview(ENTERED).await, ("new".to_owned(), false));
    let environment = format!("APP_NAME=Shop\nAPP_KEY={SERVER}\n");
    update!(site { environment }).await?;
    assert_eq!(preview(ENTERED).await, ("changed".to_owned(), true));
    assert_eq!(preview(SERVER).await, ("same".to_owned(), false));

    // Removed here, it is still on the server.
    let remove = json!({"key": "APP_KEY", "remove": true, "restart": false});
    save(&app, &user, &site, remove).await.assert_redirect();
    assert_eq!(preview(ENTERED).await, ("changed".to_owned(), true));
    assert_eq!(preview(SERVER).await, ("new".to_owned(), false));
    Ok(())
}

/// The first look finds no key. Then somebody restores a copy, and its key is there when the write comes.
#[laravel::test]
async fn a_key_that_arrives_between_the_look_and_the_write_stays(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for settles in [true, false] {
        let (user, _, site) = failed_first_deploy(&app).await?;
        save(&app, &user, &site, typed(ENTERED)).await.assert_redirect();
        let runner = support::FakeRemote::new().install(&app);
        let (looks, writes) = (AtomicU32::new(0), AtomicU32::new(0));
        runner.on(
            move |command| command.key == "site.app_key" && looks.fetch_add(1, Ordering::SeqCst) == 0,
            FakeResponse::ok(),
        );
        runner.on_key("site.app_key", FakeResponse::ok().stdout(format!("2:APP_KEY={SERVER}")));
        runner.on(
            move |command| command.key == "site.env" && (writes.fetch_add(1, Ordering::SeqCst) == 0 || !settles),
            FakeResponse::exit(7)
                .stderr("The APP_KEY on the server changed meanwhile. Nothing was written.")
                .stderr(sokmo_engine::ENV_UNCHANGED),
        );
        let site = write(&app, &site).await?;
        if settles {
            assert_eq!(site.environment_error, None);
            assert_eq!(runner.keys(), ["site.app_key", "site.env", "site.app_key", "site.env"]);
            assert!(!written(&runner).unwrap().contains(ENTERED));
        } else {
            let said = site.environment_error.clone().unwrap();
            assert!(said.contains("not updated"), "{said}");
            assert_eq!(runner.keys().iter().filter(|key| *key == "site.env").count(), 3);
        }
        assert!(text(&site).contains(SERVER));
        assert!(asks(&app, &user, &site).await?);
    }
    assert_no_key_in_the_diary().await
}

/// Each of these gives the app the key of the server.
#[laravel::test]
async fn a_key_is_read_as_the_app_reads_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for (line, kind) in [
        (format!("export APP_KEY={SERVER}"), "export"),
        (format!("  APP_KEY = {SERVER}"), "spaces"),
        (format!("APP_KEY={SERVER} # production"), "a comment"),
        (format!("APP_KEY=\"{SERVER}\" # production"), "quotes and a comment"),
        (format!("export APP_KEY='{SERVER}'"), "single quotes"),
    ] {
        for ours in [ENTERED, SERVER] {
            let (user, _, mut site) = failed_first_deploy(&app).await?;
            let environment = format!("APP_KEY={ours}\n");
            update!(site { environment }).await?;
            let other = json!({"key": "APP_TIMEZONE", "value": "UTC", "restart": false});
            save(&app, &user, &site, other).await.assert_redirect();
            let runner = server_with(&app, &format!("3:{line}"));
            let site = write(&app, &site).await?;
            assert_eq!(site.environment_error, None, "{kind}");
            let file = written(&runner).unwrap();
            assert!(file.lines().any(|line| line == format!("APP_KEY={SERVER}")), "{kind}");
            assert_eq!(asks(&app, &user, &site).await?, ours != SERVER, "{kind}");
        }
    }
    Ok(())
}

/// The loaders of the apps do not agree about these, so nobody can say which key the app has.
#[laravel::test]
async fn a_line_that_is_not_certain_stops_the_write_and_is_named(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for (lines, kind) in [
        (
            vec![format!("4:APP_KEY={SERVER}#production")],
            "a comment without a space",
        ),
        (vec![format!("4:APP_KEY=\"{SERVER}")], "an open quote"),
        (vec![format!("4:APP_KEY={SERVER} more")], "two words"),
        (vec!["4:APP_KEY=${OTHER_KEY}".to_owned()], "a reference"),
        (vec![format!("4:APP_KEY: {SERVER}")], "a colon"),
        (vec![format!("4:\"APP_KEY\"={SERVER}")], "a name in quotes"),
        (
            vec![format!("1:APP_KEY={ENTERED}"), format!("4:APP_KEY={SERVER}")],
            "two keys",
        ),
    ] {
        let (user, _, site) = failed_first_deploy(&app).await?;
        save(&app, &user, &site, typed(ENTERED)).await.assert_redirect();
        let runner = support::FakeRemote::new().install(&app);
        let answer = lines
            .iter()
            .fold(FakeResponse::ok(), |answer, line| answer.stdout(line));
        runner.on_key("site.app_key", answer);
        let site = write(&app, &site).await?;
        assert_eq!(runner.keys(), ["site.app_key"], "{kind}");
        let said = site.environment_error.clone().unwrap();
        assert!(
            said.contains("line 4") && said.contains("not updated"),
            "{kind}: {said}"
        );
        assert!(text(&site).contains(ENTERED) && !text(&site).contains(SERVER), "{kind}");

        // The button on the Backups page asks the same server.
        let remove = json!({"key": "APP_KEY", "remove": true, "restart": false});
        save(&app, &user, &site, remove).await.assert_redirect();
        let refused = app
            .post(format!("/sites/{}/app-key", site.public_id))
            .signed_in_as(&user)
            .json(json!({}))
            .await;
        refused.assert_status(422).assert_invalid(&["app_key"]);
        let said = refused.json().to_string();
        assert!(said.contains("line 4") && !said.contains(SERVER), "{kind}");
    }
    assert_no_key_in_the_diary().await
}

/// The panel wrote this line itself, so it needs no reading.
#[laravel::test]
async fn a_strange_key_that_the_panel_wrote_is_no_obstacle(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    const STRANGE: &str = "APP_KEY=0123$56789abcdef0123456789a\\cdef";
    let (user, _, mut site) = failed_first_deploy(&app).await?;
    let environment = format!("{STRANGE}\n");
    update!(site { environment }).await?;
    let other = json!({"key": "APP_TIMEZONE", "value": "UTC", "restart": false});
    save(&app, &user, &site, other).await.assert_redirect();
    let runner = server_with(&app, &format!("1:{STRANGE}"));
    let site = write(&app, &site).await?;
    assert_eq!(site.environment_error, None);
    assert!(written(&runner).unwrap().contains(STRANGE));

    let confirmed = confirmed(&app, &user, &site, ENTERED).await;
    save(&app, &user, &site, confirmed).await.assert_redirect();
    let runner = server_with(&app, &format!("1:{STRANGE}"));
    let site = write(&app, &site).await?;
    assert_eq!(site.environment_error, None);
    assert!(written(&runner).unwrap().contains(ENTERED));

    // It came back by hand, and stays letter for letter.
    let other = json!({"key": "APP_TIMEZONE", "value": "Asia/Tokyo", "restart": false});
    save(&app, &user, &site, other).await.assert_redirect();
    let runner = server_with(&app, &format!("1:{STRANGE}"));
    write(&app, &site).await?;
    assert!(written(&runner).unwrap().contains(STRANGE));
    Ok(())
}

/// The runner ends a line after 16 KiB.
#[laravel::test]
async fn half_an_answer_is_no_answer(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, _, site) = failed_first_deploy(&app).await?;
    save(&app, &user, &site, typed(ENTERED)).await.assert_redirect();
    let mut answer = FakeResponse::ok().stdout(format!("APP_KEY={SERVER}"));
    answer.output[0].cut = true;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("site.app_key", answer);
    let site = write(&app, &site).await?;
    assert_eq!(runner.keys(), ["site.app_key"]);
    let said = site.environment_error.clone().unwrap();
    assert!(said.contains("too long") && said.contains("not updated"), "{said}");
    assert!(!text(&site).contains(SERVER));
    Ok(())
}

#[laravel::test]
async fn spaces_around_a_key_do_not_make_another_one(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    const KEY: &str = "0123456789abcdef0123456789abcdef";
    for way in ["typed", "imported", "mcp"] {
        let (user, _, mut site) = failed_first_deploy(&app).await?;
        let environment = format!("APP_KEY={KEY}\n");
        update!(site { environment }).await?;
        let spaced = format!(" {KEY} ");
        match way {
            "typed" => drop(save(&app, &user, &site, typed(&spaced)).await.assert_redirect()),
            "imported" => {
                let entries = [("APP_KEY", spaced.as_str()), ("APP_TIMEZONE", "UTC")];
                import(&app, &user, &site, &entries, Value::Null)
                    .await
                    .assert_redirect();
            }
            _ => assert_ne!(
                set_env(&app, &user, &site, json!({"value": spaced})).await?["isError"],
                true
            ),
        }
        let site = Site::find_or_fail(site.id).await?;
        assert!(
            text(&site).lines().any(|line| line == format!("APP_KEY={KEY}")),
            "{way}"
        );
    }
    Ok(())
}

/// The server came back from an older copy without a key, so the deploy made one, and its migrations used it.
#[laravel::test]
async fn a_deploy_brings_its_new_key_also_when_the_panel_has_another(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let (mut site, mut releases) = support::site_with_releases(&team, 1).await?;
    update!(site {
        setup_status: SetupStatus::Ok,
        environment: format!("APP_KEY={ENTERED}\n"),
    })
    .await?;
    support::built_by_run(&mut releases[0], 555).await?;
    let http = std::sync::Arc::new(sokmo_github::FakeHttpClient::new());
    support::github_answers_for_deploy(&http, &releases[0].sha);
    app.swap(app::services::github::GitHub::fake(http));
    let runner = server(&app);
    runner.on_key("deploy.migrate", FakeResponse::exit(1));
    let deployment = app::actions::deployments::deploy(
        &site,
        &releases[0],
        app::models::Trigger::Manual,
        app::actions::deployments::Actor::GitHub,
    )
    .await?;
    app.job(app::jobs::RunDeployment { deployment })
        .await
        .assert_succeeded();
    let site = Site::find_or_fail(site.id).await?;
    assert!(text(&site).contains(SERVER), "the panel does not have the key");
    assert!(asks(&app, &user, &site).await?);
    assert_no_key_in_the_diary().await
}

/// It was confirmed, so a setup that is tried again does not ask once more. Nor does the one after a failure.
#[laravel::test]
async fn a_confirmed_key_goes_in_with_the_next_setup(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, _, mut site) = failed_first_deploy(&app).await?;
    update!(site {
        setup_status: SetupStatus::Failed,
        environment: format!("APP_KEY={SERVER}\n"),
    })
    .await?;
    let confirmed = confirmed(&app, &user, &site, ENTERED).await;
    save(&app, &user, &site, confirmed).await.assert_redirect();
    for fails in [true, false] {
        let mut site = Site::find_or_fail(site.id).await?;
        update!(site {
            setup_status: SetupStatus::Pending
        })
        .await?;
        let runner = server(&app);
        if fails {
            runner.on_key("site.env", FakeResponse::exit(1).stderr(sokmo_engine::ENV_UNCHANGED));
        }
        let ran = app.job(SetUpSite { site: site.clone() }).await;
        if !fails {
            ran.assert_succeeded();
        }
        let site = Site::find_or_fail(site.id).await?;
        assert_eq!(site.setup_status == SetupStatus::Ok, !fails, "{:?}", site.setup_error);
        assert!(written(&runner).unwrap().contains(ENTERED));
        assert!(text(&site).contains(ENTERED));
        assert!(!asks(&app, &user, &site).await?);
    }

    // It was good for one key at one time.
    let other = json!({"key": "APP_TIMEZONE", "value": "UTC", "restart": false});
    save(&app, &user, &site, other).await.assert_redirect();
    let runner = server(&app);
    let site = write(&app, &site).await?;
    assert!(!written(&runner).unwrap().contains(ENTERED));
    assert!(asks(&app, &user, &site).await?);
    Ok(())
}

/// A change that waited when the panel was updated never had this question.
#[laravel::test]
async fn a_change_from_an_older_panel_is_no_confirmation(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, _, mut site) = failed_first_deploy(&app).await?;
    update!(site {
        environment: format!("APP_KEY={ENTERED}\n"),
        environment_retired: Some(format!("APP_KEY={SERVER}")),
        environment_changes: vec!["APP_KEY".to_owned()],
    })
    .await?;
    let other = json!({"key": "APP_TIMEZONE", "value": "UTC", "restart": false});
    save(&app, &user, &site, other).await.assert_redirect();
    let runner = server(&app);
    let site = write(&app, &site).await?;
    assert!(!written(&runner).unwrap().contains(ENTERED));
    assert!(asks(&app, &user, &site).await?);
    Ok(())
}

/// Closing the old login cannot be undone, so everything that can stop the change comes first.
#[laravel::test]
async fn no_login_is_closed_while_the_key_cannot_be_read(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let mut site = live_with_remote_database(&team).await?;
    update!(site {
        current_release_id: None::<u64>
    })
    .await?;
    let change = json!({"key": "DATABASE_URL", "value": NEW_URL, "restart": false});
    save(&app, &user, &site, change.clone()).await.assert_redirect();
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("site.app_key", FakeResponse::exit(255).stderr("Connection timed out"));
    let failed = write(&app, &site).await?;
    assert_eq!(runner.keys(), ["site.app_key"]);
    assert_eq!(failed.database_server_id, site.database_server_id);
    let said = failed.environment_error.clone().unwrap();
    assert!(said.contains("not updated"), "{said}");

    // Later than that, the text says what is done already.
    save(&app, &user, &site, change).await.assert_redirect();
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("site.env", FakeResponse::exit(1));
    let failed = write(&app, &site).await?;
    assert_eq!(runner.keys(), ["site.app_key", "database.revoke", "site.env"]);
    assert_eq!(failed.database_server_id, None);
    let said = failed.environment_error.clone().unwrap();
    assert!(said.starts_with("The old database login is closed"), "{said}");
    Ok(())
}

/// The app did not answer with the new address. Meanwhile somebody restored a copy with its own key.
#[laravel::test(app = support::single_health_attempt)]
async fn the_way_back_from_a_new_database_takes_no_key_away(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let site = live_with_remote_database(&team).await?;
    let runner = support::FakeRemote::new()
        .with_health(FakeHealthChecker::always(500))
        .install(&app);
    let looks = AtomicU32::new(0);
    runner.on(
        move |command| command.key == "site.app_key" && looks.fetch_add(1, Ordering::SeqCst) == 0,
        FakeResponse::ok(),
    );
    runner.on_key("site.app_key", FakeResponse::ok().stdout(format!("1:APP_KEY={SERVER}")));
    let address = json!({"key": "DATABASE_URL", "value": NEW_URL});
    save(&app, &user, &site, address).await.assert_redirect();
    let site = write(&app, &site).await?;
    let back = written(&runner).unwrap();
    assert!(back.contains(SERVER) && back.contains(support::DATABASE_URL) && !back.contains(NEW_URL));
    assert!(asks(&app, &user, &site).await?);
    Ok(())
}

#[laravel::test]
async fn restart_to_apply_restarts_when_the_server_has_a_third_key(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        setup_status: SetupStatus::Ok,
        environment: "APP_NAME=Shop\n",
    })
    .await?;
    save(&app, &user, &site, typed(ENTERED)).await.assert_redirect();
    support::FakeRemote::new().install(&app);
    let site = write(&app, &site).await?;
    assert_eq!(site.environment_status(), Some("saved"));

    app.post(format!("/sites/{}/environment/apply", site.public_id))
        .signed_in_as(&user)
        .await
        .assert_redirect();
    let runner = server(&app);
    let site = write(&app, &site).await?;
    assert!(runner.keys().contains(&"site.restart".to_owned()));
    assert!(text(&site).contains(SERVER));
    assert!(asks(&app, &user, &site).await?);
    Ok(())
}

/// The new key may be there, or not. So the permission is over, and another look at the old key asks again.
#[laravel::test]
async fn an_answer_that_got_lost_ends_the_permission(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for (answer, kind) in [
        (FakeResponse::exit(255).stderr("Broken pipe"), "the connection broke"),
        (FakeResponse::exit(124), "the time was over"),
        (FakeResponse::exit(137), "something ended the shell"),
        (FakeResponse::killed(), "something ended ssh"),
        (FakeResponse::exit(1), "the server does not say that nothing changed"),
    ] {
        let (user, _, mut site) = failed_first_deploy(&app).await?;
        let environment = format!("APP_KEY={SERVER}\n");
        update!(site { environment }).await?;
        let confirmed = confirmed(&app, &user, &site, ENTERED).await;
        save(&app, &user, &site, confirmed).await.assert_redirect();
        let runner = server(&app);
        runner.on_key("site.env", answer);
        let site = write(&app, &site).await?;
        assert!(written(&runner).unwrap().contains(ENTERED), "{kind}");
        assert_eq!(site.environment_status(), Some("failed"), "{kind}");

        app.travel(2.minutes());
        let other = json!({"key": "APP_TIMEZONE", "value": "UTC", "restart": false});
        save(&app, &user, &site, other).await.assert_redirect();
        let runner = server(&app);
        let site = write(&app, &site).await?;
        assert!(!written(&runner).unwrap().contains(ENTERED), "{kind}");
        assert!(asks(&app, &user, &site).await?, "{kind}");
    }
    assert_no_key_in_the_diary().await
}

/// The panel can end in the middle of the write.
#[laravel::test]
async fn the_permission_is_used_up_before_the_write_goes_out(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, _, mut site) = failed_first_deploy(&app).await?;
    let environment = format!("APP_KEY={SERVER}\n");
    update!(site { environment }).await?;
    let confirmed = confirmed(&app, &user, &site, ENTERED).await;
    save(&app, &user, &site, confirmed).await.assert_redirect();
    assert!(Site::find_or_fail(site.id).await?.app_key_replaces.is_some());
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("site.env");
    let runner = remote.install(&app);
    runner.on_key("site.app_key", FakeResponse::ok().stdout(format!("APP_KEY={SERVER}")));
    let look = async {
        pause.started.notified().await;
        let during = Site::find_or_fail(site.id).await.unwrap().app_key_replaces;
        pause.resume.notify_one();
        during
    };
    let (written, during) = tokio::join!(write(&app, &site), look);
    written?;
    assert_eq!(during, None);
    Ok(())
}

/// Somebody wrote a comment behind the old key between the look and the write. The server changed nothing, and says so.
#[laravel::test]
async fn a_write_that_the_server_refused_keeps_the_permission(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, _, mut site) = failed_first_deploy(&app).await?;
    let environment = format!("APP_KEY={SERVER}\n");
    update!(site { environment }).await?;
    let confirmed = confirmed(&app, &user, &site, ENTERED).await;
    save(&app, &user, &site, confirmed).await.assert_redirect();
    let runner = server(&app);
    let writes = AtomicU32::new(0);
    runner.on(
        move |command| command.key == "site.env" && writes.fetch_add(1, Ordering::SeqCst) == 0,
        FakeResponse::exit(7)
            .stderr(sokmo_engine::ENV_KEY_MOVED)
            .stderr(sokmo_engine::ENV_UNCHANGED),
    );
    let site = write(&app, &site).await?;
    assert_eq!(site.environment_error, None);
    assert!(written(&runner).unwrap().contains(ENTERED));
    assert_eq!(site.app_key_replaces, None);
    assert!(!asks(&app, &user, &site).await?);
    Ok(())
}

/// Two people have the question open. The second one agreed to lose the key from before, not the new one.
#[laravel::test]
async fn a_confirmation_counts_only_for_the_key_that_it_was_about(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    const OTHER: &str = "base64:b3RoZXItb3RoZXItb3RoZXItb3RoZXItb3RoZXI=";
    for way in ["typed", "imported", "mcp"] {
        let (user, _, mut site) = failed_first_deploy(&app).await?;
        let environment = format!("APP_KEY={SERVER}\n");
        update!(site { environment }).await?;
        let entries = [("APP_KEY", ENTERED)];
        let answer = match way {
            "typed" => confirmation(&save(&app, &user, &site, typed(ENTERED)).await),
            "imported" => confirmation(&import(&app, &user, &site, &entries, Value::Null).await),
            _ => confirmation_in(&set_env(&app, &user, &site, json!({})).await?),
        };

        let first = confirmed(&app, &user, &site, OTHER).await;
        save(&app, &user, &site, first).await.assert_redirect();
        server(&app);
        write(&app, &site).await?;

        let again = match way {
            "typed" => {
                let mut late = typed(ENTERED);
                late["replace_app_key"] = answer.clone();
                confirmation(&save(&app, &user, &site, late).await)
            }
            "imported" => confirmation(&import(&app, &user, &site, &entries, answer.clone()).await),
            _ => {
                let late = json!({"replace_app_key": answer});
                confirmation_in(&set_env(&app, &user, &site, late).await?)
            }
        };
        assert_ne!(again, answer, "{way}");
        assert!(text(&Site::find_or_fail(site.id).await?).contains(OTHER), "{way}");

        // Asked about the key that is there now, the answer counts.
        let mut now = typed(ENTERED);
        now["replace_app_key"] = again;
        save(&app, &user, &site, now).await.assert_redirect();
        assert!(text(&Site::find_or_fail(site.id).await?).contains(ENTERED), "{way}");
    }
    assert_no_key_in_the_diary().await
}

/// What the server said is older than what the panel wrote meanwhile.
#[laravel::test]
async fn a_late_answer_never_replaces_a_newer_key(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for way in ["upkeep", "button"] {
        let (user, team) = support::owner().await?;
        let (mut site, _) = support::site_with_releases(&team, 1).await?;
        update!(site {
            setup_status: SetupStatus::Ok,
            environment: "APP_NAME=Shop\n",
        })
        .await?;
        let mut remote = support::FakeRemote::new();
        let pause = remote.pause("site.app_key");
        let runner = remote.install(&app);
        runner.on_key("site.app_key", FakeResponse::ok().stdout(format!("1:APP_KEY={SERVER}")));
        let read = async {
            if way == "upkeep" {
                let server_id = site.server_id;
                app.job(app::jobs::ServerUpkeep { server_id }).await.assert_succeeded();
            } else {
                // The panel has another key than the server, so it must not say that it has that one.
                app.post(format!("/sites/{}/app-key", site.public_id))
                    .signed_in_as(&user)
                    .json(json!({}))
                    .await
                    .assert_status(422)
                    .assert_invalid(&["app_key"]);
            }
        };
        let meanwhile = async {
            pause.started.notified().await;
            save(&app, &user, &site, typed(SERVER)).await.assert_redirect();
            let confirmed = confirmed(&app, &user, &site, ENTERED).await;
            save(&app, &user, &site, confirmed).await.assert_redirect();
            // As after the write that worked.
            update!(Site::query().filter(Site::id.eq(site.id)) { app_key_replaces: None::<String> })
                .await
                .unwrap();
            pause.resume.notify_one();
        };
        tokio::join!(read, meanwhile);
        let site = Site::find_or_fail(site.id).await?;
        assert!(text(&site).contains(ENTERED) && !text(&site).contains(SERVER), "{way}");
        assert!(!asks(&app, &user, &site).await?, "{way}");
        let said = AuditLog::query().filter(AuditLog::action.eq("site.app_key"));
        assert!(!said.exists().await?, "{way}");
    }
    Ok(())
}

/// The server has no `.env` yet, so the setup makes one before it asks for the key.
#[laravel::test]
async fn the_first_file_of_a_setup_leaves_a_waiting_key_out(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, _, mut site) = failed_first_deploy(&app).await?;
    update!(site {
        setup_status: SetupStatus::Failed,
        environment: format!("APP_NAME=Shop\nAPP_KEY={SERVER}\n"),
    })
    .await?;
    let confirmed = confirmed(&app, &user, &site, ENTERED).await;
    save(&app, &user, &site, confirmed).await.assert_redirect();
    for stops in [true, false] {
        let mut site = Site::find_or_fail(site.id).await?;
        update!(site {
            setup_status: SetupStatus::Pending
        })
        .await?;
        let runner = support::FakeRemote::new().install(&app);
        if stops {
            runner.on_key("site.app_key", FakeResponse::exit(255));
        }
        let _ = app.job(SetUpSite { site: site.clone() }).await;
        let first = runner
            .history()
            .into_iter()
            .find(|command| command.key == "site.directories")
            .unwrap();
        let first = String::from_utf8(first.stdin.unwrap()).unwrap();
        assert!(first.contains("APP_NAME=Shop") && !first.contains("APP_KEY"), "{stops}");
        let site = Site::find_or_fail(site.id).await?;
        // It counts for the one write that compares, and for nothing before that.
        assert_eq!(site.app_key_replaces.is_some(), stops);
        assert_eq!(written(&runner).is_some_and(|file| file.contains(ENTERED)), !stops);
        assert!(text(&site).contains(ENTERED));
    }
    Ok(())
}

/// The setup made the first `.env` a moment ago.
#[laravel::test]
async fn a_setup_that_cannot_read_the_key_says_which_step_failed(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, _, mut site) = failed_first_deploy(&app).await?;
    update!(site {
        setup_status: SetupStatus::Pending
    })
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("site.app_key", FakeResponse::exit(255).stderr("Connection timed out"));
    let _ = app.job(SetUpSite { site: site.clone() }).await;
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, SetupStatus::Failed);
    let said = site.setup_error.unwrap();
    assert!(said.contains("The first shared/.env is there already"), "{said}");
    assert!(
        said.contains("read the APP_KEY") && !said.contains("nothing was written"),
        "{said}"
    );
    Ok(())
}
