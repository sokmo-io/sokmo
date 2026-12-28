//! Protection of a site: the files that visitors send, and those that they open.

use crate::site_changes::{OLD, Shop};
use crate::site_protection::{
    HOUR, agent_reads, allow, answers, choose, last, now, pager, php_versions, prop, put, refused, row, seen, set_up,
    shop, site_prop, told, upkeep,
};
use crate::support;

use std::collections::BTreeMap;

use app::jobs::SetUpSite;
use app::models::{
    AccessToken, AuditLog, DeploymentStatus, Membership, PHP_PROGRAM, ProtectionNeed, Release, Runtime,
    SiteProtectionAllowance, Team, TeamRole, TokenScope, User,
};
use laravel::db::Json;
use laravel::model::{joined, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde_json::Value;
use sokmo_engine::FakeResponse;
use sokmo_engine::protection::{Check, Files, Hour, Refusal, RefusedFile, Row, Seen, SiteSums, Sums, Uploads};

const OWN_FILE: &str = "Your app loads a file of its own before each request (auto_prepend_file in public/.user.ini). \
                        PHP takes only one, so files are not checked when they arrive.";

async fn php_shop(app: &Application) -> laravel::Result<Shop> {
    let mut shop = shop(app).await?;
    let site = &mut shop.site;
    site.refresh().await?;
    update!(site {
        runtime: Runtime::Php,
        php_version: "8.4",
        binary_name: PHP_PROGRAM,
    })
    .await?;
    shop.runner.on_key("php.status", php_versions());
    Ok(shop)
}

fn checks(arrive: bool, open: bool) -> Option<Uploads> {
    Some(Uploads {
        arrive,
        open,
        paths: Vec::new(),
    })
}

/// The server refused so many files, each some hours ago. Nine reached the app each time.
fn files(shop: &Shop, own_prepend: bool, hours: &[(u64, u64)]) {
    server_says(shop, own_prepend, false, hours);
}

fn server_says(shop: &Shop, own_prepend: bool, no_file: bool, hours: &[(u64, u64)]) {
    let start = now() / HOUR * HOUR;
    let hours = hours.iter().map(|(ago, count)| {
        let hour = Hour {
            through: Some(900),
            refused: BTreeMap::from([(Check::Uploads, *count)]),
            visitors: BTreeMap::from([(Check::Uploads, 3)]),
            files: Some(Files {
                reached: 9,
                scripts: 1,
                unchecked: 2,
                at_least: false,
            }),
            ..Default::default()
        };
        (start - ago * HOUR, hour)
    });
    let sums = Sums {
        read_at: now(),
        sites: vec![SiteSums {
            site: shop.site.id,
            hours: hours.collect(),
            own_prepend,
            no_file,
        }],
    };
    let sums = serde_json::to_string(&sums).unwrap();
    answers(shop, "protection.sums", FakeResponse::ok().stdout(sums));
}

fn refused_files(shop: &Shop, rows: Vec<Row>, files: Vec<RefusedFile>) {
    let seen = Seen {
        read_at: now(),
        cut: false,
        rows: rows.into(),
        files: files.into(),
    };
    let seen = serde_json::to_string(&seen).unwrap();
    answers(shop, "protection.seen", FakeResponse::ok().stdout(seen));
}

fn file(at: Timestamp, why: Refusal, says: &str, path: &str, address: &str) -> RefusedFile {
    RefusedFile {
        at: u64::try_from(at.as_second()).unwrap(),
        why,
        says: says.into(),
        size: 2_150,
        path: path.into(),
        address: address.parse().unwrap(),
        refused: Some(true),
        never: false,
    }
}

/// The server shows `/import/a/b` for `/import/a%2Fb`, and PHP allows only the first of them.
#[laravel::test]
async fn a_page_that_nobody_can_allow_is_not_offered(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = php_shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    app.travel(1.hour());
    let at = laravel::now().timestamp();
    let (path, one) = ("/import/a/b", "203.0.113.24/32");
    let never = RefusedFile {
        never: true,
        ..file(at, Refusal::NoPicture, "jpg", path, one)
    };
    refused_files(&shop, vec![row(at, Check::Uploads, path, one, 1)], vec![never.clone()]);
    let answer = seen(&app, &shop, "").await;
    assert_eq!(answer["lines"][0]["allow"], json!(null));
    assert_eq!(
        (&answer["files"][0]["allow"], &answer["files"][0]["never"]),
        (&json!(null), &json!(true))
    );

    // Another visitor sent one to the page itself.
    let plain = file(at, Refusal::NoPicture, "jpg", path, one);
    refused_files(&shop, vec![row(at, Check::Uploads, path, one, 2)], vec![never, plain]);
    let answer = seen(&app, &shop, "").await;
    let page = json!({ "what": "path", "check": "uploads", "path": path });
    assert_eq!(
        (&answer["lines"][0]["allow"], &answer["files"][0]["allow"]),
        (&page, &page)
    );
    assert_eq!(
        (&answer["files"][1]["allow"], &answer["files"][0]["never"]),
        (&json!(null), &json!(false))
    );
    Ok(())
}

#[laravel::test]
async fn both_checks_of_files_follow_the_mode_and_go_off_alone(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = php_shop(&app).await?;
    assert_eq!(
        prop(&app, &shop).await["uploads"],
        json!({ "on": true, "arrive": { "on": true, "needs": null }, "open": { "on": true } })
    );
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    assert_eq!(last(&shop).uploads, checks(true, true));
    assert!(last(&shop).checks_uploads() && !last(&shop).opens_without_scripts());

    refused_files(&shop, vec![], vec![]);
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    assert!(last(&shop).checks_uploads() && last(&shop).opens_without_scripts());
    choose(&app, &shop, json!({ "uploads": { "arrive": false } })).await?;
    assert_eq!(last(&shop).uploads, checks(false, true));
    choose(&app, &shop, json!({ "uploads": { "arrive": true, "open": false } })).await?;
    assert_eq!(last(&shop).uploads, checks(true, false));
    choose(&app, &shop, json!({ "uploads": { "on": false } })).await?;
    assert_eq!(last(&shop).uploads, None);
    assert!(last(&shop).sign_in.is_some(), "the other checks go on");
    // What was chosen for each comes back with the switch over both.
    choose(&app, &shop, json!({ "uploads": { "on": true } })).await?;
    assert_eq!(last(&shop).uploads, checks(true, false));

    let log = AuditLog::query().filter(AuditLog::action.eq("site.protection"));
    let told = log.order_by(AuditLog::id).get().await?;
    let told: Vec<_> = told
        .iter()
        .map(|entry| entry.meta.clone().unwrap()["changed"].clone())
        .collect();
    assert_eq!(
        told[2..],
        [
            json!(["check of files that arrive off"]),
            json!(["check of files that arrive on", "open files without scripts off"]),
            json!(["checks of files off"]),
            json!(["checks of files on"]),
        ]
    );
    Ok(())
}

#[laravel::test]
async fn files_that_arrive_need_a_php_site(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    assert_eq!(last(&shop).uploads, checks(false, true));
    assert_eq!(prop(&app, &shop).await["uploads"]["arrive"]["needs"], "php");
    put(&app, &shop, json!({ "uploads": { "arrive": false } }))
        .await
        .assert_redirect();
    let (field, text) = refused(&app, &shop, json!({ "uploads": { "arrive": true } })).await;
    assert_eq!(
        (field.as_str(), text.as_str()),
        ("uploads.arrive", "This check needs a PHP site.")
    );
    // Nothing would be left of it.
    choose(&app, &shop, json!({ "uploads": { "open": false } })).await?;
    assert_eq!(last(&shop).uploads, None);
    Ok(())
}

#[laravel::test]
async fn an_app_with_a_file_of_its_own_keeps_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = php_shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    files(&shop, true, &[]);
    upkeep(&app, &shop).await;
    assert_eq!(prop(&app, &shop).await["uploads"]["arrive"]["needs"], "own_prepend");
    assert_eq!(agent_reads(&app, &shop).await?["uploads"]["arrive_needs"], OWN_FILE);
    assert!(
        last(&shop).checks_uploads(),
        "it begins by itself once that file is gone"
    );

    // Also while nothing else is checked: then only the server's answer can say that the file is gone.
    let nothing = json!({ "scanners": false, "limits": false, "uploads": { "arrive": false, "open": false } });
    choose(&app, &shop, nothing).await?;
    assert!(!last(&shop).is_active());
    let (field, text) = refused(&app, &shop, json!({ "uploads": { "arrive": true } })).await;
    assert_eq!((field.as_str(), text.as_str()), ("uploads.arrive", OWN_FILE));

    // A deploy took it away.
    files(&shop, false, &[]);
    upkeep(&app, &shop).await;
    assert_eq!(prop(&app, &shop).await["uploads"]["arrive"]["needs"], json!(null));
    choose(&app, &shop, json!({ "uploads": { "arrive": true, "open": true } })).await?;
    assert_eq!(last(&shop).uploads, checks(true, true));

    // Nobody looks at a site that is Off, so nobody knows it there.
    files(&shop, true, &[]);
    upkeep(&app, &shop).await;
    choose(&app, &shop, json!({ "mode": "off" })).await?;
    assert_eq!(prop(&app, &shop).await["uploads"]["arrive"]["needs"], json!(null));
    Ok(())
}

