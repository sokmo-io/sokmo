//! Protection of a site: scanners and visitors who send too many requests.

use crate::site_changes::{OLD, Shop, shop_with_agent};
use crate::support;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use app::actions::deployments::Actor;
use app::actions::site_arrival::{Behind, BehindOf};
use app::actions::{deployments, protection_sums, retention, site_protection};
use app::jobs::{ReadLiveCode, ReadRelease, RunDeployment, ServerUpkeep, SetUpSite};
use app::models::{
    AccessToken, AppFacts, AuditLog, Deployment, DeploymentStatus, LiveCode, Membership, ProtectionMode,
    ProtectionNeed, Release, Runtime, Server, SetupStatus, Site, SiteAppReading, SiteProtectionAllowance,
    SiteProtectionDay, TeamRole, TokenScope, Trigger, User, WebServer,
};
use app::notifications::{Channel, ChannelKind, ChannelSecrets, EventType};
use app::services::github::GitHub;
use app::services::remote::Remote;
use laravel::db::Json;
use laravel::model::{create, joined, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde_json::Value;
use sokmo_engine::protection::{Check, Hour, PROTECTION_AGENT, Protection, Row, Seen, SiteSums, Sums};
use sokmo_engine::{Arrival, FakeHealth, FakeResponse, RemoteCommand};
use sokmo_github::FakeHttpClient;

pub(crate) const HOUR: u64 = 3_600;
const OFFICE: &str = "203.0.113.80/32";

/// A site whose code was read and that has none of the pages.
pub(crate) async fn shop(app: &Application) -> laravel::Result<Shop> {
    let mut shop = Box::pin(shop_with_agent(app, vec![FakeHealth::Status(200); 9], "0.16.0")).await?;
    let server = &mut shop.server;
    update!(server {
        agent_version: Some("0.16.0"),
        web_server: WebServer::Nginx,
    })
    .await?;
    app.travel_to("2026-12-01T10:20:00Z".parse::<Timestamp>()?);
    was_read(&shop, Some(vec![]), false).await?;
    Ok(shop)
}

async fn was_read(shop: &Shop, pages: Option<Vec<Check>>, livewire: bool) -> laravel::Result<()> {
    let mut site = shop.fresh().await?;
    let release_id = site.current_release_id.or_abort(404)?;
    let code = pages.map(|pages| LiveCode {
        release_id,
        laravel_major: None,
        pages: Some(pages),
        livewire,
        horizon: None,
    });
    update!(site {
        protection_code: code.map(|code| Json(Box::new(code)))
    })
    .await?;
    Ok(())
}

pub(crate) async fn put(app: &Application, shop: &Shop, body: Value) -> TestResponse {
    // Ten changes a minute are allowed.
    app.travel(6.seconds());
    Box::pin(
        app.put(shop.path("/protection"))
            .acting_as(&shop.owner)
            .json(body)
            .into_future(),
    )
    .await
}

pub(crate) async fn allow(app: &Application, shop: &Shop, body: Value) -> TestResponse {
    Box::pin(
        app.post(shop.path("/protection/allowed"))
            .acting_as(&shop.owner)
            .json(body)
            .into_future(),
    )
    .await
}

pub(crate) async fn set_up(app: &Application, shop: &Shop) -> laravel::Result<Site> {
    // Boxed: a long test calls this often, and its stack keeps room for each call.
    Box::pin(async {
        let site = shop.fresh().await?;
        Box::pin(app.job(SetUpSite { site_id: site.id }).into_future())
            .await
            .assert_succeeded();
        let site = shop.fresh().await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
        Ok(site)
    })
    .await
}

/// Saves it and brings it to the server.
pub(crate) async fn choose(app: &Application, shop: &Shop, body: Value) -> laravel::Result<Site> {
    // Boxed, as in `set_up`.
    Box::pin(async {
        put(app, shop, body)
            .await
            .assert_redirect()
            .assert_session_missing("errors");
        set_up(app, shop).await
    })
    .await
}

pub(crate) async fn prop(app: &Application, shop: &Shop) -> Value {
    let page = Box::pin(app.get(shop.path("/protection")).acting_as(&shop.owner).into_future()).await;
    page.assert_ok().assert_inertia().page().props["protection"].clone()
}

pub(crate) async fn site_prop(app: &Application, shop: &Shop) -> Value {
    let page = Box::pin(app.get(shop.path("")).acting_as(&shop.owner).into_future()).await;
    page.assert_ok().assert_inertia().page().props["site"].clone()
}

pub(crate) async fn seen(app: &Application, shop: &Shop, query: &str) -> Value {
    let path = shop.path(&format!("/protection/seen{query}"));
    let answer = Box::pin(app.get(path).acting_as(&shop.owner).into_future()).await;
    answer.assert_ok().json()
}

pub(crate) async fn upkeep(app: &Application, shop: &Shop) {
    let server_id = shop.server.id;
    Box::pin(app.job(ServerUpkeep { server_id }).into_future())
        .await
        .assert_succeeded();
}

/// A setup of a PHP site asks which versions are there.
pub(crate) fn php_versions() -> FakeResponse {
    let version = json!({ "version": "8.4", "release": "8.4.14", "ready": true, "sites": [], "in_use": false });
    let status = json!({ "versions": [version], "terminal": null, "suggested": null });
    FakeResponse::ok().stdout(status.to_string())
}

/// From now on the server answers so.
pub(crate) fn answers(shop: &Shop, key: &str, response: FakeResponse) {
    let version = FakeResponse::ok().stdout("sokmo-agent 0.16.0 protocol 1 configured");
    shop.runner
        .forget_answers()
        .on_key("agent.version", version)
        .on_key("php.status", php_versions())
        .on_key(key, response);
}

/// What the server got last.
pub(crate) fn last(shop: &Shop) -> Protection {
    let sent = shop.sent("protection.apply");
    serde_json::from_str(sent.last().expect("nothing was sent")).unwrap()
}

fn seconds(at: Timestamp) -> u64 {
    u64::try_from(at.as_second()).unwrap()
}

pub(crate) fn now() -> u64 {
    seconds(laravel::now().timestamp())
}

/// The server counted so many refused sign-ins, each some hours ago.
fn counted(shop: &Shop, hours: &[(u64, u64)]) {
    let start = now() / HOUR * HOUR;
    let hours = hours.iter().map(|(ago, count)| {
        let hour = Hour {
            through: Some(900),
            refused: BTreeMap::from([(Check::SignIn, *count)]),
            visitors: BTreeMap::from([(Check::SignIn, 3)]),
            ..Default::default()
        };
        (start - ago * HOUR, hour)
    });
    let sums = Sums {
        read_at: now(),
        sites: vec![
            SiteSums {
                site: shop.site.id,
                hours: hours.collect(),
                own_prepend: false,
                no_file: false,
            },
            // A server speaks only about its own sites.
            SiteSums {
                site: shop.site.id + 999,
                hours: BTreeMap::from([(start, Hour::default())]),
                own_prepend: false,
                no_file: false,
            },
        ],
    };
    let sums = serde_json::to_string(&sums).unwrap();
    answers(shop, "protection.sums", FakeResponse::ok().stdout(sums));
}

pub(crate) fn row(at: Timestamp, check: Check, path: &str, address: &str, count: u64) -> Row {
    Row {
        at: seconds(at) / 300 * 300,
        check,
        path: path.into(),
        address: address.parse().unwrap(),
        count,
        most: count.min(28),
    }
}

fn rows(shop: &Shop, rows: Vec<Row>) {
    let seen = Seen {
        read_at: now(),
        cut: false,
        rows: rows.into(),
        files: Vec::new().into(),
    };
    let seen = serde_json::to_string(&seen).unwrap();
    answers(shop, "protection.seen", FakeResponse::ok().stdout(seen));
}

#[laravel::test]
async fn it_is_off_until_somebody_chooses(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let shop = shop(&app).await?;
    let first = prop(&app, &shop).await;
    assert_eq!((&first["mode"], &first["watch"]), (&json!("off"), &json!(null)));
    assert_eq!(
        first["limits"]["sign_in"],
        json!({
            "on": true, "path": "/login", "per_minute": 5, "steps": [3, 5, 10, 15, 20, 30, 45, 60],
            "only_watches": false, "unseen": null,
        })
    );
    assert_eq!(
        first["limits"]["site"],
        json!({ "on": true, "per_minute": 300, "steps": [60, 120, 300, 600, 1200, 2000, 3000, 6000] })
    );
    assert_eq!(first["scanners"], json!({ "on": true, "has": [], "unread": false }));

    // A setup says nothing about it to the server.
    set_up(&app, &shop).await?;
    upkeep(&app, &shop).await;
    assert!(!shop.runner.keys().iter().any(|key| key.starts_with("protection.")));

    // Settings of a site that is off are only kept.
    let pushed = queue.pushed::<SetUpSite>().len();
    put(
        &app,
        &shop,
        json!({ "sign_in": { "per_minute": 10 }, "scanners": false }),
    )
    .await
    .assert_redirect()
    .assert_session_missing("errors");
    assert_eq!(queue.pushed::<SetUpSite>().len(), pushed);
    let site = shop.fresh().await?;
    assert_eq!(site.protection.sign_in.per_minute, 10);
    assert_eq!(site.protection_mode, ProtectionMode::Off);
    Ok(())
}

#[laravel::test]
async fn it_watches_refuses_and_goes_off_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    let site = choose(&app, &shop, json!({ "mode": "watch" })).await?;
    let sent = last(&shop);
    assert_eq!(serde_json::to_value(&sent)?["mode"], "watch");
    assert_eq!(sent.pages, Check::PAGES);
    let limit = sent.sign_in.clone().unwrap();
    assert_eq!((limit.path.as_str(), limit.per_minute), ("/login", 5));
    assert_eq!(sent.site.as_ref().unwrap().per_minute, 300);
    assert_eq!(*site.protection_sent.unwrap().0, sent);
    let page = prop(&app, &shop).await;
    assert_eq!(page["watch"]["over"], false);
    assert_eq!(page["watch"]["started_at"], page["since"]);

    rows(&shop, vec![]);
    choose(&app, &shop, json!({ "mode": "on", "site": { "per_minute": 600 } })).await?;
    assert_eq!(serde_json::to_value(last(&shop))?["mode"], "on");
    assert_eq!(last(&shop).site.unwrap().per_minute, 600);
    assert_eq!(prop(&app, &shop).await["watch"], json!(null));

    // Each check by itself, and both limits.
    choose(&app, &shop, json!({ "sign_in": { "on": false } })).await?;
    assert!(last(&shop).sign_in.is_none() && last(&shop).site.is_some());
    choose(&app, &shop, json!({ "limits": false })).await?;
    assert!(last(&shop).site.is_none());
    choose(&app, &shop, json!({ "scanners": false })).await?;
    assert!(last(&shop).pages.is_empty());

    choose(&app, &shop, json!({ "mode": "off" })).await?;
    assert_eq!(last(&shop), Protection::default());

    let log = AuditLog::query().filter(AuditLog::action.eq("site.protection"));
    let told: Vec<_> = log.order_by(AuditLog::id).get().await?;
    let told: Vec<_> = told.iter().map(|entry| entry.meta.clone().unwrap()).collect();
    assert_eq!(told[0], json!({ "changed": [], "from": "off", "to": "watch" }));
    assert_eq!(told[1]["changed"], json!(["limit of the whole site 600 a minute"]));
    assert_eq!(told[2], json!({ "changed": ["sign-in limit off"] }));
    assert_eq!(told.len(), 6);

    // The same again asks nothing of the server.
    let before = shop.runner.keys().len();
    put(&app, &shop, json!({ "mode": "off" })).await.assert_redirect();
    assert_eq!(shop.runner.keys().len(), before);
    assert_eq!(
        AuditLog::query()
            .filter(AuditLog::action.eq("site.protection"))
            .count()
            .await?,
        6
    );
    Ok(())
}

#[laravel::test]
async fn wrong_settings_are_refused_and_change_nothing(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mut shop = shop(&app).await?;
    for (body, field) in [
        (json!({ "sign_in": { "per_minute": 7 } }), "sign_in.per_minute"),
        (json!({ "sign_in": { "per_minute": 61 } }), "sign_in.per_minute"),
        (json!({ "site": { "per_minute": 6001 } }), "site.per_minute"),
        (json!({ "sign_in": { "path": "login" } }), "sign_in.path"),
        (json!({ "sign_in": { "path": "/login;\n" } }), "sign_in.path"),
        (json!({ "mode": "everything" }), "mode"),
    ] {
        put(&app, &shop, body).await.assert_invalid(&[field]);
    }
    let (_, text) = refused(&app, &shop, json!({ "sign_in": { "per_minute": 7 } })).await;
    assert_eq!(text, "Choose 3, 5, 10, 15, 20, 30, 45 or 60.");
    let (_, text) = refused(&app, &shop, json!({ "site": { "per_minute": 7 } })).await;
    assert_eq!(text, "Choose 60, 120, 300, 600, 1,200, 2,000, 3,000 or 6,000.");

    // Something else happens on the site.
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    let release = Release::find_or_fail(shop.fresh().await?.current_release_id.or_abort(404)?).await?;
    let deploy = support::deployed(&shop.site, &release, DeploymentStatus::Running).await?;
    let (field, text) = refused(&app, &shop, json!({ "mode": "off" })).await;
    assert_eq!(field, "mode");
    assert!(text.starts_with("Wait for the deploy"), "{text}");
    Deployment::query()
        .filter(Deployment::id.eq(deploy.id))
        .delete()
        .await?;

    let site = &mut shop.site;
    update!(site {
        removing_at: Some(laravel::now().timestamp())
    })
    .await?;
    let (_, text) = refused(&app, &shop, json!({ "mode": "off" })).await;
    assert_eq!(text, "This site is being removed.");
    let site = shop.fresh().await?;
    assert_eq!(site.protection_mode, ProtectionMode::Watch);
    queue.assert_pushed_times::<SetUpSite>(1);
    Ok(())
}

