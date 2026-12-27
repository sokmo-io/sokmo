//! The theme that follows the account (docs/decisions/0038-themes.md).

use app::models::{Membership, TeamRole, User};
use app::support::look::{AccountLook, Look};
use laravel::config::database::Source;
use laravel::db;
use laravel::model::joined;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use std::time::Duration;
use url::Url;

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
        ("other corners", with(|look| look["corners"] = json!("9999px"))),
        (
            "other corners in a theme",
            with(|look| look["dark"]["theme"]["corners"] = json!("wavy")),
        ),
        (
            "corners with a script",
            with(|look| look["paint"]["dark"]["corners"] = json!("\"><script>")),
        ),
        ("another word for the menu", with(|look| look["menu"] = json!("quiet"))),
        ("a menu colour by its name", with(|look| look["menu"] = json!("red"))),
        (
            "CSS as the menu of a theme",
            with(|look| look["dark"]["theme"]["menu"] = json!("url(https://example.com)")),
        ),
        (
            "more than a colour for the menu",
            with(|look| look["menu"] = json!("#14213a;x:y")),
        ),
        (
            "a menu in what is painted",
            with(|look| look["paint"]["dark"]["menu"] = json!("#14213a")),
        ),
        ("another theme", with(|look| look["light"]["id"] = json!("neon"))),
        (
            "a theme in a theme",
            with(|look| look["dark"]["theme"]["own"] = json!({})),
        ),
        (
            "a name with a tag",
            with(|look| look["dark"]["theme"]["name"] = json!("<script>")),
        ),
        (
            "a name with a quote",
            with(|look| look["dark"]["theme"]["name"] = json!("a\"b")),
        ),
        (
            "a name that turns the text around",
            with(|look| look["dark"]["theme"]["name"] = json!("a\u{202e}b")),
        ),
        (
            "a long name",
            with(|look| look["dark"]["theme"]["name"] = json!("a".repeat(41))),
        ),
        ("no name", with(|look| look["dark"]["theme"]["name"] = json!(""))),
        (
            "a colour by its name",
            with(|look| look["dark"]["theme"]["page"] = json!("red")),
        ),
        ("an accent without #", with(|look| look["accent"] = json!("ab76f0"))),
        ("no paint", with(|look| look["paint"] = json!(null))),
        ("no object", json!("x")),
        (
            "too much",
            with(|look| look["dark"]["theme"]["name"] = json!("a".repeat(12_288))),
        ),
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
            let look = with(|look| look["dark"]["theme"]["name"] = name.clone());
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
    let named = with(|look| look["dark"]["theme"]["name"] = json!("Zoë's & co"));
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

fn own(name: &str) -> Value {
    json!({ "name": name, "base": "dark", "page": "#17110c", "card": "#241b14", "accent": "#f07f3c", "cards": "raised" })
}

async fn change(app: &Application, user: &User, themes: Value) -> TestResponse {
    app.put(PAGE)
        .acting_as(user)
        .header("accept", "application/json")
        .json(json!({ "user": user.id, "themes": themes.to_string() }))
        .await
}

fn names(themes: &Value) -> Vec<&str> {
    let list = themes.as_array().unwrap().iter();
    list.map(|one| one["name"].as_str().unwrap()).collect()
}

/// As the page has it.
async fn list(app: &Application, user: &User) -> Value {
    let page = app.get(PAGE).acting_as(user).await;
    page.assert_inertia().prop("themes").unwrap().clone()
}