/// The server goes on trying, so the choice stays free.
#[laravel::test]
async fn a_site_says_that_its_server_cannot_keep_the_file(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = php_shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    server_says(&shop, false, true, &[]);
    upkeep(&app, &shop).await;
    assert_eq!(prop(&app, &shop).await["uploads"]["arrive"]["needs"], "file");
    let said = agent_reads(&app, &shop).await?["uploads"]["arrive_needs"].clone();
    assert!(
        said.as_str()
            .unwrap()
            .contains("files are not checked when they arrive"),
        "{said}"
    );
    choose(&app, &shop, json!({ "uploads": { "arrive": false } })).await?;
    choose(&app, &shop, json!({ "uploads": { "arrive": true } })).await?;
    assert_eq!(last(&shop).uploads, checks(true, true));

    // The app's own file is the reason that somebody can do something about.
    server_says(&shop, true, true, &[]);
    upkeep(&app, &shop).await;
    assert_eq!(prop(&app, &shop).await["uploads"]["arrive"]["needs"], "own_prepend");
    files(&shop, false, &[]);
    upkeep(&app, &shop).await;
    assert_eq!(prop(&app, &shop).await["uploads"]["arrive"]["needs"], json!(null));
    Ok(())
}

#[laravel::test]
async fn a_page_may_take_php_files_until_somebody_takes_it_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = php_shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let page = json!({ "what": "path", "check": "uploads", "path": "/plugins/upload" });
    allow(&app, &shop, page.clone())
        .await
        .assert_redirect()
        .assert_session_missing("errors");
    set_up(&app, &shop).await?;
    assert_eq!(last(&shop).uploads.unwrap().paths, ["/plugins/upload"]);
    let listed = prop(&app, &shop).await["allowed"][0].clone();
    assert_eq!(
        (&listed["what"], &listed["value"], &listed["check"], &listed["by"]),
        (
            &json!("path"),
            &json!("/plugins/upload"),
            &json!("uploads"),
            &json!(shop.owner.name)
        )
    );
    assert!(listed["at"].is_string());
    let diary = AuditLog::query().filter(AuditLog::action.eq("site.protection.allow"));
    let diary = diary.first().await?.or_abort(404)?;
    assert_eq!(
        diary.meta.unwrap(),
        json!({ "what": "path", "values": ["/plugins/upload"], "check": "uploads" })
    );

    // The limit of the whole site is another list.
    allow(&app, &shop, json!({ "what": "path", "path": "/plugins/upload" }))
        .await
        .assert_redirect();
    assert_eq!(SiteProtectionAllowance::query().count().await?, 2);
    set_up(&app, &shop).await?;
    assert_eq!(last(&shop).uploads.unwrap().paths.len(), 1);

    let (_, path) = refused_page(
        &app,
        &shop,
        json!({ "what": "path", "check": "uploads", "path": "/x\"; }" }),
    )
    .await;
    assert!(path.starts_with("Write a page such as"), "{path}");
    // A page is all that can be allowed: not a visitor, and no kind of file.
    let (field, _) = refused_page(
        &app,
        &shop,
        json!({ "what": "address", "check": "uploads", "addresses": ["203.0.113.4"] }),
    )
    .await;
    assert_eq!(field, "check");
    let (field, _) = refused_page(&app, &shop, json!({ "what": "pages", "check": "uploads" })).await;
    assert_eq!(field, "check");

    // Not in the middle of a deploy.
    let release = Release::find_or_fail(shop.fresh().await?.current_release_id.or_abort(404)?).await?;
    let mut deploy = support::deployed(&shop.site, &release, DeploymentStatus::Running).await?;
    let undo = shop.path(&format!("/protection/allowed/{}", listed["id"].as_str().unwrap()));
    app.delete(&undo).acting_as(&shop.owner).await.assert_invalid(&["mode"]);
    assert_eq!(SiteProtectionAllowance::query().count().await?, 2);
    update!(deploy {
        status: DeploymentStatus::Succeeded
    })
    .await?;
    app.delete(&undo).acting_as(&shop.owner).await.assert_redirect();
    set_up(&app, &shop).await?;
    assert_eq!(last(&shop).uploads, checks(true, true));

    let server = &mut shop.server;
    update!(server {
        agent_version: Some("0.15.0")
    })
    .await?;
    let (field, text) = refused_page(&app, &shop, page).await;
    assert_eq!(field, "mode");
    assert!(text.starts_with("This needs sokmo-agent 0.16.0"), "{text}");
    Ok(())
}

