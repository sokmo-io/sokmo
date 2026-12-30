//! Pasting a whole `.env`, and showing plain settings.

use crate::support;

use crate::support::SignsIn as _;
use app::jobs::{PushEnvironment, SetUpSite};
use app::models::{AuditLog, Runtime, SetupStatus, Site, TeamRole, User};
use laravel::model::update;
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::Value;

const HIDDEN: &str = "kept-secret-value";
const PASTED: &str = "pasted-secret-value";

async fn live(role: TeamRole) -> laravel::Result<(User, Site)> {
    let (user, team) = support::member(role).await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        setup_status: SetupStatus::Ok,
        environment: format!(
            "APP_KEY=base64:kept\nAPP_ENV=production\nLOG_LEVEL=info\nAPI_TOKEN={HIDDEN}\nTITLE=\"two words\"\n"
        ),
    })
    .await?;
    Ok((user, site))
}

fn entry(key: &str, value: &str) -> Value {
    json!({ "key": key, "value": value, "expand": false })
}

fn url(site: &Site, rest: &str) -> String {
    format!("/sites/{}/environment/{rest}", site.public_id)
}

async fn environment(site: &Site) -> laravel::Result<String> {
    let site = Site::find_or_fail(site.id).await?;
    Ok(site.environment.as_deref().cloned().unwrap_or_default())
}

#[laravel::test]
async fn the_preview_names_what_changes_and_never_a_value(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, site) = live(TeamRole::Admin).await?;
    let before = environment(&site).await?;
    let response = app
        .post(url(&site, "import/preview"))
        .acting_as(&user)
        .json(json!({"entries": [
            entry("API_TOKEN", PASTED),
            entry("TITLE", "two words"),
            entry("APP_KEY", "base64:other"),
            entry("APP_ENV", "local"),
            entry("SERVER_PORT", "3000"),
            entry("MAIL_FROM", "shop@example.com"),
        ]}))
        .await;
    response.assert_ok().assert_header("cache-control", "no-store");
    let body = response.json();
    let states: Vec<_> = body["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|key| {
            (
                key["key"].as_str().unwrap(),
                key["state"].as_str().unwrap(),
                key["hold"].is_string(),
            )
        })
        .collect();
    assert_eq!(
        states,
        [
            ("API_TOKEN", "changed", false),
            ("TITLE", "same", false),
            ("APP_KEY", "changed", true),
            ("APP_ENV", "changed", true),
            ("SERVER_PORT", "new", true),
            ("MAIL_FROM", "new", false),
        ]
    );
    for value in [HIDDEN, PASTED, "base64", "shop@example.com"] {
        assert!(!body.to_string().contains(value));
    }
    queue.assert_nothing_pushed();
    assert_eq!(environment(&site).await?, before);
    Ok(())
}

#[laravel::test]
async fn a_typed_value_reads_back_and_matches_the_paste(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live(TeamRole::Admin).await?;
    let value = r#"it's $5 at "shop\west""#;
    let path = format!("/sites/{}/environment", site.public_id);
    app.post(&path)
        .signed_in_as(&user)
        .from(&path)
        .json(json!({"key": "TITLE", "type": "config", "value": value}))
        .await
        .assert_redirect_to(&path);
    app.post(url(&site, "reveal"))
        .signed_in_as(&user)
        .json(json!({"key": "TITLE"}))
        .await
        .assert_ok()
        .assert_json_path("value", value);
    let preview = app
        .post(url(&site, "import/preview"))
        .acting_as(&user)
        .json(json!({"entries": [entry("TITLE", value)]}))
        .await;
    preview.assert_ok().assert_json_path("keys.0.state", "same");
    assert!(!preview.text().contains("shop"));
    Ok(())
}