/// The field and the words of the only refusal.
pub(crate) async fn refused(app: &Application, shop: &Shop, body: Value) -> (String, String) {
    app.travel(6.seconds());
    let answer = app.put(shop.path("/protection")).acting_as(&shop.owner);
    let answer = Box::pin(answer.header("accept", "application/json").json(body).into_future()).await;
    let errors = answer.json()["errors"].clone();
    let (field, texts) = errors
        .as_object()
        .and_then(|errors| errors.iter().next())
        .expect("no refusal");
    (field.clone(), texts[0].as_str().unwrap_or_default().to_owned())
}

#[laravel::test]
async fn only_people_who_manage_the_site_change_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    let mut viewer = User::factory().create().await?;
    viewer
        .teams()
        .attach((shop.team.id, joined!(Membership { role: TeamRole::Viewer })))
        .await?;
    update!(viewer {
        current_team_id: shop.team.id
    })
    .await?;
    app.get(shop.path("/protection")).acting_as(&viewer).await.assert_ok();
    app.get(shop.path("/protection/seen"))
        .acting_as(&viewer)
        .await
        .assert_forbidden();
    app.put(shop.path("/protection"))
        .acting_as(&viewer)
        .json(json!({ "mode": "on" }))
        .await
        .assert_forbidden();
    app.post(shop.path("/protection/allowed"))
        .acting_as(&viewer)
        .json(json!({ "what": "path", "path": "/x" }))
        .await
        .assert_forbidden();
    allow(&app, &shop, json!({ "what": "path", "path": "/invoices/*" }))
        .await
        .assert_redirect();
    let allowance = SiteProtectionAllowance::query().first().await?.or_abort(404)?;
    let undo = shop.path(&format!("/protection/allowed/{}", allowance.public_id));
    app.delete(&undo).acting_as(&viewer).await.assert_forbidden();

    // Another team finds nothing, and no key of one site opens another.
    let (stranger, team) = support::owner().await?;
    app.get(shop.path("/protection"))
        .acting_as(&stranger)
        .await
        .assert_not_found();
    let (other, _) = support::site_with_releases(&team, 1).await?;
    app.delete(format!(
        "/sites/{}/protection/allowed/{}",
        other.public_id, allowance.public_id
    ))
    .acting_as(&stranger)
    .await
    .assert_not_found();
    assert!(SiteProtectionAllowance::find(allowance.id).await?.is_some());
    Ok(())
}

#[laravel::test]
async fn an_older_agent_is_not_offered_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app).await?;
    assert_eq!(site_prop(&app, &shop).await["protection"], "off");
    let server = &mut shop.server;
    update!(server {
        agent_version: Some("0.15.0")
    })
    .await?;
    assert_eq!(site_prop(&app, &shop).await["protection"], json!(null));
    app.get(shop.path("/protection"))
        .acting_as(&shop.owner)
        .await
        .assert_not_found();
    app.get(shop.path("/protection/seen"))
        .acting_as(&shop.owner)
        .await
        .assert_not_found();
    let (field, text) = refused(&app, &shop, json!({ "mode": "on" })).await;
    assert_eq!(field, "mode");
    assert_eq!(
        text,
        "This needs sokmo-agent 0.16.0 or newer. The server installs it by itself within a day."
    );
    Ok(())
}

#[laravel::test]
async fn pages_that_the_app_has_are_not_checked(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let shop = shop(&app).await?;
    was_read(&shop, Some(vec![Check::Wordpress]), true).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    assert_eq!(last(&shop).pages, [Check::SecretFiles, Check::DatabaseTools]);
    let page = prop(&app, &shop).await;
    assert_eq!(page["scanners"]["has"], json!(["wordpress"]));
    assert_eq!(page["limits"]["sign_in"]["unseen"], "livewire");
    queue.assert_not_pushed::<ReadLiveCode>();

    // Nobody read the code yet: only secret files, and the code is read now.
    was_read(&shop, None, false).await?;
    choose(&app, &shop, json!({ "scanners": true, "site": { "per_minute": 600 } })).await?;
    assert_eq!(last(&shop).pages, [Check::SecretFiles]);
    assert_eq!(prop(&app, &shop).await["scanners"]["unread"], true);
    queue.assert_pushed_times::<ReadLiveCode>(1);

    // It was read. The next visit of the server brings it there, once.
    was_read(&shop, Some(vec![]), false).await?;
    counted(&shop, &[]);
    upkeep(&app, &shop).await;
    assert_eq!(last(&shop).pages, Check::PAGES);
    let sent = shop.sent("protection.apply").len();
    upkeep(&app, &shop).await;
    assert_eq!(shop.sent("protection.apply").len(), sent);
    Ok(())
}

/// What happens at each step when a protected site moves behind Cloudflare, and back.
#[laravel::test]
async fn a_move_behind_cloudflare_and_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    assert!(last(&shop).sign_in.is_some());
    counted(&shop, &[]);

    // 1. The domain leads to Cloudflare, and the setting still says "straight": no limit until it is right.
    let behind = |behind: Option<Behind>| Json(behind.map(|by| (OLD.to_owned(), by)).into_iter().collect::<BehindOf>());
    let site = &mut shop.site;
    site.refresh().await?;
    update!(site {
        behind: behind(Some(Behind::Cloudflare))
    })
    .await?;
    let page = prop(&app, &shop).await;
    assert_eq!(
        (
            &page["limits"]["needs"],
            &page["limits"]["behind"],
            &page["limits"]["on"]
        ),
        (&json!("real_address"), &json!("cloudflare"), &json!(true))
    );
    upkeep(&app, &shop).await;
    assert!(last(&shop).sign_in.is_none() && last(&shop).site.is_none());
    assert_eq!(last(&shop).pages, Check::PAGES, "scanners need no address");

    // 2. The setting says Cloudflare: the site learns to read the visitor first, and then come the limits.
    app.put(shop.path("/arrival"))
        .acting_as(&shop.owner)
        .json(json!({ "how": "cloudflare", "proxies": [] }))
        .await
        .assert_redirect();
    let already = shop.runner.keys().len();
    set_up(&app, &shop).await?;
    assert!(last(&shop).sign_in.is_some() && last(&shop).site.is_some());
    let order = |already: usize| -> Vec<String> {
        let keys = shop.runner.keys().into_iter().skip(already);
        keys.filter(|key| matches!(key.as_str(), "site.apply" | "protection.apply"))
            .collect()
    };
    assert_eq!(order(already), ["site.apply", "protection.apply"]);

    // 3. Back to "straight" while the domain still leads to Cloudflare: the limits go before the setting.
    app.put(shop.path("/arrival"))
        .acting_as(&shop.owner)
        .json(json!({ "how": "direct", "proxies": [] }))
        .await
        .assert_redirect();
    let already = shop.runner.keys().len();
    set_up(&app, &shop).await?;
    assert!(last(&shop).sign_in.is_none());
    assert_eq!(order(already), ["protection.apply", "site.apply"]);

    // 4. The domain leads to the server again: the next visit brings the limits back.
    let site = &mut shop.site;
    site.refresh().await?;
    assert_eq!(site.arrival.0, Arrival::Direct);
    update!(site { behind: behind(None) }).await?;
    upkeep(&app, &shop).await;
    assert!(last(&shop).sign_in.is_some());
    Ok(())
}

/// What the server got about the site, in this order.
fn order(shop: &Shop, already: usize) -> Vec<String> {
    let keys = shop.runner.keys().into_iter().skip(already);
    keys.filter(|key| matches!(key.as_str(), "site.apply" | "protection.apply"))
        .collect()
}

async fn arrive(app: &Application, shop: &Shop, body: Value) {
    app.travel(6.seconds());
    let answer = app.put(shop.path("/arrival")).acting_as(&shop.owner).json(body);
    Box::pin(answer.into_future())
        .await
        .assert_redirect()
        .assert_session_missing("errors");
}

async fn stands_behind(shop: &Shop, by: Behind) -> laravel::Result<()> {
    let mut site = shop.fresh().await?;
    update!(site {
        behind: Json(BehindOf::from([(OLD.to_owned(), by)]))
    })
    .await?;
    Ok(())
}

/// One is saved right after the other, and one setup brings both, whichever was first.
#[laravel::test]
async fn both_settings_at_once_need_one_setup(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    let ways = [
        (Behind::Cloudflare, json!({ "how": "cloudflare", "proxies": [] })),
        (Behind::Other, json!({ "how": "proxies", "proxies": ["203.0.113.7"] })),
    ];
    for (by, how) in ways {
        for arrival_first in [true, false] {
            stands_behind(&shop, by).await?;
            if arrival_first {
                arrive(&app, &shop, how.clone()).await;
            }
            put(&app, &shop, json!({ "mode": "on" }))
                .await
                .assert_redirect()
                .assert_session_missing("errors");
            allow(
                &app,
                &shop,
                json!({ "what": "address", "check": "site", "addresses": ["203.0.113.80"] }),
            )
            .await
            .assert_redirect()
            .assert_session_missing("errors");
            if !arrival_first {
                arrive(&app, &shop, how.clone()).await;
            }
            let already = shop.runner.keys().len();
            let site = set_up(&app, &shop).await?;
            assert_eq!(order(&shop, already), ["site.apply", "protection.apply"]);
            let sent = last(&shop);
            assert_eq!(sent.sign_in.as_ref().map(|limit| limit.per_minute), Some(5));
            // The office is allowed as a visitor, whatever stands in front.
            let allowed = &sent.site.as_ref().unwrap().allowed;
            assert_eq!(allowed.iter().map(ToString::to_string).collect::<Vec<_>>(), [OFFICE]);
            assert_eq!(*site.protection_sent.unwrap().0, sent);

            // Back to the start for the next one.
            put(&app, &shop, json!({ "mode": "off" })).await.assert_redirect();
            arrive(&app, &shop, json!({ "how": "direct", "proxies": [] })).await;
            let site = set_up(&app, &shop).await?;
            assert_eq!(*site.protection_sent.unwrap().0, Protection::default());
        }
    }
    Ok(())
}

/// The server refuses every change of a site whose settings are damaged. The setup puts them back, and
/// nothing counts a proxy as one visitor before the server knows of it.
#[laravel::test]
async fn a_setup_puts_lost_settings_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    stands_behind(&shop, Behind::Cloudflare).await?;
    // Also when the panel knows already that they are lost, and when a setup failed before.
    for known in [false, true] {
        let mut site = shop.fresh().await?;
        if known {
            update!(site {
                protection_unsure: true,
                setup_status: SetupStatus::Failed,
                setup_error: Some("before"),
            })
            .await?;
        }
        let lost = AtomicBool::new(true);
        let refuses = move |command: &RemoteCommand| {
            if command.key == "protection.apply" {
                lost.store(false, Ordering::Relaxed);
            }
            command.key == "site.apply" && lost.load(Ordering::Relaxed)
        };
        let version = FakeResponse::ok().stdout("sokmo-agent 0.16.0 protocol 1 configured");
        let says = "Error: Cannot read the protection settings of site 1: EOF while parsing a string";
        shop.runner
            .forget_answers()
            .on_key("agent.version", version)
            .on(refuses, FakeResponse::exit(1).stderr(says));
        let how = if known { "direct" } else { "cloudflare" };
        arrive(&app, &shop, json!({ "how": how, "proxies": [] })).await;
        let already = shop.sent("protection.apply").len();
        let commands = shop.runner.keys().len();
        let site = set_up(&app, &shop).await?;
        let steps = order(&shop, commands);
        if known {
            // It goes first, because the server can still have a limit that has to end.
            assert_eq!(steps, ["protection.apply", "site.apply"]);
            assert_eq!(site.protection_sent.unwrap().0.sign_in, None);
            assert!(last(&shop).is_active() && last(&shop).site.is_none());
            continue;
        }
        assert_eq!(
            steps,
            ["site.apply", "protection.apply", "site.apply", "protection.apply"]
        );
        let sent: Vec<Protection> = shop.sent("protection.apply")[already..]
            .iter()
            .map(|sent| serde_json::from_str(sent).unwrap())
            .collect();
        assert!(sent[0].is_active() && sent[0].sign_in.is_none() && sent[0].site.is_none());
        assert!(sent[1].sign_in.is_some());
        assert_eq!(*site.protection_sent.unwrap().0, sent[1]);
    }
    Ok(())
}

#[laravel::test]
async fn limits_say_what_they_need(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app).await?;
    put(&app, &shop, json!({ "limits": false })).await.assert_redirect();
    let site = &mut shop.site;
    site.refresh().await?;
    update!(site {
        behind: Json(BehindOf::from([(OLD.to_owned(), Behind::Other)]))
    })
    .await?;
    let (field, text) = refused(&app, &shop, json!({ "limits": true })).await;
    assert_eq!(field, "limits");
    assert!(text.starts_with("Visitors come through a proxy"), "{text}");

    let server = &mut shop.server;
    update!(server {
        web_server: WebServer::Caddy
    })
    .await?;
    let (_, text) = refused(&app, &shop, json!({ "limits": true })).await;
    assert_eq!(
        text,
        "Limits need Nginx. This server has Caddy, which has none built in."
    );
    // The other check works there.
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    assert_eq!(last(&shop).pages, Check::PAGES);
    assert!(last(&shop).sign_in.is_none());
    let page = prop(&app, &shop).await;
    assert_eq!(
        (&page["limits"]["needs"], &page["web_server"]),
        (&json!("nginx"), &json!("caddy"))
    );
    Ok(())
}