#[laravel::test]
async fn a_person_has_a_list_of_own_themes(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Viewer).create().await?;
    let other = User::factory().with_role(TeamRole::Viewer).create().await?;
    assert_eq!(list(&app, &user).await, json!([]));
    let added = json!([
        { "key": "a", "theme": own("Kopitiam"), "add": true },
        { "key": "b", "theme": own("Plum"), "add": true },
    ]);
    let answer = change(&app, &user, added.clone()).await.json();
    assert_eq!(names(&answer["themes"]), ["Kopitiam", "Plum"]);
    assert_eq!(answer["themes"][0]["key"], "a");
    // Nothing of a choice was sent, so there is none.
    assert_eq!(answer.get("at"), None);
    assert_eq!(kept(&user).await?, (0, Value::Null));

    // The same once more, as after an answer that got lost, changes nothing.
    assert_eq!(change(&app, &user, added).await.json(), answer);
    let more = json!([
        { "key": "a", "theme": own("Kopi") },
        { "key": "a", "theme": own("Older"), "add": true },
        { "key": "b", "theme": null },
        { "key": "c", "theme": null },
    ]);
    change(&app, &user, more).await.assert_ok();
    assert_eq!(names(&list(&app, &user).await), ["Kopi"]);
    // Another person has another list, also with the same key.
    change(&app, &other, json!([{ "key": "a", "theme": own("Sand") }]))
        .await
        .assert_ok();
    assert_eq!(names(&list(&app, &user).await), ["Kopi"]);
    assert_eq!(names(&list(&app, &other).await), ["Sand"]);
    change(&app, &user, json!([{ "key": "a", "theme": null }]))
        .await
        .assert_ok();
    assert_eq!(list(&app, &user).await, json!([]));
    assert_eq!(names(&list(&app, &other).await), ["Sand"]);
    // Only the page of themes has the list.
    let page = app.get("/settings/profile").acting_as(&user).await;
    assert_eq!(page.assert_inertia().prop("themes"), None);
    Ok(())
}

async fn save_both(app: &Application, user: &User, look: &Value, themes: Value, over: Option<i64>) -> TestResponse {
    app.put(PAGE)
        .acting_as(user)
        .header("accept", "application/json")
        .json(json!({ "user": user.id, "look": look.to_string(), "themes": themes.to_string(), "over": over }))
        .await
}

/// A choice that shows this own theme in the dark.
fn showing(key: &str, theme: &Value) -> Value {
    with(|look| {
        look["dark"]["theme"] = theme.clone();
        look["dark"]["theme"]["key"] = json!(key);
    })
}

fn add(key: &str) -> Value {
    json!({ "key": key, "theme": own(key), "add": true })
}

/// So that only one more has room.
async fn nineteen(app: &Application, user: &User) {
    let first: Vec<_> = (1..=19).map(|number| add(&format!("t{number}"))).collect();
    change(app, user, json!(first)).await.assert_ok();
}

#[laravel::test]
async fn there_is_room_for_twenty_themes(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Viewer).create().await?;
    nineteen(&app, &user).await;
    // The next one but one is named, and an edit still works.
    let more = json!([add("t20"), add("late"), { "key": "t1", "theme": own("New") }]);
    let answer = change(&app, &user, more).await.json();
    assert_eq!(answer["full"], json!(["late"]));
    assert_eq!(names(&answer["themes"])[0], "New");
    assert_eq!(answer["themes"].as_array().unwrap().len(), 20);
    // One goes, and only the first of two gets its place, also when the removal is named last.
    let two = json!([add("late"), add("later"), { "key": "t2", "theme": null }]);
    let answer = change(&app, &user, two).await.json();
    assert_eq!(answer["full"], json!(["later"]));
    assert_eq!(names(&answer["themes"]).last(), Some(&"late"));
    assert_eq!(answer["themes"].as_array().unwrap().len(), 20);
    Ok(())
}

#[laravel::test]
async fn a_choice_that_was_refused_changes_no_theme_that_is_there(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Viewer).create().await?;
    let start = json!([add("kopi"), add("plum")]);
    let at = save_both(&app, &user, &showing("kopi", &own("kopi")), start, None).await;
    let at = at.json()["at"].as_i64();
    // Another device edits the theme that shows on both.
    let red = showing("kopi", &own("Red"));
    let other = json!([{ "key": "kopi", "theme": own("Red") }]);
    let now = save_both(&app, &user, &red, other, at).await.json();
    assert_eq!(now["saved"], true);

    // This one was offline meanwhile. What it added is new, and the rest would write over the other device.
    let waited = json!([
        { "key": "kopi", "theme": own("Blue") },
        { "key": "plum", "theme": null },
        { "key": "gone", "theme": null },
        { "key": "kopi", "theme": own("Older"), "add": true },
        add("sand"),
    ]);
    let blue = showing("kopi", &own("Blue"));
    let answer = save_both(&app, &user, &blue, waited.clone(), at).await.json();
    assert_eq!((&answer["saved"], &answer["at"]), (&json!(false), &now["at"]));
    assert_eq!(answer["look"], red);
    assert_eq!(answer["held"], json!(["plum", "kopi"]));
    assert_eq!(names(&answer["themes"]), ["Red", "plum", "sand"]);
    assert_eq!(names(&list(&app, &user).await), ["Red", "plum", "sand"]);

    // Somebody says that it is the one of this device: all of it goes in.
    let answer = save_both(&app, &user, &blue, waited, None).await.json();
    assert_eq!(answer["saved"], true);
    assert_eq!(answer.get("held"), None);
    assert_eq!(names(&answer["themes"]), ["Blue", "sand"]);
    assert_eq!(kept(&user).await?.1, blue);
    Ok(())
}