#[laravel::test]
async fn saving_a_revealed_config_value_keeps_the_pasted_text_literal(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live(TeamRole::Admin).await?;
    let path = format!("/sites/{}/environment", site.public_id);
    let value = "it's ${APP_ENV}";
    app.post(url(&site, "import"))
        .signed_in_as(&user)
        .from(&path)
        .json(json!({"entries": [entry("CAPTION", value)]}))
        .await
        .assert_redirect_to(&path);
    let pasted = environment(&site).await?;
    assert!(pasted.lines().any(|line| line == r#"CAPTION="it's \${APP_ENV}""#));
    let reveal = app
        .post(url(&site, "reveal"))
        .signed_in_as(&user)
        .json(json!({"key": "CAPTION"}))
        .await;
    reveal.assert_ok().assert_json_path("value", value);
    app.post(&path)
        .signed_in_as(&user)
        .from(&path)
        .json(json!({"key": "CAPTION", "type": "config", "value": reveal.json()["value"]}))
        .await
        .assert_redirect_to(&path);
    assert_eq!(environment(&site).await?, pasted);
    Ok(())
}

#[laravel::test]
async fn a_go_app_never_gets_a_line_that_it_cannot_read(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, mut site) = live(TeamRole::Admin).await?;
    update!(site { runtime: Runtime::Go }).await?;
    let path = format!("/sites/{}/environment", site.public_id);
    let save = |value: &'static str| {
        app.post(&path)
            .signed_in_as(&user)
            .from(&path)
            .json(json!({"key": "TITLE", "type": "config", "value": value}))
    };
    save(r"ends\").await.assert_redirect_to(&path);
    let saved = environment(&site).await?;
    assert!(saved.contains("TITLE=ends\\\n"), "{saved}");
    let preview = app
        .post(url(&site, "import/preview"))
        .acting_as(&user)
        .json(json!({"entries": [entry("TITLE", r"ends\")]}))
        .await;
    preview.assert_ok().assert_json_path("keys.0.state", "same");
    save(r"$5 ends\").await.assert_invalid(&["value"]);
    assert_eq!(environment(&site).await?, saved);
    Ok(())
}

#[laravel::test]
async fn the_address_of_the_sites_own_database_is_the_same_in_each_form(app: Application) -> laravel::Result<()> {
    let (user, mut site) = live(TeamRole::Admin).await?;
    let network = "postgres://shop:one@127.0.0.1:5432/shop";
    let socket = format!("{network}?host=/var/run/postgresql");
    for (saved, pasted, state) in [
        (network, network, "same"),
        (&socket, &socket, "same"),
        // Both lead to it. Sokmo still suggests to keep what the site has.
        (&socket, network, "changed"),
        (network, &socket, "changed"),
    ] {
        for written in [saved.to_owned(), format!("\"{saved}\"")] {
            update!(site {
                environment: format!("DATABASE_URL={written}\n")
            })
            .await?;
            let response = app
                .post(url(&site, "import/preview"))
                .acting_as(&user)
                .json(json!({"entries": [entry("DATABASE_URL", pasted)]}))
                .await;
            let key = response.assert_ok().json()["keys"][0].clone();
            assert_eq!(key["state"], state, "{written} {pasted}");
            assert_eq!(key["hold"].is_string(), state == "changed", "{written} {pasted}");
        }
    }
    Ok(())
}

#[laravel::test]
async fn only_people_who_manage_the_site_may_compare_or_save(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (deployer, site) = live(TeamRole::Deployer).await?;
    let (stranger, _) = support::owner().await?;
    let before = environment(&site).await?;
    for path in ["import/preview", "import"] {
        let body = json!({"entries": [entry("API_TOKEN", PASTED)]});
        app.post(url(&site, path))
            .signed_in_as(&deployer)
            .json(body.clone())
            .await
            .assert_forbidden();
        app.post(url(&site, path))
            .signed_in_as(&stranger)
            .json(body)
            .await
            .assert_not_found();
    }
    app.post(url(&site, "settings"))
        .signed_in_as(&deployer)
        .json(json!({"keys": ["APP_ENV"]}))
        .await
        .assert_forbidden();
    queue.assert_nothing_pushed();
    assert_eq!(environment(&site).await?, before);
    Ok(())
}

#[laravel::test]
async fn nobody_can_try_many_values_against_a_secret(app: Application) -> laravel::Result<()> {
    let (user, site) = live(TeamRole::Admin).await?;
    let guess = json!({"entries": [entry("API_TOKEN", "guess")]});
    for _ in 0..10 {
        app.post(url(&site, "import/preview"))
            .acting_as(&user)
            .json(guess.clone())
            .await
            .assert_ok();
    }
    app.post(url(&site, "import/preview"))
        .acting_as(&user)
        .json(guess)
        .await
        .assert_status(429);
    Ok(())
}

/// Looking and saving share one count, and a key that stands there twice is no second try.
#[laravel::test]
async fn many_values_count_and_not_only_requests(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (user, site) = live(TeamRole::Admin).await?;
    let send = |path: &str, entries: Vec<Value>| {
        app.post(url(&site, path))
            .signed_in_as(&user)
            .json(json!({"entries": entries}))
    };
    let twice = vec![entry("API_TOKEN", "one"), entry("API_TOKEN", "two")];
    for path in ["import/preview", "import"] {
        let answer = send(path, twice.clone()).await;
        answer.assert_unprocessable();
        assert!(answer.json()["keys"].is_null());
        assert!(answer.json().to_string().contains("API_TOKEN is in the list twice."));
    }
    let largest: Vec<_> = (0..200).map(|n| entry(&format!("KEY_{n}"), "x")).collect();
    for n in 0..10 {
        app.travel(1.minute());
        let path = if n % 2 == 0 { "import/preview" } else { "import" };
        let answer = send(path, largest.clone()).await;
        assert!([200, 302, 422].contains(&answer.status().as_u16()), "{n}");
    }
    app.travel(1.minute());
    for path in ["import/preview", "import"] {
        send(path, vec![entry("API_TOKEN", "x")]).await.assert_status(429);
    }
    app.travel(1.hour());
    send("import/preview", vec![entry("API_TOKEN", "x")]).await.assert_ok();
    Ok(())
}

#[laravel::test]
async fn a_paste_is_one_save_and_one_restart_and_new_keys_are_secret(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, site) = live(TeamRole::Admin).await?;
    let page = format!("/sites/{}", site.public_id);
    let response = app
        .post(url(&site, "import"))
        .signed_in_as(&user)
        .from(&page)
        .json(json!({"restart": true, "entries": [
            entry("API_TOKEN", PASTED),
            entry("PRIVATE_KEY", "-----BEGIN-----\nabc=\n-----END-----"),
            entry("PRICE", "pa$$word"),
            {"key": "MAIL_NAME", "value": "${TITLE} mail", "expand": true},
            entry("LOG_LEVEL", "info"),
        ]}))
        .await;
    response.assert_redirect_to(&page);
    queue.assert_pushed_times::<PushEnvironment>(1);
    let saved = Site::find_or_fail(site.id).await?;
    assert!(saved.environment_restart);
    let text = environment(&site).await?;
    for line in [
        "APP_KEY=base64:kept",
        "LOG_LEVEL=info",
        "API_TOKEN=pasted-secret-value",
        r#"PRIVATE_KEY="-----BEGIN-----\nabc=\n-----END-----""#,
        r#"PRICE="pa\$\$word""#,
        r#"MAIL_NAME="${TITLE} mail""#,
    ] {
        assert!(text.lines().any(|found| found == line), "{line} is missing");
    }
    assert!(!text.contains(HIDDEN));
    assert!(!saved.environment_config_keys.iter().any(|key| key == "API_TOKEN"));

    let shown = app.get(&page).acting_as(&user).with_cookies_from(&response).await;
    shown.assert_inertia().flash(
        "started",
        "Writing 4 keys to the server and restarting the app. The Environment tab shows when it is done.",
    );
    support::assert_page_hides(&app, &user, &page, &[PASTED, HIDDEN, "BEGIN", "word"]).await;
    let logs = json!(AuditLog::query().get().await?).to_string();
    assert!(logs.contains("PRIVATE_KEY"));
    for value in [PASTED, HIDDEN, "BEGIN"] {
        assert!(!logs.contains(value));
    }
    Ok(())
}

#[laravel::test]
async fn a_refused_paste_changes_nothing_and_repeats_no_value(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, site) = live(TeamRole::Admin).await?;
    let page = format!("/sites/{}", site.public_id);
    let before = environment(&site).await?;
    let many: Vec<_> = (0..201).map(|n| entry(&format!("KEY_{n}"), PASTED)).collect();
    for entries in [
        json!([entry("API_TOKEN", PASTED), entry("API_TOKEN", "again")]),
        json!([entry("LOG_LEVEL", "info")]),
        json!([entry("lower", PASTED)]),
        json!([entry("API_TOKEN", "pasted-secret-value\u{2028}more")]),
        json!([entry("API_TOKEN", &PASTED.repeat(250))]),
        json!(many),
        json!([]),
    ] {
        let answer = app
            .post(url(&site, "import"))
            .signed_in_as(&user)
            .json(json!({"entries": entries}))
            .await;
        answer.assert_unprocessable().assert_dont_see(PASTED);
        let refused = app
            .post(url(&site, "import"))
            .signed_in_as(&user)
            .from(&page)
            .header("X-Inertia", "true")
            .json(json!({"entries": entries}))
            .await;
        app.get(&page)
            .acting_as(&user)
            .with_cookies_from(&refused)
            .await
            .assert_ok()
            .assert_dont_see(PASTED);
    }
    queue.assert_nothing_pushed();
    assert_eq!(environment(&site).await?, before);
    Ok(())
}

#[laravel::test]
async fn before_the_setup_a_paste_only_waits_for_it(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::member(TeamRole::Admin).await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        setup_status: SetupStatus::Pending,
        environment: "",
    })
    .await?;
    app.post(url(&site, "import"))
        .signed_in_as(&user)
        .json(json!({"entries": [entry("API_TOKEN", PASTED)]}))
        .await
        .assert_redirect();
    queue.assert_not_pushed::<PushEnvironment>();
    queue.assert_not_pushed::<SetUpSite>();
    assert!(environment(&site).await?.contains(PASTED));
    Ok(())
}

#[laravel::test]
async fn plain_settings_are_offered_and_shown_only_when_asked(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, site) = live(TeamRole::Admin).await?;
    let page = format!("/sites/{}", site.public_id);
    app.get(&page)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("env_plain.values", json!({}))
        .equals("env_plain.hidden", json!(["APP_ENV", "LOG_LEVEL"]));

    // API_TOKEN is not a plain setting, so asking for it does nothing.
    app.post(url(&site, "settings"))
        .signed_in_as(&user)
        .json(json!({"keys": ["APP_ENV", "API_TOKEN"]}))
        .await
        .assert_redirect();
    app.get(&page)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("env_plain.values", json!({"APP_ENV": "production"}))
        .equals("env_plain.hidden", json!(["LOG_LEVEL"]));
    support::assert_page_hides(&app, &user, &page, &[HIDDEN]).await;
    let log = AuditLog::first_where(AuditLog::action.eq("environment.show"))
        .await?
        .or_abort(404)?;
    assert_eq!(log.meta, Some(json!({"key": "APP_ENV"})));
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test]
async fn showing_settings_asks_who_you_are(app: Application) -> laravel::Result<()> {
    let (user, site) = live(TeamRole::Admin).await?;
    app.post(url(&site, "settings"))
        .acting_as(&user)
        .json(json!({"keys": ["APP_ENV"]}))
        .await;
    assert!(Site::find_or_fail(site.id).await?.environment_config_keys.is_empty());
    Ok(())
}

#[laravel::test]
async fn people_who_only_deploy_see_no_plain_values(app: Application) -> laravel::Result<()> {
    let (user, mut site) = live(TeamRole::Deployer).await?;
    update!(site {
        environment_config_keys: vec!["APP_ENV".to_owned()],
    })
    .await?;
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("env_plain.values", json!({}))
        .equals("env_plain.hidden", json!([]));
    Ok(())
}

#[laravel::test]
async fn duplicate_keys_agree_on_the_page_reveal_preview_and_save(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for (runtime, expected) in [(Runtime::Rust, "first"), (Runtime::Php, "last"), (Runtime::Go, "last")] {
        let (user, mut site) = live(TeamRole::Admin).await?;
        update!(site {
            runtime,
            environment: "APP_ENV=first\nAPP_ENV=last\n",
            environment_config_keys: vec!["APP_ENV".to_owned()],
        })
        .await?;
        let page = format!("/sites/{}", site.public_id);
        app.get(&page)
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("env_keys", json!([{"key": "APP_ENV", "type": "config"}]))
            .equals("env_plain.values", json!({"APP_ENV": expected}));
        let reveal = app
            .post(url(&site, "reveal"))
            .signed_in_as(&user)
            .json(json!({"key": "APP_ENV"}))
            .await;
        assert!(reveal.assert_ok().json()["value"] == expected);
        app.post(url(&site, "import/preview"))
            .acting_as(&user)
            .json(json!({"entries": [entry("APP_ENV", expected)]}))
            .await
            .assert_ok()
            .assert_json_path("keys.0.state", "same");
        for (value, saved) in [
            (expected, "APP_ENV=first\nAPP_ENV=last\n"),
            ("staging", "APP_ENV=staging\nAPP_ENV=staging\n"),
        ] {
            app.post(format!("{page}/environment"))
                .signed_in_as(&user)
                .json(json!({"key": "APP_ENV", "type": "config", "value": value}))
                .await
                .assert_redirect();
            assert_eq!(environment(&site).await?, saved, "{runtime:?}");
        }
    }
    Ok(())
}