#[laravel::test]
async fn an_address_and_a_page_are_allowed_and_taken_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    allow(
        &app,
        &shop,
        json!({ "what": "address", "check": "sign_in",
            "addresses": [" 203.0.113.80 ", "2001:DB8:4F::0:7", "2001:db8:4f::/64"] }),
    )
    .await
    .assert_redirect()
    .assert_session_missing("errors");
    set_up(&app, &shop).await?;
    // Only what Sokmo read and wrote again goes to the server.
    let allowed: Vec<String> = last(&shop)
        .sign_in
        .unwrap()
        .allowed
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(allowed, ["2001:db8:4f::/64", OFFICE]);

    allow(&app, &shop, json!({ "what": "path", "path": "/invoices/*" }))
        .await
        .assert_redirect();
    allow(&app, &shop, json!({ "what": "pages", "check": "wordpress" }))
        .await
        .assert_redirect();
    set_up(&app, &shop).await?;
    assert_eq!(last(&shop).site.unwrap().paths, ["/invoices/*"]);
    assert_eq!(last(&shop).pages, [Check::SecretFiles, Check::DatabaseTools]);
    let list = prop(&app, &shop).await["allowed"].clone();
    assert_eq!(list.as_array().unwrap().len(), 4);
    assert_eq!(
        (&list[1]["value"], &list[1]["check"], &list[1]["by"]),
        (&json!("203.0.113.80"), &json!("sign_in"), &json!(shop.owner.name))
    );

    app.delete(shop.path(&format!("/protection/allowed/{}", list[0]["id"].as_str().unwrap())))
        .acting_as(&shop.owner)
        .await
        .assert_redirect();
    set_up(&app, &shop).await?;
    assert_eq!(last(&shop).sign_in.unwrap().allowed.len(), 1);

    for (body, field, text) in [
        (
            json!({ "what": "address", "check": "sign_in", "addresses": ["203.0.113.4; return 200"] }),
            "addresses.0",
            "This is not an address.",
        ),
        (
            json!({ "what": "address", "check": "site", "addresses": ["203.0.113.0/24"] }),
            "addresses.0",
            "This is not an address.",
        ),
        (
            json!({ "what": "address", "check": "site", "addresses": ["203.0.113.4", "104.16.0.9"] }),
            "addresses.1",
            "This is an address of Cloudflare. It would allow everybody.",
        ),
        (
            json!({ "what": "address", "check": "site", "addresses": [] }),
            "addresses",
            "Write 1 to 20 addresses.",
        ),
        (
            json!({ "what": "address", "check": "wordpress", "addresses": ["203.0.113.4"] }),
            "check",
            "Choose the sign-in limit or the limit of the whole site.",
        ),
        (
            json!({ "what": "pages", "check": "secret_files" }),
            "check",
            "Nobody may read secret files, so they cannot be allowed.",
        ),
        (
            json!({ "what": "path", "path": "/x\"; }" }),
            "path",
            "Write a page such as /invoices, or /invoices/* with everything below it.",
        ),
    ] {
        let answer = app
            .post(shop.path("/protection/allowed"))
            .acting_as(&shop.owner)
            .header("accept", "application/json")
            .json(body.clone())
            .await
            .json();
        assert_eq!(answer["errors"][field][0], text, "{body}: {answer}");
        app.travel(1.minute());
    }

    for n in 0..47 {
        create!(SiteProtectionAllowance {
            site_id: shop.site.id,
            what: app::models::AllowedWhat::Path,
            value: format!("/page-{n}"),
            check_name: app::models::ProtectionCheck::Site,
            by_name: "Alex",
        })
        .await?;
    }
    allow(&app, &shop, json!({ "what": "path", "path": "/one-more" }))
        .await
        .assert_invalid(&["allowed"]);
    Ok(())
}

#[laravel::test]
async fn who_was_refused_is_read_from_the_server_and_not_kept(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    app.travel(1.hour());
    let at = laravel::now().timestamp();
    rows(
        &shop,
        vec![
            row(at.minus(3.days()), Check::SignIn, "/login", OFFICE, 50),
            row(at, Check::SignIn, "/login", "203.0.113.24/32", 9),
            row(at, Check::SignIn, "/login", "2001:db8:4f::/64", 4),
            row(at, Check::Wordpress, "/wp-login.php", "203.0.113.9/32", 3),
            row(at, Check::SecretFiles, "/.env", "203.0.113.9/32", 2),
        ],
    );
    let answer = seen(&app, &shop, "?zone=Europe/Berlin").await;
    assert_eq!(
        (&answer["zone"], &answer["silence"]),
        (&json!("Europe/Berlin"), &json!(null))
    );
    let line = &answer["lines"][0];
    assert_eq!(
        (&line["check"], &line["count"]),
        (&json!("sign_in"), &json!(13)),
        "since the watch began"
    );
    assert_eq!(line["address_count"], 2);
    assert_eq!(
        line["allow"],
        json!({ "what": "address", "check": "sign_in", "addresses": ["203.0.113.24", "2001:db8:4f::/64"] })
    );
    assert_eq!(
        answer["lines"][1]["allow"],
        json!({ "what": "pages", "check": "wordpress" })
    );
    assert_eq!(
        answer["lines"][2]["allow"],
        json!(null),
        "secret files are never allowed"
    );
    assert_eq!(
        (
            &answer["bars"]["check"],
            &answer["bars"]["minutes"],
            answer["bars"]["counts"].as_array().unwrap().len()
        ),
        (&json!("sign_in"), &json!(5), 24)
    );
    assert_eq!(answer["bars"]["counts"][23], 13);
    assert_eq!(answer["busiest"][0], json!({ "address": "203.0.113.24", "most": 9 }));

    // Its own button works as it is.
    allow(&app, &shop, line["allow"].clone())
        .await
        .assert_redirect()
        .assert_session_missing("errors");
    let again = seen(&app, &shop, "").await;
    assert_eq!(
        (&again["zone"], &again["lines"][0]["allow"]),
        (&json!("UTC"), &json!(null))
    );
    for wrong in ["?zone=Mars/Base", "?zone=../../etc/passwd", "?zone="] {
        assert_eq!(seen(&app, &shop, wrong).await["zone"], "UTC");
    }

    // A newer agent refuses for a reason of its own. The others stay, and the page says that something is missing.
    assert_eq!((&again["cut"], &again["unknown"]), (&json!(false), &json!(false)));
    let row = |check: &str| json!({ "at": at.as_second(), "check": check, "path": "/x", "address": "203.0.113.9/32", "count": 3, "most": 3 });
    let newer = json!({ "read_at": at.as_second(), "cut": false, "rows": [row("robots"), row("wordpress")] });
    answers(&shop, "protection.seen", FakeResponse::ok().stdout(newer.to_string()));
    let newer = seen(&app, &shop, "").await;
    assert_eq!((&newer["unknown"], &newer["silence"]), (&json!(true), &json!(null)));
    assert_eq!(newer["cut"], false, "the list was not full");
    assert_eq!(newer["lines"].as_array().unwrap().len(), 1, "{newer}");

    answers(&shop, "protection.seen", FakeResponse::exit(1));
    let silent = seen(&app, &shop, "").await;
    assert_eq!(
        (&silent["silence"], &silent["lines"]),
        (&json!("no_answer"), &json!([]))
    );

    let saved = laravel::db::query!(
        "SELECT (SELECT COALESCE(string_agg(hours::text, ''), '') FROM site_protection_days)
             || (SELECT string_agg(meta::text, '') FROM audit_logs WHERE action = 'site.protection')"
    )
    .select_as::<(String,)>()
    .await?;
    assert!(!saved[0].0.contains("203.0.113"), "{}", saved[0].0);
    Ok(())
}

/// A PHP site refuses `/wp-login.php` in every mode, and `/wp-admin/` only until somebody allows it. The
/// screen makes one row of both lines.
#[laravel::test]
async fn one_check_has_two_lines_when_a_part_is_always_refused(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let mut site = shop.fresh().await?;
    update!(site { runtime: Runtime::Php }).await?;
    let at = laravel::now().timestamp();
    rows(
        &shop,
        vec![
            row(at, Check::Wordpress, "/wp-login.php", "203.0.113.9/32", 7),
            row(at, Check::Wordpress, "/wp-admin/", "203.0.113.9/32", 2),
        ],
    );
    let lines = seen(&app, &shop, "").await["lines"].clone();
    let short = |line: &Value| {
        json!([
            line["check"],
            line["paths"],
            line["count"],
            line["always"],
            line["allow"]
        ])
    };
    assert_eq!(lines.as_array().unwrap().len(), 2);
    assert_eq!(short(&lines[0]), json!(["wordpress", ["/wp-login.php"], 7, true, null]));
    assert_eq!(
        short(&lines[1]),
        json!(["wordpress", ["/wp-admin/"], 2, false, { "what": "pages", "check": "wordpress" }])
    );
    Ok(())
}

/// A page that a service calls from many addresses is offered itself. Its addresses would never end.
#[laravel::test]
async fn a_page_that_most_requests_asked_for_can_be_allowed(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let hooks = |at: Timestamp, path: &str, counts: [u64; 3]| -> Vec<Row> {
        let addresses = ["203.0.113.1/32", "203.0.113.2/32", "203.0.113.3/32"];
        let hits = addresses.into_iter().zip(counts);
        hits.map(|(address, count)| row(at, Check::Site, path, address, count))
            .collect()
    };
    let offered = async |mut all: Vec<Row>, others: u64| {
        let at = laravel::now().timestamp();
        all.push(row(at, Check::Site, "/", "203.0.113.4/32", others));
        rows(&shop, all);
        app.travel(6.seconds());
        seen(&app, &shop, "").await["lines"][0]["allow"].clone()
    };
    let at = laravel::now().timestamp();
    let page = json!({ "what": "path", "path": "/hooks/pay" });
    assert_eq!(offered(hooks(at, "/hooks/pay", [20, 20, 11]), 50).await, page);
    // Half is not most.
    assert_eq!(
        offered(hooks(at, "/hooks/pay", [20, 20, 10]), 50).await["what"],
        "address"
    );
    // To allow the one address that sent most of them opens less.
    assert_eq!(
        offered(hooks(at, "/hooks/pay", [60, 20, 10]), 1).await["what"],
        "address"
    );
    // The start page, and what cannot be allowed as it is shown.
    for path in ["/", "/hooks/…", "/hooks/pay/", "/hooks/\"pay"] {
        assert_eq!(
            offered(hooks(at, path, [20, 20, 11]), 1).await["what"],
            "address",
            "{path}"
        );
    }

    allow(&app, &shop, page)
        .await
        .assert_redirect()
        .assert_session_missing("errors");
    set_up(&app, &shop).await?;
    assert_eq!(last(&shop).site.unwrap().paths, ["/hooks/pay"]);
    assert_eq!(
        offered(hooks(at, "/hooks/pay", [20, 20, 11]), 50).await,
        json!(null),
        "it is allowed already"
    );
    Ok(())
}

#[laravel::test]
async fn an_office_is_a_question_before_the_limit_refuses_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    app.travel(5.days());
    let at = laravel::now().timestamp();
    let office: Vec<Row> = (0..3)
        .map(|day| row(at.minus(day.days()), Check::SignIn, "/login", OFFICE, 9))
        .collect();

    // Nobody knows what Watch found: nothing changes.
    answers(&shop, "protection.seen", FakeResponse::exit(1));
    let (field, text) = refused(&app, &shop, json!({ "mode": "on" })).await;
    assert_eq!(
        (field.as_str(), text.as_str()),
        (
            "mode",
            "The server did not answer, so nothing was changed. Try again in a minute."
        )
    );
    assert_eq!(shop.fresh().await?.protection_mode, ProtectionMode::Watch);

    rows(&shop, office);
    let question = seen(&app, &shop, "?zone=Asia/Kuala_Lumpur").await["question"].clone();
    assert_eq!(
        (
            &question["address"],
            &question["count"],
            question["days"].as_array().unwrap().len()
        ),
        (&json!("203.0.113.80"), &json!(27), 3)
    );

    // Turned on without an answer: this limit goes on counting, and the others refuse.
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    assert!(last(&shop).sign_in.unwrap().only_watches);
    assert_eq!(prop(&app, &shop).await["limits"]["sign_in"]["only_watches"], true);

    // "No, keep the limit" answers it.
    choose(&app, &shop, json!({ "keep": "sign_in" })).await?;
    assert!(!last(&shop).sign_in.unwrap().only_watches);
    assert_eq!(seen(&app, &shop, "").await["question"], json!(null));

    // An answer before it is turned on counts too.
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    app.travel(5.days());
    allow(
        &app,
        &shop,
        json!({ "what": "address", "check": "sign_in", "addresses": ["203.0.113.80"] }),
    )
    .await
    .assert_redirect();
    set_up(&app, &shop).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let limit = last(&shop).sign_in.unwrap();
    assert_eq!((limit.only_watches, limit.allowed.len()), (false, 1));
    Ok(())
}

pub(crate) async fn pager(shop: &Shop) -> laravel::Result<()> {
    let secrets = ChannelSecrets::Slack {
        url: "https://hooks.slack.com/services/T/B/x".into(),
    };
    create!(Channel {
        team_id: shop.team.id,
        kind: ChannelKind::Slack,
        name: "pager",
        target: "hooks.slack.com/…",
        secrets,
        events: vec![EventType::SiteProtection],
    })
    .await?;
    Ok(())
}