#[laravel::test]
async fn a_theme_without_a_place_in_the_list_is_no_choice_of_the_account(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Viewer).create().await?;
    nineteen(&app, &user).await;
    let before = save_both(&app, &user, &chosen(), json!([add("t20")]), None)
        .await
        .json();
    let late = showing("late", &own("late"));
    let answer = save_both(&app, &user, &late, json!([add("late")]), None).await.json();
    assert_eq!((&answer["saved"], answer.get("at")), (&json!(false), None));
    assert_eq!(answer["full"], json!(["late"]));
    assert_eq!(kept(&user).await?, (before["at"].as_i64().unwrap(), chosen()));
    // In the dark it is another theme, but the browser has it there too.
    let light = with(|look| look["light"] = late["dark"].clone());
    let answer = save_both(&app, &user, &light, json!([add("late")]), None).await.json();
    assert_eq!(answer["saved"], false);
    // With room it is both.
    let more = json!([add("late"), { "key": "t1", "theme": null }]);
    let answer = save_both(&app, &user, &late, more, None).await.json();
    assert_eq!((&answer["saved"], answer.get("full")), (&json!(true), None));
    assert_eq!(kept(&user).await?.1, late);
    Ok(())
}

/// Two requests really run at the same time only with connections of their own, so these write into a database
/// of their own.
fn app_that_commits() -> Application {
    let usual = app::testing::configure().create();
    let database = &usual.config().database;
    let Source::Url(url) = &database.connections[&database.default].source else {
        panic!("the test database has no URL");
    };
    let mut url = Url::parse(url).unwrap();
    url.set_path(&format!("{}_looks", url.path()));
    app::testing::configure_without_transaction()
        .with_envs([("DATABASE_URL", url.as_str())])
        .create()
}