async fn refused_page(app: &Application, shop: &Shop, body: Value) -> (String, String) {
    app.travel(6.seconds());
    let answer = app.post(shop.path("/protection/allowed")).acting_as(&shop.owner);
    let answer = Box::pin(answer.header("accept", "application/json").json(body).into_future()).await;
    let errors = answer.json()["errors"].clone();
    let (field, texts) = errors
        .as_object()
        .and_then(|errors| errors.iter().next())
        .expect("no refusal");
    (field.clone(), texts[0].as_str().unwrap_or_default().to_owned())
}

#[laravel::test]
async fn refused_files_are_shown_and_not_kept(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = php_shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    // A page without the limit of the whole site still takes no scripts.
    allow(&app, &shop, json!({ "what": "path", "path": "/profile/photo" }))
        .await
        .assert_redirect();
    app.travel(1.hour());
    let at = laravel::now().timestamp();
    let (one, two) = ("203.0.113.24/32", "2001:db8:4f::/64");
    refused_files(
        &shop,
        vec![
            row(at, Check::Uploads, "/profile/photo", one, 3),
            row(at, Check::Uploads, "/documents", two, 1),
        ],
        vec![
            file(at.minus(2.days()), Refusal::Script, "php", "/profile/photo", one),
            RefusedFile {
                refused: Some(false),
                ..file(at.minus(9.minutes()), Refusal::NoPicture, "jpg", "/profile/photo", one)
            },
            RefusedFile {
                refused: None,
                ..file(at.minus(8.minutes()), Refusal::Script, "php", "/files/…/add", two)
            },
            file(at, Refusal::ServerFile, "", "/documents", two),
        ],
    );
    let answer = seen(&app, &shop, "").await;
    let page = json!({ "what": "path", "check": "uploads", "path": "/profile/photo" });
    let line = &answer["lines"][0];
    assert_eq!(
        (&line["check"], &line["paths"], &line["count"], &line["always"]),
        (
            &json!("uploads"),
            &json!(["/profile/photo", "/documents"]),
            &json!(4),
            &json!(false)
        )
    );
    assert_eq!(line["allow"], page);
    let files = answer["files"].as_array().unwrap();
    assert_eq!(files.len(), 3, "the newest first, and only from today: {files:?}");
    let short = |file: &Value| {
        json!([
            file["why"],
            file["says"],
            file["address"],
            file["same_visitor"],
            file["allow"]
        ])
    };
    assert_eq!(
        short(&files[0]),
        json!(["server_file", "", "2001:db8:4f::/64", 1, null]),
        "it can never be allowed"
    );
    assert_eq!(short(&files[1])[4], json!(null), "nobody can allow a shortened page");
    assert_eq!(short(&files[2]), json!(["no_picture", "jpg", "203.0.113.24", 3, page]));
    let refused = files.iter().map(|file| file["refused"].clone());
    assert_eq!(
        refused.collect::<Vec<_>>(),
        [json!(true), json!(null), json!(false)],
        "as the server says it, whatever the mode is"
    );
    assert_eq!(
        (&files[2]["size"], &files[2]["path"]),
        (&json!(2150), &json!("/profile/photo"))
    );

    // Its own button works as it is, and then there is nothing more to allow.
    allow(&app, &shop, page)
        .await
        .assert_redirect()
        .assert_session_missing("errors");
    let again = seen(&app, &shop, "").await;
    assert_eq!(
        (&again["lines"][0]["allow"], &again["files"][2]["allow"]),
        (&json!(null), &json!(null))
    );

    // The files say that no page helps here.
    let only = file(at, Refusal::ServerFile, "", "/documents", two);
    refused_files(&shop, vec![row(at, Check::Uploads, "/documents", two, 1)], vec![only]);
    assert_eq!(seen(&app, &shop, "").await["lines"][0]["allow"], json!(null));

    let saved = laravel::db::query!(
        "SELECT COALESCE((SELECT string_agg(sites::text, '') FROM sites), '')
             || COALESCE((SELECT string_agg(hours::text, '') FROM site_protection_days), '')
             || COALESCE((SELECT string_agg(meta::text, '') FROM audit_logs), '')"
    )
    .select_as::<(String,)>()
    .await?;
    assert!(!saved[0].0.contains("203.0.113.24"), "{}", saved[0].0);
    Ok(())
}