pub(crate) async fn told() -> laravel::Result<Vec<(String, String)>> {
    laravel::db::query!("SELECT message ->> 'title', message ->> 'text' FROM notification_deliveries ORDER BY id")
        .select_as::<(String, String)>()
        .await
}

#[laravel::test]
async fn far_more_than_usual_is_told_once_and_the_limit_stays(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app).await?;
    pager(&shop).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    app.travel(8.days());
    counted(&shop, &[(30, 6), (50, 4), (0, 59)]);
    upkeep(&app, &shop).await;
    assert!(told().await?.is_empty(), "59 is less than ten times 6");
    assert_eq!(
        prop(&app, &shop).await["hours"][2]["through"],
        json!(null),
        "nobody counts them"
    );
    let site = &mut shop.site;
    site.refresh().await?;
    update!(site { runtime: Runtime::Php }).await?;
    let hours = prop(&app, &shop).await["hours"].clone();
    assert_eq!(hours.as_array().unwrap().len(), 3);
    assert_eq!((&hours[2]["sign_in"], &hours[2]["through"]), (&json!(59), &json!(900)));

    counted(&shop, &[(30, 6), (50, 4), (0, 1265)]);
    upkeep(&app, &shop).await;
    upkeep(&app, &shop).await;
    let words = told().await?;
    assert_eq!(words.len(), 1, "{words:?}");
    assert_eq!(
        words[0].0,
        format!("The sign-in limit of {OLD} refuses far more than usual")
    );
    assert!(
        words[0]
            .1
            .starts_with("Protection has refused 1,265 sign-in attempts from 3 addresses since ")
            && words[0]
                .1
                .ends_with(". In the 7 days before, it was 10. The limit stays on."),
        "{}",
        words[0].1
    );
    let site = shop.fresh().await?;
    assert_eq!(site.protection_mode, ProtectionMode::On);
    assert!(last(&shop).sign_in.is_some());
    let alert = prop(&app, &shop).await["alert"].clone();
    assert_eq!(
        (
            &alert["check"],
            &alert["refused"],
            &alert["before"],
            &alert["before_days"]
        ),
        (&json!("sign_in"), &json!(1265), &json!(10), &json!(7))
    );
    assert_eq!(site_prop(&app, &shop).await["to_look_at"]["protection"], true);

    // Somebody keeps the limit: the note goes, and the same hours do not bring it back.
    put(&app, &shop, json!({ "keep": "sign_in" })).await.assert_redirect();
    counted(&shop, &[(0, 1400)]);
    upkeep(&app, &shop).await;
    assert_eq!(prop(&app, &shop).await["alert"], json!(null));
    assert_eq!(told().await?.len(), 1);

    // A calm day, and then it happens again.
    app.travel(30.hours());
    counted(&shop, &[]);
    upkeep(&app, &shop).await;
    assert!(shop.fresh().await?.protection_alert.is_none());
    app.travel(8.days());
    counted(&shop, &[(0, 400)]);
    upkeep(&app, &shop).await;
    assert_eq!(told().await?.len(), 2);
    Ok(())
}

#[laravel::test]
async fn watch_ends_with_one_message_and_goes_on_counting(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    pager(&shop).await?;
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    app.travel(6.days());
    counted(&shop, &[(0, 1204)]);
    upkeep(&app, &shop).await;
    assert!(told().await?.is_empty(), "Watch never raises an alert");
    assert_eq!(site_prop(&app, &shop).await["to_look_at"]["protection"], false);

    app.travel(1.day());
    counted(&shop, &[]);
    upkeep(&app, &shop).await;
    upkeep(&app, &shop).await;
    let words = told().await?;
    assert_eq!(words.len(), 1, "{words:?}");
    assert_eq!(words[0].0, format!("The watch period of {OLD} is over"));
    assert!(
        words[0].1.starts_with("Protection would have refused 1,204 requests."),
        "{}",
        words[0].1
    );
    let site = shop.fresh().await?;
    assert_eq!(site.protection_needs, Some(ProtectionNeed::Look));
    assert_eq!(prop(&app, &shop).await["watch"]["over"], true);
    assert_eq!(serde_json::to_value(last(&shop))?["mode"], "watch", "it refuses nobody");
    assert_eq!(site_prop(&app, &shop).await["to_look_at"]["protection"], true);

    // "Watch longer".
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    let page = prop(&app, &shop).await;
    assert_eq!(page["watch"]["over"], false);
    assert_eq!(site_prop(&app, &shop).await["to_look_at"]["protection"], false);
    Ok(())
}

#[laravel::test]
async fn numbers_older_than_90_days_go(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    let today = laravel::now().timestamp().in_tz("UTC")?.date();
    for days in [0, 90, 91, 400] {
        create!(SiteProtectionDay {
            site_id: shop.site.id,
            day: today - days.days(),
            hours: Json(BTreeMap::new()),
        })
        .await?;
    }
    retention::delete_old_history().await?;
    assert_eq!(SiteProtectionDay::query().count().await?, 2);
    Ok(())
}

#[laravel::test]
async fn the_page_of_all_sites_wins_over_a_site(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app).await?;
    // A site can have the word as its name, and still nobody reaches it under that address.
    let site = &mut shop.site;
    update!(site { name: "protection" }).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let page = app.get("/sites/protection").acting_as(&shop.owner).await;
    let page = page.assert_ok().assert_inertia().page().clone();
    assert_eq!(page.component, "Sites/Protection");
    assert_eq!(
        page.props["counts"],
        json!({ "on": 1, "watch": 0, "off": 0, "off_waits": 0 })
    );
    assert_eq!(page.props["only"]["protection"], prop(&app, &shop).await);
    assert_eq!(page.props["only"]["site"]["name"], "protection");
    for word in [
        "protection/protection",
        "protection/settings",
        "protection/protection/seen",
        "protections",
    ] {
        app.get(format!("/sites/{word}"))
            .acting_as(&shop.owner)
            .await
            .assert_not_found();
    }

    // With a second site the list counts, filters and names.
    let (_, _) = support::site_with_releases(&shop.team, 1).await?;
    let site = &mut shop.site;
    site.refresh().await?;
    update!(site {
        protection_needs: Some(ProtectionNeed::Look)
    })
    .await?;
    let list = async |query: &str| {
        let page = app
            .get(format!("/sites/protection{query}"))
            .acting_as(&shop.owner)
            .await;
        json!(page.assert_ok().assert_inertia().page().props)
    };
    let all = list("").await;
    assert_eq!(all["only"], json!(null));
    assert_eq!(all["sites"]["rows"].as_array().unwrap().len(), 2);
    assert_eq!(
        all["needs"]["to_look_at"],
        json!({ "total": 1, "sites": [{ "id": shop.site.public_id, "name": "protection", "domain": OLD }] })
    );
    let row = &list("?mode=on").await["sites"]["rows"][0];
    assert_eq!(
        (&row["name"], &row["mode"], &row["server"]["name"]),
        (&json!("protection"), &json!("on"), &json!(shop.server.name))
    );
    assert_eq!(
        list("?needs=to_look_at").await["sites"]["rows"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        list("?needs=alerts&page=9").await["sites"],
        json!({ "rows": [], "page": 1, "pages": 1 })
    );

    let (stranger, _) = support::owner().await?;
    let page = app.get("/sites/protection").acting_as(&stranger).await;
    assert_eq!(page.assert_inertia().page().props["sites"]["rows"], json!([]));
    Ok(())
}

#[laravel::test]
async fn an_agent_reads_and_sets_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    let read = AccessToken::issue(&shop.owner, "reader", TokenScope::Read).await?;
    let admin = AccessToken::issue(&shop.owner, "manager", TokenScope::Admin).await?;
    let call = async |token: &str, tool: &str, arguments: Value| {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": tool, "arguments": arguments } });
        app.post("/mcp")
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", "2025-06-18")
            .token(token)
            .body(body.to_string())
            .await
            .json()
    };
    let id = shop.site.id;
    let now = call(&read.plain_text, "get_protection", json!({ "site_id": id })).await;
    let now = &now["result"]["structuredContent"];
    assert_eq!((&now["mode"], &now["sign_in_path"]), (&json!("off"), &json!("/login")));
    assert_eq!(
        now["sign_in"],
        json!({ "on": true, "per_minute": 5, "means": "5 at once, then one every 12 seconds" })
    );
    assert_eq!(now["site"]["means"], "300 at once, then 5 every second");

    let wish = json!({ "site_id": id, "mode": "watch", "sign_ins_per_minute": 45 });
    let denied = call(&read.plain_text, "set_protection", wish.clone()).await;
    assert!(denied["error"].is_object(), "{denied}");
    assert_eq!(shop.fresh().await?.protection_mode, ProtectionMode::Off);
    let set = call(&admin.plain_text, "set_protection", wish).await;
    let set = &set["result"]["structuredContent"];
    assert_eq!(
        (&set["mode"], &set["sign_in"]["means"]),
        (&json!("watch"), &json!("45 at once, then one every 1.3 seconds"))
    );
    set_up(&app, &shop).await?;

    counted(&shop, &[(1, 7), (30, 100)]);
    upkeep(&app, &shop).await;
    let now = call(&read.plain_text, "get_protection", json!({ "site_id": id })).await;
    assert_eq!(
        now["result"]["structuredContent"]["refused_in_24_hours"],
        json!({ "sign_in": 7 }),
        "{now}"
    );

    let refused = call(
        &admin.plain_text,
        "set_protection",
        json!({ "site_id": id, "sign_ins_per_minute": 7 }),
    )
    .await;
    let text = refused["result"]["content"][0]["text"].as_str().unwrap_or_default();
    assert!(text.contains("Choose 3, 5, 10"), "{refused}");
    Ok(())
}

/// Off that has not reached the server yet still needs the agent that knows it.
#[laravel::test]
async fn the_server_needs_the_newer_agent_until_it_is_off_there(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    let needed = async || Server::find_or_fail(shop.server.id).await?.required_agent().await;
    let before = needed().await?;
    assert!(before < PROTECTION_AGENT);
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    assert_eq!(needed().await?, PROTECTION_AGENT);
    put(&app, &shop, json!({ "mode": "off" })).await.assert_redirect();
    assert_eq!(needed().await?, PROTECTION_AGENT);
    set_up(&app, &shop).await?;
    assert_eq!(serde_json::to_value(last(&shop))?["mode"], "off", "said in a word");
    assert_eq!(needed().await?, before);
    Ok(())
}

#[laravel::test]
async fn a_choice_that_did_not_arrive_can_be_sent_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    answers(&shop, "protection.apply", FakeResponse::exit(1));
    put(&app, &shop, json!({ "mode": "on" })).await.assert_redirect();
    let site = shop.fresh().await?;
    Box::pin(app.job(SetUpSite { site_id: site.id }).into_future())
        .await
        .assert_succeeded();
    let site = shop.fresh().await?;
    assert_eq!(site.setup_status, SetupStatus::Failed);
    assert_eq!(site.protection_mode, ProtectionMode::On);
    assert!(
        site.protection_sent.is_none() && site.protection_unsure,
        "nobody claims that it is there"
    );

    answers(&shop, "protection.apply", FakeResponse::ok());
    let site = choose(&app, &shop, json!({ "mode": "on" })).await?;
    assert_eq!(*site.protection_sent.unwrap().0, last(&shop));
    Ok(())
}

/// The agent leaves a site out when it cannot read its settings.
#[laravel::test]
async fn settings_that_the_server_lost_come_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    counted(&shop, &[]);
    upkeep(&app, &shop).await;
    assert_eq!(shop.sent("protection.apply").len(), 1);

    let nothing = serde_json::to_string(&Sums::default())?;
    answers(&shop, "protection.sums", FakeResponse::ok().stdout(nothing));
    upkeep(&app, &shop).await;
    counted(&shop, &[]);
    upkeep(&app, &shop).await;
    upkeep(&app, &shop).await;
    assert_eq!(shop.sent("protection.apply").len(), 2);
    assert!(!shop.fresh().await?.protection_unsure);
    Ok(())
}

/// 400 sites on 20 servers: a visit costs the same number of questions with one site and with many.
#[laravel::test]
async fn a_visit_asks_once_for_all_sites_of_a_server(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    counted(&shop, &[(0, 5)]);
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    laravel::db::listen(move |_| {
        count.fetch_add(1, Ordering::Relaxed);
    });
    let server = &mut shop.server;
    server.refresh().await?;
    let remote = app.resolve::<dyn Remote>().await;
    let connection = remote.connect(&shop.server).await?;
    let visit = async || -> laravel::Result<(usize, usize)> {
        let commands = shop.runner.history().len();
        asked.store(0, Ordering::Relaxed);
        Box::pin(protection_sums::refresh(&connection, &shop.server)).await?;
        Ok((asked.load(Ordering::Relaxed), shop.runner.history().len() - commands))
    };
    let one = visit().await?;
    let first = shop.fresh().await?;
    for _ in 0..19 {
        let (mut other, _) = support::site_with_releases(&shop.team, 1).await?;
        update!(other {
            server_id: shop.server.id,
            setup_status: SetupStatus::Ok,
            protection_mode: ProtectionMode::On,
            protection_since: first.protection_since,
            protection_sent: first.protection_sent.clone(),
            protection_code: first.protection_code.clone(),
        })
        .await?;
    }
    // The first visit after a change brings them in step.
    visit().await?;
    let sites = Site::query().filter(Site::server_id.eq(shop.server.id)).get().await?;
    assert_eq!(sites.len(), 20);
    let sums = Sums {
        read_at: now(),
        sites: sites
            .iter()
            .map(|site| SiteSums {
                site: site.id,
                hours: BTreeMap::from([(now() / HOUR * HOUR, Hour::default())]),
                own_prepend: false,
                no_file: false,
            })
            .collect(),
    };
    let sums = serde_json::to_string(&sums)?;
    answers(&shop, "protection.sums", FakeResponse::ok().stdout(sums));
    // Twice: the visit before took them as lost, because the server did not name them.
    visit().await?;
    let many = visit().await?;
    assert_eq!(many, one, "questions to the database and commands on the server");
    assert_eq!(one.1, 1);
    Ok(())
}

