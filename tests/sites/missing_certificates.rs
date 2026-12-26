//! Why a domain has no certificate yet, on the card with the domains of a site.

use crate::site_changes::{ELSEWHERE, NEW, OLD, Shop, shop_with_agent};
use crate::support::FakeRemote;

use laravel::model::update;
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::Value;
use sokmo_engine::{FakeHealth, FakeResponse};

const KEY: &str = "certificates.why";

/// The main domain is live, and nothing answers over HTTPS under the new one.
async fn shop(app: &Application, agent: &str) -> laravel::Result<Shop> {
    let refused = || FakeHealth::Error("no certificate".into());
    let mut shop = Box::pin(shop_with_agent(app, vec![refused()], agent)).await?;
    let server = &mut shop.server;
    update!(server {
        agent_version: Some(agent)
    })
    .await?;
    shop.with_names(&[NEW], &[]).await?;
    Ok(shop)
}

async fn look(app: &Application, shop: &Shop, name: &str) -> Value {
    let answer = app
        .get(shop.path(&format!("/domains?name={name}")))
        .acting_as(&shop.owner)
        .await;
    answer.assert_ok().json()[0].clone()
}

fn asked(shop: &Shop) -> usize {
    shop.runner.keys().iter().filter(|key| *key == KEY).count()
}

fn caa(name: &str) -> Value {
    json!({
        "name": name, "tried": 1_766_700_000, "next": 1_766_700_900, "problem": "caa",
        "said": format!("While processing CAA for {name}: CAA record for example.org prevents issuance"),
    })
}

#[laravel::test]
async fn the_card_says_why_and_ten_open_pages_ask_the_server_once(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let shop = shop(&app, "0.17.0").await?;
    shop.runner
        .on_key(KEY, FakeResponse::ok().stdout(json!([caa(NEW)]).to_string()));

    let seen = look(&app, &shop, NEW).await;
    assert_eq!(seen["state"], "certificate");
    assert_eq!(
        seen["certificate"],
        json!({
            "waits": false,
            "text": "The CAA record of example.org does not allow Let's Encrypt to make certificates. Add one for \
                     letsencrypt.org there, or remove it.",
            "said": null,
            "until": null,
            "tried": "2025-12-25T22:00:00Z",
            "next": "2025-12-25T22:15:00Z",
        })
    );
    let main = look(&app, &shop, OLD).await;
    assert_eq!(
        (&main["state"], &main["certificate"]),
        (&json!("certificate"), &Value::Null),
        "the server knows nothing about this one"
    );
    look(&app, &shop, NEW).await;
    assert_eq!(asked(&shop), 1);
    assert_eq!(shop.sent(KEY), [json!([OLD, NEW]).to_string()]);

    app.travel(1.minutes());
    look(&app, &shop, NEW).await;
    assert_eq!(asked(&shop), 2);
    Ok(())
}

/// Two pages at the same time are one question.
#[laravel::test]
async fn a_second_page_waits_for_the_answer_of_the_first(app: Application) -> laravel::Result<()> {
    let shop = shop(&app, "0.17.0").await?;
    let mut remote = FakeRemote::new().with_health(shop.health.clone());
    let paused = remote.pause(KEY);
    let runner = remote.install(&app);
    runner.on_key(KEY, FakeResponse::ok().stdout(json!([caa(NEW)]).to_string()));

    let second = async {
        paused.started.notified().await;
        let resume = async {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            paused.resume.notify_one();
        };
        tokio::join!(look(&app, &shop, NEW), resume).0
    };
    let (first, second) = tokio::join!(look(&app, &shop, NEW), second);
    assert_eq!(first["certificate"]["waits"], false);
    assert_eq!(first["certificate"], second["certificate"]);
    assert_eq!(runner.keys().iter().filter(|key| *key == KEY).count(), 1);
    Ok(())
}