#[laravel::test]
async fn far_more_refused_files_than_usual_are_told_once(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = php_shop(&app).await?;
    pager(&shop).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    app.travel(8.days());
    files(&shop, false, &[(30, 2), (0, 49)]);
    upkeep(&app, &shop).await;
    assert!(told().await?.is_empty());
    files(&shop, false, &[(30, 2), (0, 64)]);
    upkeep(&app, &shop).await;
    upkeep(&app, &shop).await;
    let words = told().await?;
    assert_eq!(words.len(), 1, "{words:?}");
    assert_eq!(
        words[0].0,
        format!("Protection of {OLD} refuses far more files than usual")
    );
    assert!(
        words[0]
            .1
            .starts_with("Protection has refused 64 files from 3 addresses since ")
            && words[0].1.ends_with(". In the 7 days before, it was 2."),
        "{}",
        words[0].1
    );
    assert_eq!(prop(&app, &shop).await["alert"]["check"], "uploads");
    assert_eq!(site_prop(&app, &shop).await["to_look_at"]["protection"], true);

    // Another check has nothing to do with it.
    put(&app, &shop, json!({ "limits": false })).await.assert_redirect();
    set_up(&app, &shop).await?;
    assert_eq!(prop(&app, &shop).await["alert"]["check"], "uploads");
    put(&app, &shop, json!({ "keep": "uploads" })).await.assert_redirect();
    assert_eq!(prop(&app, &shop).await["alert"], json!(null));
    assert!(last(&shop).checks_uploads());
    Ok(())
}

