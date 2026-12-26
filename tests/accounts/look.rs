//! The theme that follows the account (docs/decisions/0038-themes.md).

use app::models::{Membership, TeamRole, User};
use app::support::look::{AccountLook, Look};
use laravel::db;
use laravel::model::joined;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::support;

const PAGE: &str = "/settings/appearance";

/// As the browser keeps it: useTheme.test.tsx holds this file equal to what it writes.
fn chosen() -> Value {
    serde_json::from_str(include_str!("../fixtures/look.json")).unwrap()
}

fn with(change: impl FnOnce(&mut Value)) -> Value {
    let mut look = chosen();
    change(&mut look);
    look
}

async fn save(app: &Application, user: &User, look: &Value, over: Option<i64>) -> TestResponse {
    save_for(app, user, user.id, look, over).await
}

async fn save_for(app: &Application, user: &User, person: u64, look: &Value, over: Option<i64>) -> TestResponse {
    app.put(PAGE)
        .acting_as(user)
        .header("accept", "application/json")
        .json(json!({ "user": person, "look": look.to_string(), "over": over }))
        .await
}

async fn kept(user: &User) -> laravel::Result<(i64, Value)> {
    let now = AccountLook::of(user).await?.unwrap();
    Ok((now.at, serde_json::to_value(now.look)?))
}

#[laravel::test]
async fn everybody_has_their_own_theme_and_nobody_has_one_at_the_start(app: Application) -> laravel::Result<()> {
    app.put(PAGE).await.assert_redirect_to("/login");
    let (owner, team) = support::member(TeamRole::Owner).await?;
    let viewer = User::factory()
        .state(move |user, _| user.current_team_id(team.id))
        .create()
        .await?;
    let role = TeamRole::Viewer;
    viewer.teams().attach((team.id, joined!(Membership { role }))).await?;
    assert_eq!(kept(&owner).await?, (0, Value::Null));
    let light = with(|look| look["mode"] = json!("light"));
    save(&app, &owner, &chosen(), None).await.assert_ok();
    save(&app, &viewer, &light, None).await.assert_ok();
    assert_eq!(kept(&owner).await?.1, chosen());
    assert_eq!(kept(&viewer).await?.1, light);
    // It is not the team's, so it is not in its diary.
    app.assert_database_empty("audit_logs").await;
    // With the account goes its theme.
    let id = i64::try_from(viewer.id)?;
    db::query!("DELETE FROM team_user WHERE user_id = {id}")
        .delete()
        .await?;
    db::query!("DELETE FROM users WHERE id = {id}").delete().await?;
    app.assert_database_count("user_looks", 1).await;
    Ok(())
}

#[laravel::test]
async fn only_known_names_and_plain_colours_are_saved(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Viewer).create().await?;
    let bad = [
        ("a name that is not known", with(|look| look["css"] = json!("x"))),
        (
            "CSS as a colour",
            with(|look| look["paint"]["dark"]["set"]["--s-fg"] = json!("url(https://example.com)")),
        ),
        (
            "more than a colour",
            with(|look| look["paint"]["dark"]["set"]["--s-fg"] = json!("#111111;x:y")),
        ),
        (
            "a colour with a script",
            with(|look| look["paint"]["dark"]["set"]["--s-fg"] = json!("rgb(1 2 3 / 0.</script>)")),
        ),
        (
            "a short rgb",
            with(|look| look["paint"]["dark"]["set"]["--s-fg"] = json!("rgb(1 2 / 0.1)")),
        ),
        (
            "another variable",
            with(|look| look["paint"]["dark"]["set"]["--s-danger-fg"] = json!("#111111")),
        ),
        (
            "a property",
            with(|look| look["paint"]["dark"]["set"]["background"] = json!("#111111")),
        ),
        ("another tone", with(|look| look["paint"]["dark"]["tone"] = json!("x"))),
        (
            "another card style",
            with(|look| look["paint"]["light"]["cards"] = json!("glass")),
        ),
        ("another theme", with(|look| look["light"]["id"] = json!("neon"))),
        ("a theme in a theme", with(|look| look["own"]["own"] = json!({}))),
        (
            "a name with a tag",
            with(|look| look["own"]["name"] = json!("<script>")),
        ),
        ("a name with a quote", with(|look| look["own"]["name"] = json!("a\"b"))),
        (
            "a name that turns the text around",
            with(|look| look["own"]["name"] = json!("a\u{202e}b")),
        ),
        ("a long name", with(|look| look["own"]["name"] = json!("a".repeat(41)))),
        ("no name", with(|look| look["own"]["name"] = json!(""))),
        ("a colour by its name", with(|look| look["own"]["page"] = json!("red"))),
        ("an accent without #", with(|look| look["accent"] = json!("ab76f0"))),
        ("no paint", with(|look| look["paint"] = json!(null))),
        ("no object", json!("x")),
        ("too much", with(|look| look["own"]["name"] = json!("a".repeat(12_288)))),
    ];
    for (what, look) in bad {
        let answer = save(&app, &user, &look, None).await;
        assert_eq!(answer.status(), 422, "{what}");
        assert!(answer.json()["errors"]["look"].is_array(), "{what}");
    }
    app.assert_database_empty("user_looks").await;
    // Far too much is not even read.
    let huge = save(&app, &user, &json!("a".repeat(40_000)), None).await;
    assert_eq!(huge.status(), 413);
    save(&app, &user, &chosen(), None).await.assert_ok();
    Ok(())
}