/// Until so many requests wait for a lock.
async fn wait_for_locks(count: i64) -> laravel::Result<()> {
    for _ in 0..500 {
        // Inside a transaction the activity is the one of the first look otherwise.
        db::query!("SELECT pg_stat_clear_snapshot()").statement().await?;
        let waiting = db::query!(
            "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'"
        )
        .select_as::<i64>()
        .await?
        .pop();
        if waiting >= Some(count) {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("{count} requests never waited");
}

#[laravel::test(app = app_that_commits)]
async fn two_devices_at_the_same_moment_are_one_after_the_other(app: Application) -> laravel::Result<()> {
    app.command("migrate:fresh --force").await.assert_successful();
    let user = User::factory().with_role(TeamRole::Viewer).create().await?;
    nineteen(&app, &user).await;

    // Nobody can write a theme before both have come as far as they can. Without a lock both have counted 19 then.
    let begun = tokio::sync::Notify::new();
    let hold = db::transaction(async |_| {
        db::query!("LOCK TABLE user_themes IN EXCLUSIVE MODE")
            .statement()
            .await?;
        begun.notify_one();
        wait_for_locks(2).await
    });
    let both = async {
        begun.notified().await;
        tokio::join!(
            change(&app, &user, json!([add("one")])),
            change(&app, &user, json!([add("two")]))
        )
    };
    let (held, (one, two)) = tokio::join!(hold, both);
    held?;
    let refused = [one.json(), two.json()].map(|answer| answer.get("full").is_some());
    assert_ne!(refused[0], refused[1]);
    assert_eq!(list(&app, &user).await.as_array().unwrap().len(), 20);

    // The list has nothing of a save whose choice is not in yet, so the two never differ for anybody.
    let blue = showing("t1", &own("Blue"));
    let hold = db::transaction(async |_| {
        db::query!("LOCK TABLE user_looks IN EXCLUSIVE MODE")
            .statement()
            .await?;
        begun.notify_one();
        wait_for_locks(1).await?;
        let names = db::query!("SELECT theme->>'name' FROM user_themes WHERE key = 't1'");
        names.select_as::<String>().await
    });
    let edit = async {
        begun.notified().await;
        save_both(&app, &user, &blue, json!([{ "key": "t1", "theme": own("Blue") }]), None).await
    };
    let (seen, saved) = tokio::join!(hold, edit);
    assert_eq!(seen?, ["t1"]);
    assert_eq!(saved.json()["saved"], true);
    assert_eq!(names(&list(&app, &user).await)[0], "Blue");
    Ok(())
}

#[laravel::test]
async fn an_own_theme_is_only_a_name_and_plain_colours(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Viewer).create().await?;
    let theme = |change: fn(&mut Value)| {
        let mut theme = own("Plum");
        change(&mut theme);
        json!([{ "key": "a", "theme": theme }])
    };
    let bad = [
        ("CSS", theme(|theme| theme["page"] = json!("url(https://example.com)"))),
        ("a tag", theme(|theme| theme["name"] = json!("<img src=x>"))),
        ("another name", theme(|theme| theme["css"] = json!("x"))),
        ("a style", theme(|theme| theme["cards"] = json!("glass"))),
        ("a menu", theme(|theme| theme["menu"] = json!("#14213a;x:y"))),
        ("a key with a sign", json!([{ "key": "a b", "theme": own("Plum") }])),
        ("a long key", json!([{ "key": "a".repeat(37), "theme": own("Plum") }])),
        ("no key", json!([{ "theme": own("Plum") }])),
        (
            "more than a theme",
            json!([{ "key": "a", "theme": own("Plum"), "css": "x" }]),
        ),
        ("no list", json!({ "key": "a", "theme": own("Plum") })),
        ("too much", json!([{ "key": "a", "theme": own(&"a".repeat(12_288)) }])),
    ];
    for (what, themes) in bad {
        let answer = change(&app, &user, themes).await;
        assert_eq!(answer.status(), 422, "{what}");
        assert!(answer.json()["errors"]["themes"].is_array(), "{what}");
    }
    app.assert_database_empty("user_themes").await;
    // A wrong theme in the list keeps the choice from being saved too, and the other way round.
    let good = json!([{ "key": "a", "theme": own("Plum") }]).to_string();
    for (look, themes) in [(chosen().to_string(), "x".to_owned()), ("x".to_owned(), good)] {
        let answer = app
            .put(PAGE)
            .acting_as(&user)
            .header("accept", "application/json")
            .json(json!({ "user": user.id, "look": look, "themes": themes }))
            .await;
        assert_eq!(answer.status(), 422);
    }
    app.assert_database_empty("user_looks").await;
    app.assert_database_empty("user_themes").await;
    Ok(())
}

#[laravel::test]
async fn a_correct_record_above_the_limit_is_refused(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Viewer).create().await?;
    let theme = json!([{ "key": "a", "theme": own("Plum") }]);
    for (part, record) in [("look", chosen()), ("themes", theme)] {
        for (more, status) in [(0, 200), (12_288, 422)] {
            // Spaces inside it change nothing but its size.
            let text = record.to_string().replacen(':', &format!(":{}", " ".repeat(more)), 1);
            let answer = app
                .put(PAGE)
                .acting_as(&user)
                .header("accept", "application/json")
                .json(json!({ "user": user.id, part: text }))
                .await;
            assert_eq!(answer.status(), status, "{part} {more}");
        }
    }
    Ok(())
}

#[test]
fn a_record_from_before_the_list_is_read() {
    let old = with(|look| {
        look["own"] = own("Plum");
        look["dark"] = json!({ "id": "own", "cards": null, "instead": { "id": "harbour", "cards": "flat" } });
    });
    let look: Look = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(serde_json::to_value(look).unwrap(), old);
}

#[laravel::test]
async fn the_menu_of_an_own_theme_is_in_the_list_and_one_without_it_stays_without(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Viewer).create().await?;
    let mut colours = own("Colour");
    colours["menu"] = json!("#14213a");
    let mut accent = own("Accent");
    accent["menu"] = json!("accent");
    let sent = [("a", own("Quiet")), ("b", colours), ("c", accent)];
    let changes: Vec<_> = sent
        .iter()
        .map(|(key, theme)| json!({ "key": key, "theme": theme }))
        .collect();
    change(&app, &user, json!(changes)).await.assert_ok();
    let whole: Vec<_> = sent
        .into_iter()
        .map(|(key, mut theme)| {
            theme["key"] = json!(key);
            theme
        })
        .collect();
    assert_eq!(list(&app, &user).await, json!(whole));
    Ok(())
}

#[test]
fn a_record_stays_as_it_was_sent() {
    let look: Look = serde_json::from_value(chosen()).unwrap();
    assert_eq!(serde_json::to_value(look).unwrap(), chosen());
}