/// Only what the live release has counts. A deploy that failed was read too.
#[laravel::test]
async fn pages_of_a_release_that_is_not_live_say_nothing(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    was_read(&shop, Some(vec![Check::DatabaseTools]), false).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let kept = [Check::Wordpress, Check::SecretFiles];
    assert_eq!(last(&shop).pages, kept);
    let http = Arc::new(FakeHttpClient::new());
    app.swap(GitHub::fake(Arc::clone(&http)));
    support::github_app(&shop.team).await?;
    let mut site = shop.fresh().await?;
    update!(site {
        runtime: Runtime::Php,
        php_version: Some("8.4"),
    })
    .await?;
    let token = r#"{"token":"ghs_test","expires_at":"2026-11-19T12:00:00Z"}"#;
    let lock = |package: &str| json!({ "packages": [{ "name": package, "version": "1.0.0" }] }).to_string();
    let answers = |package: &str| {
        let composer = json!({ "require": { "php": "^8.3", "laravel/framework": "^13.0" } }).to_string();
        let blob = |text: String| json!({ "__typename": "Blob", "text": text, "isTruncated": false });
        let body = json!({ "data": { "repository": { "p0": blob(composer), "p1": blob(lock(package)) } } });
        http.respond(201, token).respond(200, body.to_string());
    };
    // Its reading is for the news about that deploy.
    let failed = Release::factory().for_(Release::site, &shop.site).create().await?;
    answers("laravel/framework");
    let site = shop.fresh().await?;
    app.job(ReadRelease {
        site_id: site.id,
        release: failed.clone(),
    })
    .await
    .assert_succeeded();
    counted(&shop, &[]);
    upkeep(&app, &shop).await;
    assert_eq!(last(&shop).pages, kept, "the live release has a page for its database");
    assert_eq!(prop(&app, &shop).await["scanners"]["has"], json!(["database_tools"]));

    // After a rollback another release is live. Until that was read nobody knows its pages.
    let mut site = shop.fresh().await?;
    let older = Release::factory().for_(Release::site, &shop.site).create().await?;
    update!(site {
        current_release: &older
    })
    .await?;
    upkeep(&app, &shop).await;
    assert_eq!(last(&shop).pages, [Check::SecretFiles]);
    assert_eq!(prop(&app, &shop).await["scanners"]["unread"], true);
    answers("laravel/framework");
    let site = shop.fresh().await?;
    app.job(ReadLiveCode { site_id: site.id }).await.assert_succeeded();
    upkeep(&app, &shop).await;
    assert_eq!(last(&shop).pages, Check::PAGES);
    let reading = SiteAppReading::first_where(SiteAppReading::site_id.eq(shop.site.id)).await?;
    assert_eq!(
        reading.or_abort(404)?.release_id,
        failed.id,
        "the news stays about the last deploy"
    );
    Ok(())
}

/// A release that was live before and is still on the server.
async fn older_release(shop: &Shop) -> laravel::Result<Release> {
    let mut older = Release::factory().for_(Release::site, &shop.site).create().await?;
    update!(older { kept_position: Some(2) }).await?;
    support::deployed(&shop.site, &older, DeploymentStatus::Succeeded).await?;
    Ok(older)
}

async fn roll_back(app: &Application, shop: &Shop, to: &Release, switches: bool) -> laravel::Result<Deployment> {
    let site = shop.fresh().await?;
    let live = Release::find_or_fail(site.current_release_id.or_abort(404)?).await?;
    if switches {
        support::switch_from(&shop.runner, &live.sha);
    } else {
        shop.runner
            .on_key("deploy.switch", FakeResponse::exit(1).stderr("no such release"));
    }
    shop.runner.on_key("site.answer", FakeResponse::ok().stdout("200"));
    let deployment = deployments::rollback(&site, to, Actor::User(&shop.owner)).await?;
    let id = deployment.id;
    Box::pin(app.job(RunDeployment { deployment }).into_future())
        .await
        .assert_succeeded();
    Deployment::find_or_fail(id).await
}

/// The last thing that the server got, and whether it had that before the other release went live.
fn before_the_switch(shop: &Shop) -> bool {
    let keys = shop.runner.keys();
    let last = |key: &str| keys.iter().rposition(|sent| sent == key);
    last("protection.apply").is_some() && last("protection.apply") < last("deploy.switch")
}

#[laravel::test]
async fn a_late_switch_leaves_the_live_sites_pages_protected(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    let older = older_release(&shop).await?;
    let site = choose(&app, &shop, json!({ "mode": "on" })).await?;
    let sent = shop.sent("protection.apply").len();
    assert_eq!(last(&shop).pages, Check::PAGES);
    let remote = app.resolve::<dyn Remote>().await;
    let connection = remote.connect(&shop.server).await?;
    let latest = tokio::time::Instant::now() + std::time::Duration::from_secs(1);
    assert!(!site_protection::let_through(&connection, &shop.server, &site, &older, latest).await);
    assert_eq!(shop.sent("protection.apply").len(), sent);
    let after = shop.fresh().await?;
    assert!(!after.protection_unsure && after.protection_freed.is_none());
    Ok(())
}

/// The older release has an admin page at an address that mostly scanners ask for. Until Sokmo has read its
/// code, nobody knows that.
#[laravel::test]
async fn a_rollback_lets_the_pages_of_that_release_through_first(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    let older = older_release(&shop).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let before = last(&shop);
    assert_eq!(before.pages, Check::PAGES);
    let sent = shop.sent("protection.apply").len();

    let deployment = roll_back(&app, &shop, &older, true).await?;
    assert_eq!(deployment.status, DeploymentStatus::Succeeded);
    assert_eq!(shop.sent("protection.apply").len(), sent + 1);
    assert!(before_the_switch(&shop), "{:?}", shop.runner.keys());
    let secret = vec![Check::SecretFiles];
    assert_eq!(
        last(&shop),
        Protection {
            pages: secret,
            ..before
        },
        "only the pages change"
    );

    // Once it was read, only its own page stays free.
    counted(&shop, &[]);
    upkeep(&app, &shop).await;
    assert_eq!(shop.sent("protection.apply").len(), sent + 1);
    was_read(&shop, Some(vec![Check::DatabaseTools]), false).await?;
    upkeep(&app, &shop).await;
    assert_eq!(last(&shop).pages, [Check::Wordpress, Check::SecretFiles]);
    Ok(())
}

/// What Sokmo knows about that release already decides. Nothing is sent when nothing changes.
#[laravel::test]
async fn a_rollback_to_a_release_that_was_read_frees_only_its_pages(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    let older = older_release(&shop).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let facts = |pages: Vec<Check>| {
        Json(AppFacts {
            pages: Some(pages),
            ..AppFacts::default()
        })
    };
    let mut reading = create!(SiteAppReading {
        site_id: shop.site.id,
        release_id: older.id,
        facts: facts(vec![Check::DatabaseTools]),
    })
    .await?;
    roll_back(&app, &shop, &older, true).await?;
    assert!(before_the_switch(&shop));
    assert_eq!(last(&shop).pages, [Check::Wordpress, Check::SecretFiles]);

    // Back again. This time the other one has no such page either.
    let mut newer = Release::find_or_fail(shop.site.current_release_id.or_abort(404)?).await?;
    update!(newer { kept_position: Some(1) }).await?;
    support::deployed(&shop.site, &newer, DeploymentStatus::Succeeded).await?;
    update!(reading {
        release_id: newer.id,
        facts: facts(vec![]),
    })
    .await?;
    let sent = shop.sent("protection.apply").len();
    roll_back(&app, &shop, &newer, true).await?;
    assert_eq!(shop.sent("protection.apply").len(), sent);
    Ok(())
}

/// The visit of the server must not bring the rules back while the other release goes live, and has to when it
/// did not.
#[laravel::test]
async fn a_rollback_that_fails_gets_its_rules_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    let older = older_release(&shop).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let mut deployment = roll_back(&app, &shop, &older, false).await?;
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    assert_ne!(shop.fresh().await?.current_release_id, Some(older.id));
    assert!(before_the_switch(&shop));
    assert_eq!(last(&shop).pages, [Check::SecretFiles]);

    counted(&shop, &[]);
    update!(deployment {
        status: DeploymentStatus::Running
    })
    .await?;
    upkeep(&app, &shop).await;
    assert_eq!(last(&shop).pages, [Check::SecretFiles], "it still works on the site");
    update!(deployment {
        status: DeploymentStatus::Failed
    })
    .await?;
    upkeep(&app, &shop).await;
    assert_eq!(last(&shop).pages, Check::PAGES);
    Ok(())
}

/// Somebody asks for something new, and the setup that brings it fails. The site stays live.
async fn failed_setup(app: &Application, shop: &Shop) -> laravel::Result<()> {
    put(app, shop, json!({ "site": { "on": true, "per_minute": 600 } }))
        .await
        .assert_redirect();
    let mut site = shop.fresh().await?;
    update!(site {
        setup_status: SetupStatus::Failed,
        setup_waiting_at: None::<Timestamp>,
    })
    .await?;
    Ok(())
}

/// The visit of the server brings nothing to a site whose setup failed, except the rules that a rollback took
/// away. They come back as they were, without what that setup did not bring.
#[laravel::test]
async fn a_rollback_that_fails_gives_a_site_its_rules_back_after_a_failed_setup(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    let older = older_release(&shop).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let before = last(&shop);
    failed_setup(&app, &shop).await?;
    let mut deployment = roll_back(&app, &shop, &older, false).await?;
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    assert_eq!(last(&shop).pages, [Check::SecretFiles]);
    counted(&shop, &[]);

    // The worker went away in the middle, and nobody has said yet that the deploy is over.
    update!(deployment {
        status: DeploymentStatus::Running
    })
    .await?;
    upkeep(&app, &shop).await;
    assert_eq!(last(&shop).pages, [Check::SecretFiles], "it still works on the site");
    update!(deployment {
        status: DeploymentStatus::Failed
    })
    .await?;
    answers(&shop, "protection.apply", FakeResponse::exit(1).stderr("no space left"));
    upkeep(&app, &shop).await;
    assert!(shop.fresh().await?.protection_unsure, "the server did not take them");
    answers(&shop, "protection.apply", FakeResponse::ok());
    counted(&shop, &[]);
    upkeep(&app, &shop).await;
    assert_eq!(last(&shop), before);
    assert!(!shop.fresh().await?.protection_unsure);
    let sent = shop.sent("protection.apply").len();
    upkeep(&app, &shop).await;
    assert_eq!(shop.sent("protection.apply").len(), sent, "once is enough");
    Ok(())
}

/// The older release is live now. What it has itself stays free, and the rest is refused again once it was read.
#[laravel::test]
async fn a_rollback_after_a_failed_setup_refuses_only_what_that_release_lacks(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    let older = older_release(&shop).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let before = last(&shop);
    failed_setup(&app, &shop).await?;
    roll_back(&app, &shop, &older, true).await?;
    counted(&shop, &[]);
    upkeep(&app, &shop).await;
    assert_eq!(last(&shop).pages, [Check::SecretFiles], "nobody has read it yet");
    was_read(&shop, Some(vec![Check::DatabaseTools]), false).await?;
    upkeep(&app, &shop).await;
    let pages = vec![Check::Wordpress, Check::SecretFiles];
    assert_eq!(last(&shop), Protection { pages, ..before });
    Ok(())
}

/// A deploy took rules out, and the setup that should bring all of them does not reach the server either. The next
/// visit still knows which ones are missing.
#[laravel::test]
async fn a_setup_that_the_server_did_not_take_forgets_no_page_rules(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    let older = older_release(&shop).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let before = last(&shop);
    let deployment = roll_back(&app, &shop, &older, false).await?;
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    assert_eq!(last(&shop).pages, [Check::SecretFiles]);

    answers(&shop, "protection.apply", FakeResponse::exit(1).stderr("no space left"));
    let site = Box::pin(fails_to_set_up(&app, &shop)).await?;
    assert_eq!(site.setup_status, SetupStatus::Failed);

    answers(&shop, "protection.apply", FakeResponse::ok());
    counted(&shop, &[]);
    let sent = shop.sent("protection.apply").len();
    upkeep(&app, &shop).await;
    assert_eq!(shop.sent("protection.apply").len(), sent + 1);
    assert_eq!(last(&shop), before);
    let site = shop.fresh().await?;
    assert!(!site.protection_unsure && site.protection_freed.is_none());
    Ok(())
}

/// The server took the rules of the older release, and the panel never heard so. What that release has itself must
/// not be refused again.
#[laravel::test]
async fn an_answer_that_got_lost_before_a_rollback_refuses_no_page_of_that_release(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    let older = older_release(&shop).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let before = last(&shop);
    failed_setup(&app, &shop).await?;
    answers(&shop, "protection.apply", FakeResponse::exit(255));
    let deployment = roll_back(&app, &shop, &older, true).await?;
    assert_eq!(deployment.status, DeploymentStatus::Succeeded);
    assert!(shop.fresh().await?.protection_unsure);

    answers(&shop, "protection.apply", FakeResponse::ok());
    counted(&shop, &[]);
    was_read(&shop, Some(vec![Check::DatabaseTools]), false).await?;
    upkeep(&app, &shop).await;
    let pages = vec![Check::Wordpress, Check::SecretFiles];
    assert_eq!(last(&shop), Protection { pages, ..before });
    assert!(!shop.fresh().await?.protection_unsure);
    Ok(())
}