#[laravel::test]
async fn a_file_that_watch_found_is_to_look_at(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = php_shop(&app).await?;
    pager(&shop).await?;
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    app.travel(7.days());
    files(&shop, false, &[(0, 3)]);
    upkeep(&app, &shop).await;
    let words = told().await?;
    assert_eq!(
        words[0].1,
        "Protection would have refused 3 files. Review the result, then turn Protection on."
    );
    assert_eq!(shop.fresh().await?.protection_needs, Some(ProtectionNeed::Look));

    // What only watched is marked once it refuses.
    refused_files(&shop, vec![], vec![]);
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let hour = prop(&app, &shop).await["hours"][0].clone();
    assert_eq!((&hour["uploads"], &hour["only_counted"]), (&json!(3), &json!(true)));
    app.travel(2.hours());
    files(&shop, false, &[(0, 2)]);
    upkeep(&app, &shop).await;
    let hours = prop(&app, &shop).await["hours"].clone();
    assert_eq!(hours[1].get("only_counted"), None, "{hours}");
    assert_eq!(
        hours[1]["files"],
        json!({ "reached": 9, "scripts": 1, "unchecked": 2, "at_least": false })
    );
    Ok(())
}

#[laravel::test]
async fn an_agent_reads_and_sets_the_checks_of_files(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = php_shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    files(&shop, false, &[(30, 5), (1, 3), (0, 4)]);
    upkeep(&app, &shop).await;
    let said = agent_reads(&app, &shop).await?;
    assert_eq!(said["refused_in_24_hours"], json!({ "uploads": 7 }));
    assert_eq!(
        said["uploads"],
        json!({ "on": true, "arrive": true, "open_without_scripts": true, "reached_in_24_hours": 18,
            "with_scripts_in_24_hours": 2, "not_checked_in_24_hours": 4 })
    );

    let admin = AccessToken::issue(&shop.owner, "manager", TokenScope::Admin).await?;
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "set_protection",
        "arguments": { "site_id": shop.site.id, "check_files_that_arrive": false,
            "open_files_without_scripts": true } } });
    let set = app
        .post("/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .token(&admin.plain_text)
        .body(body.to_string())
        .await
        .json();
    let set = &set["result"]["structuredContent"]["uploads"];
    assert_eq!(
        (&set["arrive"], &set["open_without_scripts"]),
        (&json!(false), &json!(true))
    );
    set_up(&app, &shop).await?;
    assert_eq!(last(&shop).uploads, checks(false, true));
    Ok(())
}