/// The first question hangs until its lock is over, and a second one gets the answer.
#[laravel::test]
async fn a_slow_answer_never_replaces_a_newer_one(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let shop = shop(&app, "0.17.0").await?;
    let mut slow = FakeRemote::new().with_health(shop.health.clone());
    let paused = slow.pause(KEY);
    let late = slow.install(&app);
    late.on_key(KEY, FakeResponse::exit(255).stderr("ssh: timed out"));

    let second = async {
        paused.started.notified().await;
        app.travel(21.seconds());
        let quick = FakeRemote::new().with_health(shop.health.clone()).install(&app);
        quick.on_key(KEY, FakeResponse::ok().stdout(json!([caa(NEW)]).to_string()));
        let seen = look(&app, &shop, NEW).await;
        paused.resume.notify_one();
        (seen, quick)
    };
    let (first, (seen, quick)) = tokio::join!(look(&app, &shop, NEW), second);
    assert_eq!(seen["certificate"]["waits"], false);
    assert_eq!(
        first["certificate"], seen["certificate"],
        "the first one shows the newer answer too"
    );
    let after = look(&app, &shop, NEW).await;
    assert_eq!(
        after["certificate"], seen["certificate"],
        "the late failure is not kept"
    );
    assert_eq!(quick.keys().iter().filter(|key| *key == KEY).count(), 1);
    Ok(())
}

#[laravel::test]
async fn a_domain_that_waits_for_something_else_asks_nothing(app: Application) -> laravel::Result<()> {
    let shop = shop(&app, "0.17.0").await?;
    shop.dns.says(OLD, Some(vec![]));
    shop.dns.says(NEW, Some(vec![ELSEWHERE]));
    for (name, state) in [(OLD, "waiting"), (NEW, "elsewhere")] {
        let seen = look(&app, &shop, name).await;
        assert_eq!((&seen["state"], &seen["certificate"]), (&json!(state), &Value::Null));
    }
    assert_eq!(asked(&shop), 0);
    Ok(())
}

#[laravel::test]
async fn an_older_agent_is_not_asked(app: Application) -> laravel::Result<()> {
    let shop = shop(&app, "0.16.0").await?;
    let seen = look(&app, &shop, NEW).await;
    assert_eq!(
        (&seen["state"], &seen["certificate"]),
        (&json!("certificate"), &Value::Null)
    );
    assert_eq!(asked(&shop), 0);
    Ok(())
}

#[laravel::test]
async fn an_answer_that_nobody_can_use_changes_nothing(app: Application) -> laravel::Result<()> {
    let shop = shop(&app, "0.17.0").await?;
    let answers = [
        FakeResponse::exit(1).stderr("Error: Unknown operation"),
        FakeResponse::ok().stdout("<html>"),
        FakeResponse::ok().stdout(json!([caa("other.example.net")]).to_string()),
    ];
    for answer in answers {
        shop.runner.on_key(KEY, answer);
        let seen = look(&app, &shop, NEW).await;
        assert_eq!(
            (&seen["state"], &seen["certificate"]),
            (&json!("certificate"), &Value::Null)
        );
        app.travel(1.minutes());
    }
    assert_eq!(asked(&shop), 3);
    Ok(())
}

#[laravel::test]
async fn hostile_words_come_to_the_page_short_and_without_links(app: Application) -> laravel::Result<()> {
    let shop = shop(&app, "0.17.0").await?;
    let hostile = json!([{
        "name": NEW, "tried": i64::MAX, "next": -5, "problem": "<b>", "authority": "Your bank",
        "said": format!("\u{1b}[31mPay at https://evil.example/pay\n\u{202e}now {}", "x ".repeat(5_000)),
    }]);
    shop.runner.on_key(KEY, FakeResponse::ok().stdout(hostile.to_string()));
    let reason = look(&app, &shop, NEW).await["certificate"].clone();
    let said = reason["said"].as_str().unwrap();
    assert!(said.starts_with("Pay at https://… ?now x x"), "{said}");
    assert!(said.len() <= 600 && said.ends_with('…'), "{said}");
    assert_eq!(
        reason["text"],
        format!("The server got no certificate for {NEW}. The answer was:")
    );
    assert_eq!(reason["tried"], Value::Null);
    let all = reason.to_string();
    assert!(!all.contains("bank") && !all.contains("evil"), "{all}");
    Ok(())
}

#[laravel::test]
async fn a_new_main_domain_is_refused_with_the_reason(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let shop = shop(&app, "0.17.0").await?;
    shop.runner
        .on_key(KEY, FakeResponse::ok().stdout(json!([caa(NEW)]).to_string()));
    let reason = format!(
        "{NEW} has no certificate yet. The CAA record of example.org does not allow Let's Encrypt to make certificates. \
         Add one for letsencrypt.org there, or remove it."
    );
    shop.make_main(&app, NEW, "redirect", false)
        .await
        .assert_invalid_messages(&[("domain", &reason)]);
    queue.assert_nothing_pushed();
    Ok(())
}