/// A rollback is the way out of an outage. The protection never stands in its way.
#[laravel::test]
async fn a_rollback_goes_on_when_the_rules_cannot_be_changed(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    let older = older_release(&shop).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    answers(
        &shop,
        "protection.apply",
        FakeResponse::exit(1).stderr("nginx: configuration file test failed"),
    );
    let deployment = roll_back(&app, &shop, &older, true).await?;
    assert_eq!(deployment.status, DeploymentStatus::Succeeded);
    let site = shop.fresh().await?;
    assert_eq!(
        (site.current_release_id, site.protection_unsure),
        (Some(older.id), true)
    );

    answers(&shop, "protection.apply", FakeResponse::ok());
    counted(&shop, &[]);
    upkeep(&app, &shop).await;
    assert_eq!(last(&shop).pages, [Check::SecretFiles]);
    assert!(!shop.fresh().await?.protection_unsure);
    Ok(())
}

/// Watch refuses nothing, so there is nothing to let through.
#[laravel::test]
async fn a_rollback_changes_no_rules_that_only_watch(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    let older = older_release(&shop).await?;
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    let sent = shop.sent("protection.apply").len();
    roll_back(&app, &shop, &older, true).await?;
    assert_eq!(shop.sent("protection.apply").len(), sent);
    Ok(())
}

/// A deploy can bring such a page too.
#[laravel::test]
async fn a_deploy_lets_the_pages_of_the_new_release_through_first(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    support::github_app(&shop.team).await?;
    let mut newer = Release::factory().for_(Release::site, &shop.site).create().await?;
    support::built_by_run(&mut newer, 555).await?;
    let http = Arc::new(FakeHttpClient::new());
    support::github_answers_for_deploy(&http, &newer.sha);
    app.swap(GitHub::fake(http));
    let site = shop.fresh().await?;
    let live = Release::find_or_fail(site.current_release_id.or_abort(404)?).await?;
    support::switch_from(&shop.runner, &live.sha);
    shop.runner.on_key("site.answer", FakeResponse::ok().stdout("200"));
    let deployment = deployments::deploy(&site, &newer, Trigger::Manual, Actor::User(&shop.owner)).await?;
    let id = deployment.id;
    Box::pin(app.job(RunDeployment { deployment }).into_future())
        .await
        .assert_succeeded();
    assert_eq!(Deployment::find_or_fail(id).await?.status, DeploymentStatus::Succeeded);
    assert!(before_the_switch(&shop), "{:?}", shop.runner.keys());
    assert_eq!(last(&shop).pages, [Check::SecretFiles]);
    Ok(())
}

/// The server lost the settings and goes on with its old file, so Off has to be said there.
#[laravel::test]
async fn off_is_sent_to_a_server_that_lost_the_settings(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let nothing = serde_json::to_string(&Sums::default())?;
    answers(&shop, "protection.sums", FakeResponse::ok().stdout(nothing));
    upkeep(&app, &shop).await;
    put(&app, &shop, json!({ "mode": "off" })).await.assert_redirect();
    let needed = Server::find_or_fail(shop.server.id).await?.required_agent().await?;
    assert_eq!(needed, PROTECTION_AGENT, "an older agent cannot turn it off");
    let site = shop.fresh().await?;
    if site.setup_waiting_at.is_some() {
        set_up(&app, &shop).await?;
    }
    upkeep(&app, &shop).await;
    assert!(!last(&shop).is_active(), "the server still refuses");
    let sent = shop.sent("protection.apply").len();
    upkeep(&app, &shop).await;
    assert_eq!(shop.sent("protection.apply").len(), sent, "once is enough");
    Ok(())
}

/// The server took it, and the panel never heard so. Then nobody knows what is there.
#[laravel::test]
async fn an_answer_that_got_lost_is_asked_for_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    counted(&shop, &[]);
    stands_behind(&shop, Behind::Other).await?;
    answers(&shop, "protection.apply", FakeResponse::exit(255));
    upkeep(&app, &shop).await;
    assert!(last(&shop).sign_in.is_none(), "it can have arrived");
    // The domain leads to the server again before the next visit.
    let site = &mut shop.site;
    site.refresh().await?;
    update!(site {
        behind: Json(BehindOf::default())
    })
    .await?;
    counted(&shop, &[]);
    upkeep(&app, &shop).await;
    assert!(last(&shop).sign_in.is_some(), "the limits are missing there");
    let sent = shop.sent("protection.apply").len();
    upkeep(&app, &shop).await;
    assert_eq!(shop.sent("protection.apply").len(), sent, "once is enough");
    Ok(())
}

/// Three days in UTC can be two where somebody looks.
#[laravel::test]
async fn the_question_is_the_same_wherever_somebody_looks(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    app.travel_to("2026-12-04T03:00:00Z".parse::<Timestamp>()?);
    let at = |text: &str| row(text.parse().unwrap(), Check::SignIn, "/login", OFFICE, 9);
    let office = vec![
        at("2026-12-01T23:00:00Z"),
        at("2026-12-02T01:00:00Z"),
        at("2026-12-03T01:00:00Z"),
    ];
    rows(&shop, office);
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    assert!(last(&shop).sign_in.unwrap().only_watches);
    for (zone, days) in [("UTC", 3), ("Asia/Kuala_Lumpur", 2)] {
        let question = seen(&app, &shop, &format!("?zone={zone}")).await["question"].clone();
        assert_eq!(question["address"], "203.0.113.80", "{zone}");
        assert_eq!(question["days"].as_array().unwrap().len(), days, "{zone}");
    }
    Ok(())
}

/// What Watch let through is no refusal.
#[laravel::test]
async fn hits_of_watch_are_not_told_as_refused(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    pager(&shop).await?;
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    app.travel_to("2026-12-03T10:59:00Z".parse::<Timestamp>()?);
    rows(&shop, vec![]);
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    assert!(!last(&shop).sign_in.unwrap().only_watches);
    app.travel(6.minutes());
    // In the hour of the change nobody knows which were refused.
    counted(&shop, &[(1, 150), (0, 3)]);
    upkeep(&app, &shop).await;
    assert!(told().await?.is_empty(), "Watch let them through");
    // From the next whole hour on it is one.
    app.travel(1.hour());
    counted(&shop, &[(2, 150), (1, 3), (0, 1600)]);
    upkeep(&app, &shop).await;
    assert_eq!(told().await?.len(), 1);
    Ok(())
}

/// A limit that waited for an answer only counted until then.
#[laravel::test]
async fn hits_before_the_answer_are_not_told_as_refused(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    pager(&shop).await?;
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    app.travel_to("2026-12-04T11:00:00Z".parse::<Timestamp>()?);
    let at = laravel::now().timestamp();
    let office = (0..3).map(|day| row(at.minus(day.days()), Check::SignIn, "/login", OFFICE, 9));
    rows(&shop, office.collect());
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    assert!(last(&shop).sign_in.unwrap().only_watches);
    app.travel(1.day());
    choose(&app, &shop, json!({ "keep": "sign_in" })).await?;
    counted(&shop, &[(1, 150), (0, 120)]);
    upkeep(&app, &shop).await;
    assert!(told().await?.is_empty(), "it only counted until now");
    app.travel(1.hour());
    counted(&shop, &[(2, 150), (1, 120), (0, 1600)]);
    upkeep(&app, &shop).await;
    assert_eq!(told().await?.len(), 1);
    Ok(())
}

/// Its tab is not there, so the list leads somewhere else.
#[laravel::test]
async fn the_list_says_which_server_cannot_protect(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app).await?;
    let (older, _) = support::site_with_releases(&shop.team, 1).await?;
    let server = &mut shop.server;
    server.refresh().await?;
    update!(server {
        agent_version: Some("0.15.0")
    })
    .await?;
    let _ = older;
    let page = app.get("/sites/protection").acting_as(&shop.owner).await;
    let page = page.assert_ok().assert_inertia().page().clone();
    let rows = page.props["sites"]["rows"].as_array().unwrap().clone();
    let id = json!(shop.site.public_id);
    let row = rows.iter().find(|row| row["id"] == id).unwrap();
    assert_eq!(row["mode"], json!(null));
    Ok(())
}

/// Nobody knows any more what the server has.
async fn unsure(shop: &Shop) -> laravel::Result<()> {
    let mut site = shop.fresh().await?;
    update!(site {
        protection_unsure: true
    })
    .await?;
    Ok(())
}

async fn fails_to_set_up(app: &Application, shop: &Shop) -> laravel::Result<Site> {
    let site = shop.fresh().await?;
    Box::pin(app.job(SetUpSite { site_id: site.id }).into_future())
        .await
        .assert_succeeded();
    shop.fresh().await
}

/// The server lost its newer agent, or never had one. Whoever chose a mode must still find the way to Off.
#[laravel::test]
async fn a_chosen_mode_keeps_its_tab_on_an_older_agent(app: Application) -> laravel::Result<()> {
    const NEEDS: &str = "This needs sokmo-agent 0.16.0 or newer. The server installs it by itself within a day.";
    let queue = queue::fake();
    let mut shop = shop(&app).await?;
    put(&app, &shop, json!({ "mode": "watch" })).await.assert_redirect();
    let version = FakeResponse::ok().stdout("sokmo-agent 0.15.0 protocol 1 configured");
    shop.runner.forget_answers().on_key("agent.version", version);
    let site = Box::pin(fails_to_set_up(&app, &shop)).await?;
    assert_eq!(site.setup_status, SetupStatus::Failed);
    assert!(site.setup_error.unwrap().contains("sokmo-agent 0.16.0"));
    shop.server.refresh().await?;
    assert_eq!(shop.server.agent_version.as_deref(), Some("0.15.0"));

    assert_eq!(site_prop(&app, &shop).await["protection"], "watch");
    let tab = prop(&app, &shop).await;
    assert_eq!((&tab["mode"], &tab["needs_agent"]), (&json!("watch"), &json!(NEEDS)));
    for wish in [json!({ "mode": "on" }), json!({ "limits": false })] {
        assert_eq!(refused(&app, &shop, wish).await.1, NEEDS);
    }

    // Nothing was sent, so Off is the end of it: the site is set up, and the tab goes.
    drop(queue); // It counts from here, and holds the setup of Watch no longer.
    let queue = queue::fake();
    let answer = put(&app, &shop, json!({ "mode": "off" })).await;
    answer
        .assert_redirect_to(shop.path(""))
        .assert_session_missing("errors");
    assert_eq!(queue.pushed::<SetUpSite>().len(), 1);
    let site = set_up(&app, &shop).await?;
    assert_eq!(site.protection_mode, ProtectionMode::Off);
    assert!(shop.sent("protection.apply").is_empty());
    assert_eq!(site_prop(&app, &shop).await["protection"], json!(null));

    // What the server took or may have taken is not over with a word in the panel.
    let on = Protection {
        mode: ProtectionMode::On.engine(),
        ..Protection::default()
    };
    for (sent, unsure) in [(Some(Protection::default()), false), (Some(on), false), (None, true)] {
        let waits = unsure || sent != Some(Protection::default());
        let mut site = shop.fresh().await?;
        update!(site {
            protection_sent: sent.map(|sent| Json(Box::new(sent))),
            protection_unsure: unsure,
        })
        .await?;
        let tab = prop(&app, &shop).await;
        assert_eq!((&tab["mode"], &tab["needs_agent"]), (&json!("off"), &json!(NEEDS)));
        assert_eq!(tab["off_waits"] == json!(true), waits, "{tab}");
    }
    Ok(())
}

/// The limit would count everybody behind the proxy as one visitor, for as long as the setup fails.
#[laravel::test]
async fn an_unsure_server_gets_the_limits_after_the_proxy(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    Box::pin(choose(&app, &shop, json!({ "mode": "on", "site": { "on": false } }))).await?;
    stands_behind(&shop, Behind::Cloudflare).await?;
    Box::pin(unsure(&shop)).await?;
    Box::pin(arrive(&app, &shop, json!({ "how": "cloudflare", "proxies": [] }))).await;

    answers(&shop, "site.apply", FakeResponse::exit(1).stderr("Error: no"));
    let commands = shop.runner.keys().len();
    let site = Box::pin(fails_to_set_up(&app, &shop)).await?;
    assert_eq!(site.setup_status, SetupStatus::Failed);
    assert_eq!(order(&shop, commands), ["protection.apply", "site.apply"]);
    assert_eq!(last(&shop).sign_in, None, "the server does not know the proxy yet");
    assert!(last(&shop).is_active());

    answers(&shop, "site.apply", FakeResponse::ok());
    Box::pin(unsure(&shop)).await?;
    let commands = shop.runner.keys().len();
    let site = Box::pin(set_up(&app, &shop)).await?;
    let steps = order(&shop, commands);
    assert_eq!(steps, ["protection.apply", "site.apply", "protection.apply"]);
    assert!(last(&shop).sign_in.is_some());
    assert_eq!(*site.protection_sent.unwrap().0, last(&shop));
    Ok(())
}