/// Settings that a panel saved before there was this check.
#[laravel::test]
async fn older_settings_get_both_checks(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let shop = php_shop(&app).await?;
    laravel::db::query!("UPDATE sites SET protection = '{{\"limits\": false}}'")
        .statement()
        .await?;
    let site = shop.fresh().await?;
    assert_eq!(site.protection.uploads, Default::default());
    assert_eq!(site.protection, Json(site.protection.0.clone()));
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    assert_eq!(last(&shop).uploads, checks(true, true));
    queue.assert_pushed_times::<SetUpSite>(1);
    Ok(())
}

/// Somebody looks for this after a problem, so it must not read like a page without a limit.
#[laravel::test]
async fn the_diary_says_who_let_a_page_take_scripts(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = php_shop(&app).await?;
    let domain = &shop.site.domain;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let page = json!({ "what": "path", "check": "uploads", "path": "/profile/photo" });
    allow(&app, &shop, page).await.assert_redirect();
    allow(&app, &shop, json!({ "what": "path", "path": "/invoices" }))
        .await
        .assert_redirect();
    let one = SiteProtectionAllowance::query()
        .filter(SiteProtectionAllowance::value.eq("/profile/photo"))
        .first()
        .await?
        .or_abort(404)?;
    app.delete(shop.path(&format!("/protection/allowed/{}", one.public_id)))
        .acting_as(&shop.owner)
        .await
        .assert_redirect();
    let expected = [
        format!("stopped /profile/photo of {domain} from taking scripts."),
        format!("let the protection of {domain} allow /invoices."),
        format!("let /profile/photo of {domain} take scripts."),
    ];
    let (overview, diary) = said(&app, &shop.owner).await;
    let turned_on = format!("turned Protection on for {domain}.");
    for words in [overview, diary] {
        assert_eq!(words[..3], expected);
        assert!(words.contains(&turned_on), "{words:?}");
    }
    Ok(())
}

/// The sentences on the overview and in the Diary, newest first.
async fn said(app: &Application, user: &User) -> (Vec<String>, Vec<String>) {
    let props = async |path: &str| {
        let page = app.get(path).acting_as(user).await;
        page.assert_ok().assert_inertia().page().props.clone()
    };
    let words = |entries: &Value, key: &str| -> Vec<String> {
        let entries = entries.as_array().unwrap().iter();
        entries
            .map(|entry| {
                entry
                    .pointer(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect()
    };
    (
        words(&props("/").await["diary"], "/text"),
        words(&props("/audit").await["entries"], "/meta/words"),
    )
}

#[laravel::test]
async fn only_who_may_manage_reads_the_address_of_a_visitor(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = php_shop(&app).await?;
    let domain = &shop.site.domain;
    let address = "203.0.113.80";
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let new = json!({ "what": "address", "check": "sign_in", "addresses": [address] });
    allow(&app, &shop, new).await.assert_redirect();
    let team = Team::find_or_fail(shop.site.team_id).await?;

    for (role, sees) in [
        (TeamRole::Admin, true),
        (TeamRole::Deployer, false),
        (TeamRole::Viewer, false),
    ] {
        let user = User::factory().create().current_team_id(team.id).await?;
        user.teams().attach((team.id, joined!(Membership { role }))).await?;
        let user = &user;
        let who = if sees { address } else { "a visitor's address" };
        let expected = format!("let the protection of {domain} allow {who}.");
        let (overview, diary) = said(&app, user).await;
        assert_eq!((&overview[0], &diary[0]), (&expected, &expected));
        for path in [
            "/",
            "/audit",
            "/audit?q=203.0.113.80",
            "/sites/protection",
            &shop.path("/protection"),
        ] {
            let page = app.get(path).acting_as(user).await;
            let props = json!(page.assert_ok().assert_inertia().page().props).to_string();
            let own_search = path.contains("?q=");
            assert_eq!(props.contains(address), sees && !own_search, "{path}");
        }
    }
    Ok(())
}