#[laravel::test]
async fn a_tab_of_somebody_else_saves_nothing(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Viewer).create().await?;
    let before = User::factory().with_role(TeamRole::Viewer).create().await?;
    let answer = save_for(&app, &user, before.id, &chosen(), None).await;
    assert_eq!(answer.status(), 409);
    let nameless = app
        .put(PAGE)
        .acting_as(&user)
        .header("accept", "application/json")
        .json(json!({ "look": chosen().to_string() }))
        .await;
    assert_eq!(nameless.status(), 422);
    app.assert_database_empty("user_looks").await;
    Ok(())
}

#[laravel::test]
async fn takes_the_same_names_as_the_browser(app: Application) -> laravel::Result<()> {
    // theme.test.ts reads the same list.
    let list: Value = serde_json::from_str(include_str!("../fixtures/theme-names.json"))?;
    let user = User::factory().with_role(TeamRole::Viewer).create().await?;
    for (kind, status) in [("good", 200), ("bad", 422)] {
        for name in list[kind].as_array().unwrap() {
            let look = with(|look| look["own"]["name"] = name.clone());
            assert_eq!(save(&app, &user, &look, None).await.status(), status, "{name:?}");
        }
    }
    Ok(())
}

#[laravel::test]
async fn the_last_press_wins_and_an_older_choice_never_writes_over_a_newer_one(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().with_role(TeamRole::Viewer).create().await?;
    let light = with(|look| look["mode"] = json!("light"));
    let dark = with(|look| look["mode"] = json!("dark"));

    // A browser from before the account had a theme, and a second one that is a moment later.
    let first = save(&app, &user, &chosen(), Some(0)).await.json();
    assert_eq!(first["saved"], true);
    let second = save(&app, &user, &light, Some(0)).await.json();
    assert_eq!(second["saved"], false);
    assert_eq!(second["at"], first["at"]);
    assert_eq!(second["look"], chosen());

    // Somebody presses on two devices in the same moment: both are saved, each with a time of its own.
    let (one, two) = tokio::join!(save(&app, &user, &light, None), save(&app, &user, &dark, None));
    let (one, two) = (one.json()["at"].as_i64().unwrap(), two.json()["at"].as_i64().unwrap());
    let (at, now) = kept(&user).await?;
    assert_ne!(one, two);
    assert!(first["at"].as_i64().unwrap() < one.min(two));
    assert_eq!(at, one.max(two));
    assert_eq!(now, if one > two { light.clone() } else { dark });

    // A clock that went back does not make a new choice older than the one before.
    laravel::db::default_connection()?
        .query("UPDATE user_looks SET at = at + 3600000")
        .statement()
        .await?;
    let ahead = kept(&user).await?.0;
    assert_eq!(save(&app, &user, &light, None).await.json()["at"], ahead + 1);
    // And what waited since before that is refused.
    assert_eq!(save(&app, &user, &chosen(), Some(ahead)).await.json()["saved"], false);
    assert_eq!(kept(&user).await?.1, light);
    Ok(())
}

#[laravel::test]
async fn a_page_brings_the_theme_that_the_browser_does_not_have(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Viewer).create().await?;
    let other = User::factory().with_role(TeamRole::Viewer).create().await?;
    let id = user.id;
    app.get(PAGE)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("look", json!({ "user": id, "at": 0, "look": null }))
        .etc();
    save(&app, &user, &chosen(), None).await.assert_ok();
    let at = kept(&user).await?.0;
    let full = json!({ "user": id, "at": at, "look": chosen() });
    for (known, brings) in [
        (None, true),
        (Some(format!("{id}.{at}")), false),
        (Some(format!("{id}.{}", at - 1)), true),
        (Some(format!("{}.{at}", other.id)), true),
        (Some("x".to_owned()), true),
    ] {
        let mut request = app.get(PAGE).acting_as(&user);
        if let Some(known) = &known {
            request = request.header("x-sokmo-look", known);
        }
        let look = if brings { full.clone() } else { Value::Null };
        request.await.assert_inertia().equals("look", look).etc();
    }
    app.get(PAGE)
        .acting_as(&other)
        .await
        .assert_inertia()
        .equals("look", json!({ "user": other.id, "at": 0, "look": null }))
        .etc();

    // The first paint has it from the document itself, where nothing can end the script.
    let named = with(|look| look["own"]["name"] = json!("Zoë's & co"));
    save(&app, &user, &named, None).await.assert_ok();
    let page = app.get(PAGE).acting_as(&user).await;
    let html = page.text();
    let line = html.lines().find(|line| line.contains("window.sokmoLook =")).unwrap();
    assert!(line.contains("\"--s-canvas\""), "{line}");
    assert!(!line.contains('<') && !line.contains('&'), "{line}");
    let guest = app.get("/login").await.text();
    assert!(guest.contains("window.sokmoLook = null;"));
    Ok(())
}

#[laravel::test]
async fn a_theme_that_this_version_cannot_read_is_left_alone(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Viewer).create().await?;
    save(&app, &user, &chosen(), None).await.assert_ok();
    laravel::db::default_connection()?
        .query(r#"UPDATE user_looks SET look = look || '{"from": "a later version"}'"#)
        .statement()
        .await?;
    app.get(PAGE)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("look", Value::Null)
        .etc();
    assert_eq!(save(&app, &user, &chosen(), Some(0)).await.status(), 409);
    // A press replaces it.
    save(&app, &user, &chosen(), None).await.assert_ok();
    assert_eq!(kept(&user).await?.1, chosen());
    Ok(())
}

#[test]
fn a_record_stays_as_it_was_sent() {
    let look: Look = serde_json::from_value(chosen()).unwrap();
    assert_eq!(serde_json::to_value(look).unwrap(), chosen());
}