/// The same when the server is known to have the other limit.
#[laravel::test]
async fn a_new_limit_goes_after_the_proxy(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on", "sign_in": { "on": false } })).await?;
    let already = shop.sent("protection.apply").len();
    arrive(&app, &shop, json!({ "how": "proxies", "proxies": ["203.0.113.7"] })).await;
    stands_behind(&shop, Behind::Other).await?;
    let first = json!({ "sign_in": { "on": true }, "site": { "on": false } });
    choose(&app, &shop, first).await?;
    let sent = shop.sent("protection.apply")[already..].to_vec();
    let sent: Vec<Protection> = sent.iter().map(|sent| serde_json::from_str(sent).unwrap()).collect();
    assert_eq!(sent.len(), 2);
    assert!(sent[0].sign_in.is_none() && sent[0].site.is_none());
    assert!(sent[1].sign_in.is_some() && sent[1].site.is_none());
    Ok(())
}

/// A visit that is still bringing On, while somebody turns it off: the server hears Off last.
#[laravel::test]
async fn a_setup_waits_for_the_visit_that_sends(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    Box::pin(unsure(&shop)).await?;
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("protection.apply");
    shop.runner = remote.install(&app);
    answers(&shop, "protection.sums", FakeResponse::exit(1));

    let change = async {
        pause.started.notified().await;
        put(&app, &shop, json!({ "mode": "off" })).await.assert_redirect();
        let setup = async { set_up(&app, &shop).await };
        let resumes = async {
            // Time enough for a setup that does not wait.
            let second = tokio::time::timeout(std::time::Duration::from_millis(700), pause.started.notified());
            assert!(second.await.is_err(), "two workers send at the same time");
            pause.resume.notify_one();
            pause.started.notified().await;
            pause.resume.notify_one();
        };
        let (site, ()) = tokio::join!(Box::pin(setup), resumes);
        site
    };
    let ((), change) = tokio::join!(Box::pin(upkeep(&app, &shop)), Box::pin(change));
    change?;
    let modes: Vec<Value> = shop
        .sent("protection.apply")
        .iter()
        .map(|sent| serde_json::from_str::<Value>(sent).unwrap()["mode"].clone())
        .collect();
    assert_eq!(modes, ["on", "off"]);
    let site = shop.fresh().await?;
    assert_eq!(*site.protection_sent.unwrap().0, Protection::default());
    assert!(!site.protection_unsure);
    Ok(())
}

/// On was saved at 10:59, and its setup came at 11:15. Until then the server went on with Watch.
#[laravel::test]
async fn hits_before_the_server_took_on_are_not_told_as_refused(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    pager(&shop).await?;
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    app.travel_to("2026-12-03T10:59:00Z".parse::<Timestamp>()?);
    rows(&shop, vec![]);
    put(&app, &shop, json!({ "mode": "on" })).await.assert_redirect();
    app.travel(16.minutes());
    set_up(&app, &shop).await?;
    counted(&shop, &[(0, 150)]);
    upkeep(&app, &shop).await;
    assert!(told().await?.is_empty(), "Watch let some of them through");
    app.travel(1.hour());
    counted(&shop, &[(1, 150), (0, 1600)]);
    upkeep(&app, &shop).await;
    assert_eq!(told().await?.len(), 1);
    Ok(())
}

/// Which hours of the page are marked.
async fn marks(app: &Application, shop: &Shop) -> Vec<bool> {
    let hours = prop(app, shop).await["hours"].as_array().unwrap().clone();
    hours.iter().map(|hour| hour["only_counted"] == json!(true)).collect()
}

async fn some_only_counted(app: &Application, shop: &Shop) -> laravel::Result<Value> {
    Ok(agent_reads(app, shop).await?["some_only_counted"].clone())
}

/// What an agent hears of the protection.
pub(crate) async fn agent_reads(app: &Application, shop: &Shop) -> laravel::Result<Value> {
    let token = AccessToken::issue(&shop.owner, "reader", TokenScope::Read).await?;
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "get_protection", "arguments": { "site_id": shop.site.id } } });
    let answer = app
        .post("/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .token(&token.plain_text)
        .body(body.to_string());
    let answer: Value = Box::pin(answer.into_future()).await.json();
    let said = &answer["result"]["structuredContent"];
    assert!(said["mode"].is_string(), "{answer}");
    Ok(said.clone())
}

/// The numbers are for whole hours, so those of the first one after Watch can be from before.
/// The hours are for everybody who may see the site, and the message about Watch goes out by itself.
#[laravel::test]
async fn an_unknown_check_is_not_called_nobody(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    pager(&shop).await?;
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    app.travel(8.days());
    let hour = laravel::now().timestamp().as_second() / 3600 * 3600;
    let sums = json!({ "read_at": hour, "sites": [
        { "site": shop.site.id, "hours": { hour.to_string(): { "refused": { "robots": 7 } } } }
    ] });
    answers(&shop, "protection.sums", FakeResponse::ok().stdout(sums.to_string()));
    upkeep(&app, &shop).await;
    let hours = prop(&app, &shop).await["hours"].clone();
    assert_eq!(hours[0]["unknown"], true, "{hours}");
    let words = told().await?;
    assert_eq!(words.len(), 1, "{words:?}");
    assert!(
        words[0]
            .1
            .starts_with("The server counted something that this version of Sokmo does not know."),
        "{words:?}"
    );
    Ok(())
}

#[laravel::test]
async fn hours_from_before_the_server_took_on_are_marked(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    counted(&shop, &[(0, 7)]);
    upkeep(&app, &shop).await;
    assert_eq!(marks(&app, &shop).await, [false], "Watch says so of all its numbers");
    rows(&shop, vec![]);
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    assert_eq!(
        (marks(&app, &shop).await, some_only_counted(&app, &shop).await?),
        (vec![true], json!(true))
    );

    // The hours after it are refused, also when the panel was not sure for a while.
    app.travel(2.hours());
    counted(&shop, &[(2, 7), (0, 5)]);
    upkeep(&app, &shop).await;
    Box::pin(unsure(&shop)).await?;
    upkeep(&app, &shop).await;
    assert!(!shop.fresh().await?.protection_unsure);
    assert_eq!(
        (marks(&app, &shop).await, some_only_counted(&app, &shop).await?),
        (vec![true, false], json!(true))
    );
    app.travel(23.hours());
    assert_eq!(some_only_counted(&app, &shop).await?, json!(null));

    // Before On from Off, nobody counted.
    choose(&app, &shop, json!({ "mode": "off" })).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    counted(&shop, &[(0, 3)]);
    upkeep(&app, &shop).await;
    assert_eq!(marks(&app, &shop).await.last(), Some(&false));
    Ok(())
}

/// The question stays open until its answer can start something.
#[laravel::test]
async fn a_limit_that_is_off_cannot_be_started(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    app.travel_to("2026-12-04T11:00:00Z".parse::<Timestamp>()?);
    let at = laravel::now().timestamp();
    let office = (0..3).map(|day| row(at.minus(day.days()), Check::SignIn, "/login", OFFICE, 9));
    rows(&shop, office.collect());
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let start = json!({ "keep": "sign_in" });
    for (off, on) in [
        (json!({ "limits": false }), json!({ "limits": true })),
        (
            json!({ "sign_in": { "on": false } }),
            json!({ "sign_in": { "on": true } }),
        ),
    ] {
        choose(&app, &shop, off).await?;
        let (field, text) = refused(&app, &shop, start.clone()).await;
        assert_eq!(
            (field.as_str(), text.as_str()),
            ("keep", "Turn the sign-in limit on first.")
        );
        choose(&app, &shop, on).await?;
    }
    stands_behind(&shop, Behind::Cloudflare).await?;
    let (field, text) = refused(&app, &shop, start.clone()).await;
    assert_eq!(field, "keep");
    assert!(text.contains("Cloudflare"), "{text}");
    assert!(shop.fresh().await?.protection.sign_in.only_watches);

    let mut site = shop.fresh().await?;
    update!(site {
        behind: Json(BehindOf::default())
    })
    .await?;
    choose(&app, &shop, start).await?;
    assert!(!last(&shop).sign_in.unwrap().only_watches);
    Ok(())
}

/// Also when it ran out of time: then nothing after its question to GitHub runs. Only its end plans it.
#[laravel::test]
async fn a_reading_that_failed_is_planned_again_once(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    was_read(&shop, None, false).await?;
    app.swap(GitHub::fake(Arc::new(FakeHttpClient::new())));
    support::github_app(&shop.team).await?;
    let mut site = shop.fresh().await?;
    update!(site {
        runtime: Runtime::Php,
        php_version: Some("8.4"),
    })
    .await?;
    let release = Release::find_or_fail(site.current_release_id.or_abort(404)?).await?;
    let already = queue.pushed::<ReadLiveCode>().len();
    let job = ReadRelease {
        site_id: site.id,
        release: release.clone(),
    };
    app.job(job).await.assert_failed();
    assert_eq!(queue.pushed::<ReadLiveCode>().len(), already, "its end does that");
    let job = ReadRelease {
        site_id: site.id,
        release,
    };
    job.failed(&laravel::Error::msg("it took too long")).await?;
    assert_eq!(queue.pushed::<ReadLiveCode>().len(), already + 1);
    Ok(())
}

/// The server has not heard of On yet, so Off looks like what it has. The setup that runs would still send On
/// after it, and when a later step fails, nothing would correct that.
#[laravel::test]
async fn nobody_chooses_past_a_setup_that_runs(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app).await?;
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("site.apply");
    shop.runner = remote.install(&app);
    answers(&shop, "site.env", FakeResponse::exit(1).stderr("Error: no"));
    put(&app, &shop, json!({ "mode": "on" })).await.assert_redirect();
    let change = async {
        pause.started.notified().await;
        let answer = put(&app, &shop, json!({ "mode": "off" })).await;
        pause.resume.notify_one();
        answer
    };
    let (site, answer) = tokio::join!(Box::pin(fails_to_set_up(&app, &shop)), Box::pin(change));
    let site = site?;
    assert_eq!(site.setup_status, SetupStatus::Failed);
    assert_eq!(
        site.protection_mode.engine(),
        last(&shop).mode,
        "the panel and the server"
    );
    answer.assert_invalid(&["mode"]);

    // Nothing runs any more, so now it can be chosen.
    let runner = support::FakeRemote::new().install(&app);
    shop.runner = runner;
    answers(&shop, "site.env", FakeResponse::ok());
    let site = Box::pin(choose(&app, &shop, json!({ "mode": "off" }))).await?;
    assert_eq!(*site.protection_sent.unwrap().0, Protection::default());
    assert_eq!(last(&shop), Protection::default());
    Ok(())
}

/// The same for what is allowed: the setup has read it already.
#[laravel::test]
async fn nothing_is_taken_back_past_a_setup_that_runs(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let page = json!({ "what": "path", "path": "/invoices" });
    allow(&app, &shop, page.clone()).await.assert_redirect();
    let mut site = shop.fresh().await?;
    update!(site {
        setup_status: SetupStatus::Running,
        setup_waiting_at: None::<Timestamp>,
    })
    .await?;
    let id = prop(&app, &shop).await["allowed"][0]["id"].clone();
    let undo = app.delete(shop.path(&format!("/protection/allowed/{}", id.as_str().unwrap())));
    Box::pin(undo.acting_as(&shop.owner).into_future())
        .await
        .assert_invalid(&["mode"]);
    assert_eq!(prop(&app, &shop).await["allowed"].as_array().unwrap().len(), 1);

    // Also what looks as if the server has it: that setup began before a proxy was seen, so it sends limits.
    let mut site = shop.fresh().await?;
    let mut sent = site.protection_sent.clone().unwrap();
    (sent.sign_in, sent.site) = (None, None);
    let mut settings = site.protection.0.clone();
    settings.limits = true;
    update!(site {
        behind: Json(BehindOf::from([(OLD.to_owned(), Behind::Cloudflare)])),
        protection: Json(settings),
        protection_sent: Some(sent),
    })
    .await?;
    SiteProtectionAllowance::query().delete().await?;
    let (field, text) = refused(&app, &shop, json!({ "limits": false })).await;
    assert_eq!(field, "mode");
    assert!(text.starts_with("Wait for the deploy, setup"), "{text}");
    Ok(())
}

/// A visit is busy with one site. Meanwhile a setup brings another one an address that was just allowed.
#[laravel::test]
async fn a_visit_does_not_send_what_it_read_before(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let first = shop.fresh().await?;
    let (mut other, _) = support::site_with_releases(&shop.team, 1).await?;
    update!(other {
        server_id: shop.server.id,
        setup_status: SetupStatus::Ok,
        protection_mode: ProtectionMode::On,
        protection_since: first.protection_since,
        protection_unsure: true,
    })
    .await?;
    unsure(&shop).await?;
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("protection.apply");
    shop.runner = remote.install(&app);
    answers(&shop, "protection.sums", FakeResponse::exit(1));

    let office = json!({ "what": "address", "check": "site", "addresses": ["203.0.113.80"] });
    let change = async {
        pause.started.notified().await;
        let allowed = app.post(format!("/sites/{}/protection/allowed", other.public_id));
        let allowed = allowed.acting_as(&shop.owner).json(office).into_future();
        Box::pin(allowed).await.assert_session_missing("errors");
        let known = site_protection::Known::load(other.id).await?;
        let mut now = Site::find_or_fail(other.id).await?;
        let wanted = site_protection::wanted(&now, &shop.server, &known);
        assert_eq!(wanted.site.as_ref().map(|limit| limit.allowed.len()), Some(1));
        update!(now {
            setup_waiting_at: None::<Timestamp>,
            protection_sent: Some(Json(Box::new(wanted))),
            protection_unsure: false,
        })
        .await?;
        pause.resume.notify_one();
        let second = tokio::time::timeout(std::time::Duration::from_millis(700), pause.started.notified());
        let sends = second.await.is_ok();
        pause.resume.notify_one();
        Ok::<_, laravel::Error>(sends)
    };
    let ((), sends) = tokio::join!(Box::pin(upkeep(&app, &shop)), Box::pin(change));
    assert!(!sends?, "the address was allowed, and the visit takes it back");
    let sent = Site::find_or_fail(other.id).await?.protection_sent.unwrap();
    assert_eq!(sent.site.as_ref().unwrap().allowed.len(), 1);
    Ok(())
}

/// A proxy is saved together with `wish`, and the server does not take the site. What it has then.
async fn stuck_before_the_proxy(app: &Application, shop: &Shop, wish: Value) -> laravel::Result<Protection> {
    arrive(app, shop, json!({ "how": "cloudflare", "proxies": [] })).await;
    stands_behind(shop, Behind::Cloudflare).await?;
    put(app, shop, wish).await.assert_session_missing("errors");
    answers(shop, "site.apply", FakeResponse::exit(1).stderr("Error: no"));
    let commands = shop.runner.keys().len();
    let site = Box::pin(fails_to_set_up(app, shop)).await?;
    assert_eq!(site.setup_status, SetupStatus::Failed);
    assert_eq!(order(shop, commands), ["protection.apply", "site.apply"]);
    Ok(last(shop))
}

/// Watch had both limits there. On must not make one of them refuse before the server knows the proxy.
#[laravel::test]
async fn a_limit_that_watched_refuses_after_the_proxy(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    rows(&shop, vec![]);
    let wish = json!({ "mode": "on", "site": { "on": false } });
    let has = Box::pin(stuck_before_the_proxy(&app, &shop, wish)).await?;
    assert!(has.sign_in.is_none() && has.site.is_none(), "{has:?}");

    answers(&shop, "site.apply", FakeResponse::ok());
    Box::pin(set_up(&app, &shop)).await?;
    assert!(last(&shop).sign_in.is_some() && last(&shop).site.is_none());
    Ok(())
}

/// The same for a limit that waited for an answer, and for one that gets stricter.
#[laravel::test]
async fn a_limit_gets_no_stricter_before_the_proxy(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on", "sign_in": { "per_minute": 10 } })).await?;
    let wish = json!({ "sign_in": { "per_minute": 3 }, "site": { "on": false } });
    let has = Box::pin(stuck_before_the_proxy(&app, &shop, wish)).await?;
    assert_eq!(has.sign_in.map(|limit| limit.per_minute), Some(10));
    assert!(has.site.is_none());
    answers(&shop, "site.apply", FakeResponse::ok());
    Box::pin(set_up(&app, &shop)).await?;
    assert_eq!(last(&shop).sign_in.map(|limit| limit.per_minute), Some(3));

    let mut site = shop.fresh().await?;
    let mut settings = site.protection.0.clone();
    settings.sign_in.only_watches = true;
    settings.site.on = true;
    update!(site {
        protection: Json(settings)
    })
    .await?;
    Box::pin(choose(&app, &shop, json!({ "scanners": false }))).await?;
    assert!(last(&shop).sign_in.unwrap().only_watches && last(&shop).site.is_some());
    let wish = json!({ "keep": "sign_in", "site": { "on": false } });
    let has = Box::pin(stuck_before_the_proxy(&app, &shop, wish)).await?;
    assert!(has.sign_in.unwrap().only_watches);
    Ok(())
}

/// Allowing somebody says whose tries they were. It cannot start a limit that is off.
#[laravel::test]
async fn allowing_an_address_does_not_answer_for_a_limit_that_is_off(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    for (n, limits) in [json!({ "limits": false }), json!({ "sign_in": { "on": false } })]
        .into_iter()
        .enumerate()
    {
        Box::pin(allows_while_off(&app, &shop, n, limits)).await?;
    }

    // Now the limit can start, and "Yes, allow" is an answer although the address is allowed already.
    let again = json!({ "what": "address", "check": "sign_in", "addresses": ["203.0.113.80"] });
    allow(&app, &shop, again.clone()).await.assert_redirect();
    set_up(&app, &shop).await?;
    let limit = last(&shop).sign_in.unwrap();
    assert_eq!((limit.only_watches, limit.allowed.len()), (false, 2));
    let said = AuditLog::query().count().await?;
    allow(&app, &shop, again).await.assert_redirect();
    assert_eq!(AuditLog::query().count().await?, said, "it is so already");
    Ok(())
}

/// Allows one more address while the limit is off, and looks at what that changed.
async fn allows_while_off(app: &Application, shop: &Shop, n: usize, limits: Value) -> laravel::Result<()> {
    choose(app, shop, limits).await?;
    let mut site = shop.fresh().await?;
    let mut settings = site.protection.0.clone();
    settings.sign_in.only_watches = true;
    settings.sign_in.answered = false;
    update!(site {
        protection: Json(settings),
        protection_needs: Some(ProtectionNeed::Look),
    })
    .await?;
    let address = format!("203.0.113.{}", 80 + n);
    let body = json!({ "what": "address", "check": "sign_in", "addresses": [address] });
    allow(app, shop, body)
        .await
        .assert_redirect()
        .assert_session_missing("errors");
    let site = shop.fresh().await?;
    let sign_in = &site.protection.sign_in;
    assert_eq!((sign_in.only_watches, sign_in.answered), (true, false), "case {n}");
    assert_eq!(site.protection_needs, Some(ProtectionNeed::Look));
    choose(app, shop, json!({ "limits": true, "sign_in": { "on": true } })).await?;
    let limit = last(shop).sign_in.unwrap();
    assert_eq!((limit.only_watches, limit.allowed.len()), (true, n + 1));
    Ok(())
}

/// Watch, Off and On in the same hour: the number of that hour has hits that were let through.
#[laravel::test]
async fn hours_of_watch_stay_marked_after_off(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    app.travel(10.minutes());
    choose(&app, &shop, json!({ "mode": "off" })).await?;
    app.travel(5.minutes());
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    app.travel(1.hour());
    counted(&shop, &[(1, 40), (0, 5)]);
    upkeep(&app, &shop).await;
    assert_eq!(marks(&app, &shop).await, [true, false]);
    assert_eq!(some_only_counted(&app, &shop).await?, json!(true));

    // The next day it is over: whoever turns it off and on again had only refusals.
    app.travel(25.hours());
    choose(&app, &shop, json!({ "mode": "off" })).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    counted(&shop, &[(0, 3)]);
    upkeep(&app, &shop).await;
    assert_eq!(marks(&app, &shop).await.last(), Some(&false));
    assert_eq!(some_only_counted(&app, &shop).await?, json!(null));
    Ok(())
}

/// The same when only the sign-in limit counted, and for as long as the server has not taken On.
#[laravel::test]
async fn hours_of_a_limit_that_waited_stay_marked_after_off(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let mut site = shop.fresh().await?;
    let mut settings = site.protection.0.clone();
    settings.sign_in.only_watches = true;
    update!(site {
        protection: Json(settings)
    })
    .await?;
    choose(&app, &shop, json!({ "scanners": false })).await?;
    assert!(last(&shop).sign_in.unwrap().only_watches);
    app.travel(5.minutes());
    choose(&app, &shop, json!({ "mode": "off" })).await?;
    app.travel(5.minutes());
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    counted(&shop, &[(0, 40)]);
    upkeep(&app, &shop).await;
    assert!(!last(&shop).sign_in.unwrap().only_watches);
    assert_eq!(marks(&app, &shop).await, [true]);

    // Off never arrived, so that limit still only counts there.
    let mut site = shop.fresh().await?;
    let mut sent = site.protection_sent.clone().unwrap();
    sent.sign_in.as_mut().unwrap().only_watches = true;
    let refuses = serde_json::from_value(json!({}))?;
    update!(site {
        protection_sent: Some(sent),
        protection_refuses: Json(refuses),
    })
    .await?;
    put(&app, &shop, json!({ "mode": "off" })).await.assert_redirect();
    put(&app, &shop, json!({ "mode": "on" })).await.assert_redirect();
    assert_eq!(marks(&app, &shop).await, [true]);
    set_up(&app, &shop).await?;

    // Neither here, so the server is still in Watch.
    choose(&app, &shop, json!({ "mode": "watch" })).await?;
    app.travel(3.hours());
    counted(&shop, &[(0, 7)]);
    upkeep(&app, &shop).await;
    put(&app, &shop, json!({ "mode": "off" })).await.assert_redirect();
    put(&app, &shop, json!({ "mode": "on" })).await.assert_redirect();
    assert_eq!(marks(&app, &shop).await.last(), Some(&true));
    Ok(())
}

/// Two sites are off, and the server of one has not heard of it.
#[laravel::test]
async fn the_list_says_when_off_has_not_arrived(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app).await?;
    support::site_with_releases(&shop.team, 1).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    put(&app, &shop, json!({ "mode": "off" })).await.assert_redirect();
    let list = async |query: &str| {
        let page = app.get(format!("/sites/protection{query}")).acting_as(&shop.owner);
        let page = Box::pin(page.into_future()).await;
        json!(page.assert_ok().assert_inertia().page().props)
    };
    let modes = |page: &Value| -> Vec<Value> {
        let rows = page["sites"]["rows"].as_array().unwrap();
        rows.iter().map(|row| row["mode"].clone()).collect()
    };
    let waits = json!({ "on": 0, "watch": 0, "off": 1, "off_waits": 1 });
    let all = list("").await;
    assert_eq!(all["counts"], waits);
    assert!(modes(&all).contains(&json!("off_waits")), "{all}");
    assert_eq!(modes(&list("?mode=off_waits").await), [json!("off_waits")]);
    assert!(!modes(&list("?mode=off").await).contains(&json!("off_waits")));
    assert_eq!(agent_reads(&app, &shop).await?["off_waits"], json!(true));

    set_up(&app, &shop).await?;
    let all = list("").await;
    assert_eq!(all["counts"], json!({ "on": 0, "watch": 0, "off": 2, "off_waits": 0 }));
    assert!(!modes(&all).contains(&json!("off_waits")));
    assert_eq!(agent_reads(&app, &shop).await?["off_waits"], json!(null));

    // Nobody knows whether the server has something.
    unsure(&shop).await?;
    assert_eq!(list("").await["counts"], waits);
    Ok(())
}

/// A visit is busy with one site. Meanwhile a setup turns another one off, so the server names it no longer.
#[laravel::test]
async fn a_visit_does_not_miss_a_site_that_went_off(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app).await?;
    choose(&app, &shop, json!({ "mode": "on" })).await?;
    let first = shop.fresh().await?;
    let (mut other, _) = support::site_with_releases(&shop.team, 1).await?;
    update!(other {
        server_id: shop.server.id,
        setup_status: SetupStatus::Ok,
        protection_mode: ProtectionMode::On,
        protection_since: first.protection_since,
        protection_sent: first.protection_sent,
        protection_unsure: true,
    })
    .await?;
    unsure(&shop).await?;
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("protection.apply");
    shop.runner = remote.install(&app);
    counted(&shop, &[(0, 1)]);
    let change = async {
        pause.started.notified().await;
        let mut now = Site::find_or_fail(other.id).await?;
        update!(now {
            protection_mode: ProtectionMode::Off,
            protection_sent: Some(Json(Box::default())),
            protection_unsure: false,
        })
        .await?;
        pause.resume.notify_one();
        Ok::<_, laravel::Error>(())
    };
    let ((), changed) = tokio::join!(Box::pin(upkeep(&app, &shop)), Box::pin(change));
    changed?;
    assert_eq!(shop.sent("protection.apply").len(), 1);
    assert!(!Site::find_or_fail(other.id).await?.protection_unsure);
    Ok(())
}

/// The server can have newer settings than the copy, also Off. So nothing goes there before a person looked.
#[laravel::test]
async fn after_a_restore_only_a_person_sends_the_protection(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for mode in ["on", "off"] {
        let shop = shop(&app).await?;
        choose(&app, &shop, json!({ "mode": "on" })).await?;
        if mode == "off" {
            choose(&app, &shop, json!({ "mode": "off" })).await?;
        }
        let before = shop.sent("protection.apply").len();
        assert!(prop(&app, &shop).await["held"].is_null());
        app.command("sokmo:after-restore").await.assert_successful();

        // Somebody turned it off after the copy, so the server names no such site.
        let nothing = serde_json::to_string(&Sums::default())?;
        answers(&shop, "protection.sums", FakeResponse::ok().stdout(nothing));
        for _ in 0..2 {
            upkeep(&app, &shop).await;
        }
        // What the server should have changes by itself: the code was read again.
        was_read(&shop, Some(vec![Check::Wordpress]), false).await?;
        upkeep(&app, &shop).await;
        set_up(&app, &shop).await?;
        assert_eq!(shop.sent("protection.apply").len(), before, "{mode}");
        assert_eq!(prop(&app, &shop).await["held"], true);
        assert_eq!(agent_reads(&app, &shop).await?["held"], true);
        let all = app.get("/sites/protection").acting_as(&shop.owner).await;
        assert_eq!(all.assert_inertia().page().props["held"], 1);

        // The settings as they are, and then the server has them.
        put(&app, &shop, json!({})).await.assert_redirect();
        // Until it answers, nobody knows what it has.
        assert_eq!(prop(&app, &shop).await["off_waits"] == true, mode == "off");
        set_up(&app, &shop).await?;
        assert!(shop.sent("protection.apply").len() > before, "{mode}");
        assert_eq!(last(&shop).is_active(), mode == "on");
        assert!(prop(&app, &shop).await["held"].is_null());
        let after = shop.sent("protection.apply").len();
        counted(&shop, &[]);
        upkeep(&app, &shop).await;
        assert_eq!(shop.sent("protection.apply").len(), after, "{mode}");
    }
    Ok(())
}
