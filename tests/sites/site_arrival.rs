//! How visitors arrive at a site: straight, through Cloudflare, or through proxies of the team's own.

use crate::site_changes::{ELSEWHERE, NEW, OLD, Shop, shop_with_agent};
use std::net::IpAddr;
use std::time::Duration;

use app::actions::site_arrival::{self, Behind, BehindOf};
use app::actions::site_domains::{DomainCheck, Seen};
use app::actions::{agent_updates, cloudflare};
use app::jobs::SetUpSite;
use app::models::{
    AccessToken, AuditLog, CloudflareList, Deployment, DeploymentStatus, DomainChangeState, Release, Server,
    SetupStatus, Site, SiteStatus, TokenScope,
};
use app::services::public_http;
use app::services::remote::Remote;
use laravel::cache;
use laravel::db::Json;
use laravel::http::client;
use laravel::model::update;
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::Value;
use sokmo_engine::arrival::CLOUDFLARE_URL;
use sokmo_engine::{Arrival, CloudflareNetworks, FakeHealth, FakeResponse};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// One of Cloudflare's own addresses.
const CLOUDFLARE: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(104, 16, 0, 9));

async fn shop(app: &Application, answers: Vec<FakeHealth>) -> laravel::Result<Shop> {
    let mut shop = Box::pin(shop_with_agent(app, answers, "0.16.0")).await?;
    let server = &mut shop.server;
    update!(server {
        agent_version: Some("0.16.0")
    })
    .await?;
    Ok(shop)
}

async fn save(app: &Application, shop: &Shop, how: &str, proxies: &[&str]) -> TestResponse {
    app.put(shop.path("/arrival"))
        .acting_as(&shop.owner)
        .json(json!({ "how": how, "proxies": proxies }))
        .await
}

async fn page(app: &Application, shop: &Shop) -> laravel::Result<Value> {
    let page = app.get(shop.path("/settings")).acting_as(&shop.owner).await;
    Ok(page.assert_ok().assert_inertia().page().props["arrival"].clone())
}

async fn set_up(app: &Application, shop: &Shop) -> laravel::Result<Site> {
    let site = shop.fresh().await?;
    Box::pin(app.job(SetUpSite { site_id: site.id }).into_future())
        .await
        .assert_succeeded();
    shop.fresh().await
}

fn networks(of: &[&str]) -> Arrival {
    Arrival::Proxies(of.iter().map(|network| network.parse().unwrap()).collect())
}

#[laravel::test]
async fn the_setting_reaches_the_server_and_goes_back(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let shop = shop(&app, vec![FakeHealth::Status(200); 9]).await?;
    let first = page(&app, &shop).await?;
    assert_eq!(
        first,
        json!({
            "how": "direct", "proxies": [], "suggested": null, "mixed": false, "blocked": null,
            "domains": [{ "name": OLD, "main": true, "behind": null }],
        })
    );

    save(&app, &shop, "cloudflare", &[]).await.assert_redirect();
    queue.assert_pushed_times::<SetUpSite>(1);
    let site = shop.fresh().await?;
    assert_eq!(site.arrival.0, Arrival::Cloudflare);
    assert!(site.setup_waiting_at.is_some());
    let site = set_up(&app, &shop).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    assert!(shop.sent("site.apply")[0].contains(r#""arrival":"cloudflare""#));

    let rows = ["203.0.113.9", " 203.0.113.70/24", "", "2001:DB8::/32", "203.0.113.0/24"];
    save(&app, &shop, "proxies", &rows).await.assert_redirect();
    let site = set_up(&app, &shop).await?;
    assert_eq!(
        site.arrival.0,
        networks(&["203.0.113.9/32", "203.0.113.0/24", "2001:db8::/32"])
    );
    assert!(shop.sent("site.apply")[1].contains(r#""arrival":{"proxies":["203.0.113.9/32","#));
    assert_eq!(
        page(&app, &shop).await?["proxies"],
        json!([
            { "network": "203.0.113.9", "private": false },
            { "network": "203.0.113.0/24", "private": false },
            { "network": "2001:db8::/32", "private": false },
        ])
    );

    // The rows say nothing for another choice.
    save(&app, &shop, "direct", &["0.0.0.0/0"]).await.assert_redirect();
    assert_eq!(shop.server.required_agent().await?, (0, 16, 0), "it has to hear it");
    set_up(&app, &shop).await?;
    assert!(shop.server.required_agent().await? < (0, 16, 0));
    // Without a word the server would keep what it has.
    assert!(shop.sent("site.apply")[2].contains(r#""arrival":"direct""#));
    assert_eq!(page(&app, &shop).await?["proxies"], json!([]));

    let log = AuditLog::query().filter(AuditLog::action.eq("site.arrival"));
    let told: Vec<_> = log.order_by(AuditLog::id).get().await?;
    let told: Vec<_> = told.iter().map(|entry| entry.meta.clone().unwrap()).collect();
    assert_eq!(told[0], json!({ "from": "straight", "to": "through Cloudflare" }));
    assert_eq!(
        told[1]["proxies"],
        json!(["203.0.113.9", "203.0.113.0/24", "2001:db8::/32"])
    );
    assert_eq!(told[2]["to"], "straight");

    // Nothing changed, so nothing is sent.
    let pushed = queue.pushed::<SetUpSite>().len();
    save(&app, &shop, "direct", &[]).await.assert_redirect();
    assert_eq!(queue.pushed::<SetUpSite>().len(), pushed);
    Ok(())
}

#[laravel::test]
async fn a_wrong_proxy_is_refused_in_its_own_row(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let shop = shop(&app, vec![]).await?;
    save(
        &app,
        &shop,
        "proxies",
        &[
            "203.0.113.9",
            "0.0.0.0/0",
            "abc",
            "4.0.0.0/6",
            "2000::/15",
            "127.0.0.1",
            "169.254.0.0/16",
            "::ffff:203.0.113.7",
            "::/0",
        ],
    )
    .await
    .assert_invalid_messages(&[
        (
            "proxies.1",
            "This is the whole internet. Anybody could make up an address.",
        ),
        (
            "proxies.2",
            "\"abc\" is not an address or a network. Write it like 203.0.113.7 or 203.0.113.0/24.",
        ),
        (
            "proxies.3",
            "4.0.0.0/6 is too large. A stranger inside it could say to be anyone. Use /8 or a smaller network.",
        ),
        (
            "proxies.4",
            "2000::/15 is too large. A stranger inside it could say to be anyone. Use /16 or a smaller network.",
        ),
        (
            "proxies.5",
            "127.0.0.1/32 is this server itself. Every site on it could then say who the visitor is.",
        ),
        ("proxies.6", "169.254.0.0/16 is no network that a proxy can come from."),
        (
            "proxies.7",
            "::ffff:203.0.113.7 is an IPv4 address inside IPv6. Write it as IPv4, like 203.0.113.7.",
        ),
        (
            "proxies.8",
            "This is the whole internet. Anybody could make up an address.",
        ),
    ]);
    save(&app, &shop, "proxies", &["", " "])
        .await
        .assert_invalid_messages(&[("proxies", "Add the address of your proxy.")]);
    let many: Vec<String> = (0..51).map(|n| format!("203.0.113.{n}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    save(&app, &shop, "proxies", &many)
        .await
        .assert_invalid_messages(&[("proxies", "A site can have at most 50 networks of proxies.")]);
    save(&app, &shop, "anything", &[]).await.assert_invalid(&["how"]);
    assert_eq!(shop.fresh().await?.arrival.0, Arrival::Direct);
    queue.assert_nothing_pushed();

    save(&app, &shop, "proxies", &many[..50]).await.assert_redirect();
    Ok(())
}

#[laravel::test]
async fn a_private_network_is_taken_and_said(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app, vec![]).await?;
    let page = app
        .put(shop.path("/arrival"))
        .acting_as(&shop.owner)
        .json(json!({ "how": "proxies", "proxies": ["10.20.0.0/16"] }))
        .follow_redirects()
        .await;
    let page = page.assert_ok().assert_inertia();
    page.flash(
        "started",
        "Saved. Updating shop.example.com on its server. This page shows when it is done. 10.20.0.0/16 is a private \
         network: everything in it may say who a visitor is.",
    );
    assert_eq!(
        page.page().props["arrival"]["proxies"],
        json!([{ "network": "10.20.0.0/16", "private": true }])
    );
    Ok(())
}

#[laravel::test]
async fn an_older_agent_and_a_busy_site_are_refused(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mut shop = shop(&app, vec![]).await?;
    let newer = "This needs sokmo-agent 0.16.0 or newer. The server installs it by itself within a day.";
    for (user, version, words) in [
        ("sokmo", Some("0.15.0"), newer),
        (
            "sokmo",
            None,
            "Sokmo is still getting to know this server. Try again in a few minutes.",
        ),
        ("root", None, "Switch this server to the Sokmo agent first."),
    ] {
        let server = &mut shop.server;
        update!(server {
            ssh_user: user,
            agent_version: version.map(str::to_owned),
        })
        .await?;
        save(&app, &shop, "cloudflare", &[])
            .await
            .assert_invalid_messages(&[("how", words)]);
        assert_eq!(page(&app, &shop).await?["blocked"], words);
    }
    // Back to straight works on a server that never had it.
    let site = &mut shop.site;
    update!(site {
        arrival: Json(Arrival::Cloudflare)
    })
    .await?;
    save(&app, &shop, "direct", &[]).await.assert_redirect();
    queue.assert_pushed_times::<SetUpSite>(1);

    let site = &mut shop.site;
    site.refresh().await?;
    update!(site {
        arrival: Json(Arrival::Cloudflare),
        setup_waiting_at: None::<laravel::time::Timestamp>,
    })
    .await?;
    let server = &mut shop.server;
    update!(server {
        ssh_user: "sokmo",
        agent_version: Some("0.15.0"),
    })
    .await?;
    save(&app, &shop, "direct", &[]).await.assert_redirect();
    let needed = shop.server.required_agent().await?;
    assert_eq!(needed, (0, 16, 0), "so Sokmo updates it");

    let server = &mut shop.server;
    update!(server {
        agent_version: Some("0.16.0")
    })
    .await?;
    let release = Release::query().first_or_fail().await?;
    let deployment = Deployment::factory()
        .recycle(&shop.team)
        .recycle(&shop.site)
        .recycle(&release);
    let mut deployment = deployment.create().await?;
    update!(deployment {
        status: DeploymentStatus::Running
    })
    .await?;
    save(&app, &shop, "cloudflare", &[]).await.assert_invalid_messages(&[(
        "how",
        "Wait for the deploy, setup or environment update of this site to finish.",
    )]);
    Ok(())
}

/// The server went back to an older agent after somebody chose Cloudflare.
#[laravel::test]
async fn an_older_agent_never_gets_the_new_field(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = Box::pin(shop_with_agent(&app, vec![], "0.15.0")).await?;
    shop.runner.on_key("agent.update", FakeResponse::exit(1));
    let site = &mut shop.site;
    update!(site {
        arrival: Json(Arrival::Cloudflare)
    })
    .await?;
    let site = set_up(&app, &shop).await?;
    assert_eq!(site.setup_status, SetupStatus::Failed);
    let why = site.setup_error.unwrap_or_default();
    assert!(
        why.contains("Sites behind a proxy need sokmo-agent 0.16.0 or later"),
        "{why}"
    );
    assert!(shop.sent("site.apply").is_empty());

    let site = &mut shop.site;
    site.refresh().await?;
    update!(site {
        arrival: Json(Arrival::Direct)
    })
    .await?;
    let site = set_up(&app, &shop).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    assert!(!shop.sent("site.apply")[0].contains("arrival"));
    Ok(())
}

/// The older agent leaves alone what it does not know, and the next one would go on with Cloudflare.
#[laravel::test]
async fn a_server_that_went_back_hears_later_that_a_site_is_straight(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = Box::pin(shop_with_agent(&app, vec![], "0.15.0")).await?;
    shop.runner.on_key("agent.update", FakeResponse::exit(1));
    let server = &mut shop.server;
    update!(server {
        agent_version: Some("0.16.0")
    })
    .await?;
    let site = &mut shop.site;
    update!(site {
        arrival: Json(Arrival::Cloudflare)
    })
    .await?;
    save(&app, &shop, "direct", &[]).await.assert_redirect();
    let server = &mut shop.server;
    update!(server {
        agent_version: Some("0.15.0")
    })
    .await?;
    let site = set_up(&app, &shop).await?;
    assert_eq!(site.setup_status, SetupStatus::Failed);
    let why = site.setup_error.unwrap_or_default();
    assert!(why.contains("sokmo-agent 0.16.0 or later"), "{why}");
    assert!(shop.sent("site.apply").is_empty());
    assert_eq!(shop.server.required_agent().await?, (0, 16, 0));
    Ok(())
}

/// The setting is saved, and the server did not take it.
#[laravel::test]
async fn the_same_choice_after_a_failed_setup_tries_again(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mut shop = behind_cloudflare(&app).await?;
    let site = &mut shop.site;
    update!(site {
        setup_status: SetupStatus::Failed,
        setup_error: Some("The web server refused it."),
    })
    .await?;
    let again = async || {
        app.put(shop.path("/arrival"))
            .acting_as(&shop.owner)
            .json(json!({ "how": "cloudflare", "proxies": [] }))
            .follow_redirects()
            .await
            .assert_ok()
            .assert_inertia()
    };
    again().await.flash(
        "started",
        "Saved. Updating shop.example.com on its server. This page shows when it is done.",
    );
    queue.assert_pushed_times::<SetUpSite>(1);
    assert!(shop.fresh().await?.setup_waiting_at.is_some());
    let chosen = AuditLog::query().filter(AuditLog::action.eq("site.arrival"));
    assert!(!chosen.exists().await?, "nobody chose anything new");

    // One is on its way.
    again().await.flash("success", "Saved. The setup of the site uses it.");
    queue.assert_pushed_times::<SetUpSite>(1);

    set_up(&app, &shop).await?;
    again().await.flash("success", "Visitors arrive this way already.");
    Ok(())
}

/// Two people look at the settings, and the DNS answers only the second one.
#[laravel::test]
async fn a_look_without_an_answer_changes_nothing(app: Application) -> laravel::Result<()> {
    let mut shop = shop(&app, vec![]).await?;
    let before = shop.fresh().await?;
    let site = &mut shop.site;
    update!(site {
        behind: Json(BehindOf::from([(OLD.to_owned(), Behind::Cloudflare)]))
    })
    .await?;
    let look = |name: &str, state, behind| DomainCheck {
        name: name.to_owned(),
        state,
        behind,
        hidden: false,
        addresses: vec![],
        record_type: "A",
        value: ELSEWHERE,
        records: vec![],
        wrong: vec![],
        advice: None,
        certificate: None,
    };
    let mut seen = [look(OLD, Seen::Unknown, None)];
    site_arrival::remember(&before, &mut seen).await?;
    assert_eq!(seen[0].behind, Some(Behind::Cloudflare));
    assert_eq!(shop.fresh().await?.behind.0, shop.site.behind.0);

    // Beside a name that did answer, too.
    shop.with_names(&[NEW], &[]).await?;
    let mut seen = [
        look(OLD, Seen::Unknown, None),
        look(NEW, Seen::Proxied, Some(Behind::Other)),
    ];
    site_arrival::remember(&before, &mut seen).await?;
    assert_eq!(seen[0].behind, Some(Behind::Cloudflare));
    let expected = BehindOf::from([(OLD.to_owned(), Behind::Cloudflare), (NEW.to_owned(), Behind::Other)]);
    assert_eq!(shop.fresh().await?.behind.0, expected);
    Ok(())
}

#[laravel::test]
async fn the_check_of_the_domains_knows_cloudflare(app: Application) -> laravel::Result<()> {
    let mut shop = shop(&app, vec![FakeHealth::Status(200), FakeHealth::Status(522)]).await?;
    shop.with_names(&["new.example.org", "wrong.example.org"], &["old.example.org"])
        .await?;
    for name in [OLD, "new.example.org", "wrong.example.org", "old.example.org"] {
        shop.dns.says(name, Some(vec![CLOUDFLARE]));
    }
    let _http = client::fake().with(
        "old.example.org/*",
        client::response()
            .status(301)
            .header("location", "https://shop.example.com/"),
    );
    let look = async || {
        let answer = app.get(shop.path("/domains")).acting_as(&shop.owner).await;
        answer.assert_ok().json()
    };
    let one = async |name: &str| {
        let answer = app
            .get(shop.path(&format!("/domains?name={name}")))
            .acting_as(&shop.owner)
            .await;
        answer.assert_ok().json()[0].clone()
    };
    // The answers of the health check come in this order.
    let good = one("new.example.org").await;
    assert_eq!(
        (&good["state"], &good["behind"]),
        (&json!("proxied"), &json!("cloudflare"))
    );
    let bad = one("wrong.example.org").await;
    assert_eq!(
        (&bad["state"], &bad["behind"]),
        (&json!("elsewhere"), &json!("cloudflare"))
    );
    assert_eq!(bad["wrong"], json!([]), "Cloudflare's own records are right");
    assert_eq!(
        bad["advice"],
        format!(
            "It goes through Cloudflare, which hides the server behind it. Let its record there lead to {}.",
            shop.server.ip_address
        )
    );

    let main = one(OLD).await;
    assert_eq!(
        (&main["state"], &main["behind"]),
        (&json!("proxied"), &json!("cloudflare"))
    );
    let sent = one("old.example.org").await;
    assert_eq!(
        (&sent["state"], &sent["behind"]),
        (&json!("proxied"), &json!("cloudflare"))
    );

    let now = page(&app, &shop).await?;
    assert_eq!(
        (&now["suggested"], &now["mixed"]),
        (&json!("cloudflare"), &json!(false))
    );
    assert_eq!(
        now["domains"][0],
        json!({ "name": OLD, "main": true, "behind": "cloudflare" })
    );

    // The DNS does not answer: what was known stays, in the answer too.
    shop.dns.says(OLD, None);
    let silent = one(OLD).await;
    assert_eq!(
        (&silent["state"], &silent["behind"]),
        (&json!("unknown"), &json!("cloudflare"))
    );

    // One domain straight, one behind another proxy.
    shop.dns.says("new.example.org", Some(vec![shop.server.ip_address]));
    shop.dns.says(OLD, Some(vec![ELSEWHERE]));
    look().await;
    let site = shop.fresh().await?;
    let expected = BehindOf::from([
        (OLD.to_owned(), Behind::Other),
        ("old.example.org".to_owned(), Behind::Cloudflare),
        ("wrong.example.org".to_owned(), Behind::Cloudflare),
    ]);
    assert_eq!(site.behind.0, expected);
    let now = page(&app, &shop).await?;
    assert_eq!(
        (&now["suggested"], &now["mixed"]),
        (&json!("proxies"), &json!(true)),
        "the main domain decides"
    );
    Ok(())
}

/// What a server says to one request: a status, and where it sends the visitor.
fn says(status: u16, to: &str) -> client::FakeHandler {
    let answer = client::response().status(status);
    let answer = if to.is_empty() {
        answer
    } else {
        answer.header("location", to)
    };
    answer.into()
}

/// With the mode "Flexible", Cloudflare asks over HTTP, and the server sends everybody to HTTPS each time.
#[laravel::test]
async fn a_domain_goes_in_circles_only_when_the_answers_of_the_server_show_it(app: Application) -> laravel::Result<()> {
    const SELF: &str = "https://new.example.org/up";
    let mut shop = shop(&app, vec![FakeHealth::Status(301)]).await?;
    shop.with_names(&["new.example.org"], &[]).await?;
    shop.dns.says("new.example.org", Some(vec![CLOUDFLARE]));

    // Through Cloudflare, port 80 of the server, and the server over HTTPS.
    let cases = [
        ("Nginx", says(301, SELF), says(301, SELF), says(200, ""), "circles"),
        ("Caddy", says(308, SELF), says(308, SELF), says(200, ""), "circles"),
        (
            "a broken app",
            says(301, SELF),
            says(301, SELF),
            says(502, ""),
            "circles",
        ),
        (
            "the app itself",
            says(301, SELF),
            says(301, SELF),
            says(301, SELF),
            "elsewhere",
        ),
        (
            "the app, in short",
            says(301, "/up"),
            says(301, SELF),
            says(301, "/up"),
            "elsewhere",
        ),
        // From outside this looks the same as "Flexible", so the text names a rule too.
        (
            "a rule at Cloudflare like the server's",
            says(301, SELF),
            says(301, SELF),
            says(200, ""),
            "circles",
        ),
        (
            "no redirect, only its address",
            says(200, SELF),
            says(200, SELF),
            says(200, ""),
            "elsewhere",
        ),
        (
            "a rule at Cloudflare",
            says(302, SELF),
            says(301, SELF),
            says(200, ""),
            "elsewhere",
        ),
        (
            "another page",
            says(301, "https://new.example.org/login"),
            says(301, SELF),
            says(200, ""),
            "elsewhere",
        ),
        (
            "no redirect here",
            says(301, SELF),
            says(200, ""),
            says(200, ""),
            "elsewhere",
        ),
        (
            "no certificate",
            says(301, SELF),
            says(301, SELF),
            client::failed_connection(),
            "elsewhere",
        ),
    ];
    for (case, around, plain, secure, state) in cases {
        let _http = client::fake()
            .prevent_stray_requests()
            .with("http://new.example.org/up", plain)
            .with(SELF, client::sequence().push(around).push(secure));
        let seen = app
            .get(shop.path("/domains?name=new.example.org"))
            .acting_as(&shop.owner)
            .await;
        let seen = seen.assert_ok().json()[0].clone();
        assert_eq!(
            (&seen["state"], &seen["behind"], &seen["hidden"]),
            (&json!(state), &json!("cloudflare"), &json!(false)),
            "{case}"
        );
        assert_eq!(seen["advice"].is_null(), state == "circles", "{case}");
        assert_eq!(seen["wrong"], json!([]), "Cloudflare's own records are right: {case}");
    }
    Ok(())
}

/// The server of this shop is too old to say that it has no certificate. The errors of Cloudflare say it as well.
#[laravel::test]
async fn cloudflare_says_that_the_server_has_no_certificate(app: Application) -> laravel::Result<()> {
    const SELF: &str = "https://new.example.org/up";
    let mut shop = shop(&app, vec![FakeHealth::Status(525)]).await?;
    shop.with_names(&["new.example.org"], &[]).await?;
    shop.dns.says("new.example.org", Some(vec![CLOUDFLARE]));
    for (status, state) in [(525, "certificate"), (526, "certificate"), (522, "elsewhere")] {
        let _http = client::fake().prevent_stray_requests().with(SELF, says(status, ""));
        let seen = app
            .get(shop.path("/domains?name=new.example.org"))
            .acting_as(&shop.owner)
            .await;
        let seen = seen.assert_ok().json()[0].clone();
        assert_eq!(
            (&seen["state"], &seen["wrong"]),
            (&json!(state), &json!([])),
            "{status}"
        );
        assert_eq!(seen["advice"].is_null(), state == "certificate", "{status}");
        let main = shop.make_main(&app, "new.example.org", "serve", false).await;
        if state == "certificate" {
            main.assert_invalid_messages(&[(
                "domain",
                "new.example.org has no certificate that counts. Set the record at Cloudflare to \"DNS only\", and the \
                 server gets a certificate, usually within minutes. After that, turn the proxy on again with the \
                 encryption mode \"Full (strict)\".",
            )]);
        }
    }
    Ok(())
}

#[laravel::test]
async fn the_main_domain_and_one_that_redirects_go_in_circles_too(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mut shop = shop(&app, vec![FakeHealth::Status(200)]).await?;
    shop.with_names(&[], &["old.example.org"]).await?;
    let site = &mut shop.site;
    update!(site {
        status: SiteStatus::Down
    })
    .await?;
    let main = format!("https://{OLD}/up");
    let _http = client::fake()
        .prevent_stray_requests()
        .with(&format!("http://{OLD}/up"), says(301, &main))
        .with(&main, client::sequence().push(says(301, &main)).push(says(200, "")))
        .with("http://old.example.org/", says(301, "https://old.example.org/"))
        .with(
            "https://old.example.org/",
            client::sequence()
                // One look asks twice around Cloudflare: does it redirect to the main domain, and does it go in circles?
                .push(says(301, "https://old.example.org/"))
                .push(says(301, "https://old.example.org/"))
                .push(says(301, &format!("https://{OLD}/")))
                .push(says(301, "https://old.example.org/"))
                .push(says(301, "https://old.example.org/"))
                .push(says(301, &format!("https://{OLD}/"))),
        );
    for name in [OLD, "old.example.org"] {
        shop.dns.says(name, Some(vec![CLOUDFLARE]));
        let seen = app
            .get(shop.path(&format!("/domains?name={name}")))
            .acting_as(&shop.owner)
            .await;
        assert_eq!(seen.assert_ok().json()[0]["state"], json!("circles"), "{name}");
    }

    shop.make_main(&app, "old.example.org", "serve", false)
        .await
        .assert_invalid_messages(&[(
            "domain",
            "Visitors of old.example.org see \"too many redirects\". The likely cause is one setting at Cloudflare. Set the \
             encryption mode there to \"Full (strict)\". If it is set already, look for a redirect rule there.",
        )]);
    queue.assert_nothing_pushed();
    Ok(())
}

/// The second lookup of a name can say something else than the first one.
#[laravel::test]
async fn circles_are_looked_for_at_the_addresses_that_are_cloudflares(app: Application) -> laravel::Result<()> {
    const SELF: &str = "https://new.example.org/up";
    let mut shop = shop(&app, vec![FakeHealth::Status(301)]).await?;
    shop.with_names(&["new.example.org"], &[]).await?;
    shop.dns.says("new.example.org", Some(vec![CLOUDFLARE]));
    app.swap(public_http::Resolver::fake(vec!["127.0.0.1".parse().unwrap()]));
    let _http = client::fake()
        .with("http://new.example.org/up", says(301, SELF))
        .with(SELF, client::sequence().push(says(301, SELF)).push(says(200, "")));
    let seen = app
        .get(shop.path("/domains?name=new.example.org"))
        .acting_as(&shop.owner)
        .await;
    assert_eq!(seen.assert_ok().json()[0]["state"], json!("circles"));
    Ok(())
}

/// An address in an answer sends nobody anywhere without the status of a redirect.
#[laravel::test]
async fn only_a_real_redirect_shows_that_a_domain_leads_here(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mut shop = shop(&app, vec![FakeHealth::Status(200)]).await?;
    shop.with_names(&[], &["old.example.org"]).await?;
    shop.dns.says("old.example.org", Some(vec![ELSEWHERE]));
    let main = format!("https://{OLD}/");
    let short = format!("//{OLD}/");
    for (status, to, state) in [
        (200, &short, "elsewhere"),
        (200, &main, "elsewhere"),
        (201, &main, "elsewhere"),
        (300, &main, "elsewhere"),
        (404, &main, "elsewhere"),
        (301, &main, "proxied"),
        (302, &main, "proxied"),
        (303, &main, "proxied"),
        (307, &main, "proxied"),
        (308, &short, "proxied"),
    ] {
        let _http = client::fake().with("https://old.example.org/", says(status, to));
        let seen = app
            .get(shop.path("/domains?name=old.example.org"))
            .acting_as(&shop.owner)
            .await;
        assert_eq!(seen.assert_ok().json()[0]["state"], json!(state), "{status} {to}");
        if state == "elsewhere" {
            shop.make_main(&app, "old.example.org", "serve", false)
                .await
                .assert_invalid(&["domain"]);
        }
    }
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test]
async fn nobody_looks_for_circles_at_a_domain_that_is_not_behind_cloudflare(app: Application) -> laravel::Result<()> {
    let mut shop = shop(&app, vec![FakeHealth::Status(301)]).await?;
    shop.with_names(&["new.example.org"], &[]).await?;
    let http = client::fake().with("*", says(301, "https://new.example.org/up"));
    for (address, state) in [(shop.server.ip_address, "live"), (ELSEWHERE, "elsewhere")] {
        shop.dns.says("new.example.org", Some(vec![address]));
        let seen = app
            .get(shop.path("/domains?name=new.example.org"))
            .acting_as(&shop.owner)
            .await;
        assert_eq!(seen.assert_ok().json()[0]["state"], json!(state));
    }
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn a_domain_through_cloudflare_shows_first_that_it_leads_here(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    // An old server answers behind Cloudflare: healthy, and then as an app that does not trust the name.
    let answers = [200, 200, 400, 200].map(FakeHealth::Status).to_vec();
    let mut shop = shop(&app, answers).await?;
    shop.with_names(&[NEW], &["old.example.org"]).await?;
    shop.dns.says(NEW, Some(vec![CLOUDFLARE]));
    let look = app
        .get(shop.path(&format!("/domains?name={NEW}")))
        .acting_as(&shop.owner)
        .await;
    let look = look.assert_ok().json()[0].clone();
    assert_eq!((&look["state"], &look["hidden"]), (&json!("proxied"), &json!(true)));
    let why = format!(
        "Cloudflare hides which server {NEW} leads to. Set its record there to \"DNS only\" until it is the main \
         domain, and turn the proxy on again after that."
    );
    for _ in 0..2 {
        shop.make_main(&app, NEW, "serve", false)
            .await
            .assert_invalid_messages(&[("domain", &why)]);
    }
    queue.assert_nothing_pushed();

    shop.dns.says(NEW, Some(vec![shop.server.ip_address]));
    shop.make_main(&app, NEW, "serve", false).await.assert_redirect();
    Ok(())
}

/// Cloudflare can redirect by itself, and the server behind it is still another one.
#[laravel::test]
async fn a_redirect_through_cloudflare_says_nothing_about_the_server(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mut shop = shop(&app, vec![FakeHealth::Status(200)]).await?;
    shop.with_names(&[], &["old.example.org"]).await?;
    shop.dns.says("old.example.org", Some(vec![CLOUDFLARE]));
    let _http = client::fake().with(
        "old.example.org/*",
        client::response()
            .status(301)
            .header("location", "https://shop.example.com/"),
    );
    shop.make_main(&app, "old.example.org", "serve", false)
        .await
        .assert_invalid_messages(&[("domain", "Cloudflare hides which server old.example.org leads to.")]);
    queue.assert_nothing_pushed();

    // Another proxy counts as before.
    shop.dns.says("old.example.org", Some(vec![ELSEWHERE]));
    shop.make_main(&app, "old.example.org", "serve", false)
        .await
        .assert_redirect();
    Ok(())
}

#[laravel::test]
async fn a_domain_that_went_behind_cloudflare_while_the_change_waited_stays(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app, vec![FakeHealth::Status(200)]).await?;
    shop.with_names(&[NEW], &[]).await?;
    shop.make_main(&app, NEW, "serve", false).await.assert_redirect();
    shop.dns.says(NEW, Some(vec![CLOUDFLARE]));
    let change = shop.run(&app).await?;
    assert_eq!(change.state, DomainChangeState::Failed);
    let why = change.error.unwrap_or_default();
    assert!(why.contains("Set its record there to \"DNS only\""), "{why}");
    assert!(
        shop.runner.keys().is_empty(),
        "nothing went to the server: {:?}",
        shop.runner.keys()
    );
    let site = shop.fresh().await?;
    assert_eq!((site.domain.as_str(), site.setup_status), (OLD, SetupStatus::Ok));
    Ok(())
}

fn list(ipv4: &[&str]) -> Value {
    json!({
        "result": { "ipv4_cidrs": ipv4, "ipv6_cidrs": CloudflareNetworks::default().ipv6, "etag": "x" },
        "success": true, "errors": [], "messages": [],
    })
}

/// The built-in list with one more network.
fn newer() -> Vec<String> {
    let known = CloudflareNetworks::default().ipv4;
    let mut all: Vec<String> = known.iter().map(ToString::to_string).collect();
    all.push("203.0.112.0/22".into());
    all
}

async fn behind_cloudflare(app: &Application) -> laravel::Result<Shop> {
    let mut shop = shop(app, vec![FakeHealth::Status(200); 3]).await?;
    let site = &mut shop.site;
    update!(site {
        arrival: Json(Arrival::Cloudflare)
    })
    .await?;
    Ok(shop)
}

#[laravel::test]
async fn a_newer_list_goes_once_to_each_server_that_needs_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = behind_cloudflare(&app).await?;
    let remote = app.resolve::<dyn Remote>().await;
    let all = newer();
    let all: Vec<&str> = all.iter().map(String::as_str).collect();
    let http = client::fake().with(CLOUDFLARE_URL, client::response().json(list(&all)));

    let before = shop.fresh().await?.updated_at;
    cloudflare::keep_current(&*remote).await?;
    cloudflare::keep_current(&*remote).await?;
    let sent = shop.sent("cloudflare.apply");
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains("203.0.112.0/22"));
    assert_eq!(shop.runner.keys(), ["cloudflare.apply"], "no site is touched");
    assert_eq!(shop.fresh().await?.updated_at, before);
    assert_eq!(http.recorded().len(), 1, "once a day");

    // A server that did not take it is asked again.
    let server = &mut shop.server;
    server.refresh().await?;
    update!(server {
        cloudflare_list: None::<String>
    })
    .await?;
    shop.runner.on_key("cloudflare.apply", FakeResponse::exit(1));
    cloudflare::keep_current(&*remote).await?;
    assert!(Server::find_or_fail(shop.server.id).await?.cloudflare_list.is_none());
    cloudflare::keep_current(&*remote).await?;
    assert_eq!(shop.sent("cloudflare.apply").len(), 3);

    // It had an older list, and nobody knows whether it took the new one.
    let server = &mut shop.server;
    server.refresh().await?;
    update!(server {
        cloudflare_list: Some("older")
    })
    .await?;
    shop.runner.on_key("cloudflare.apply", FakeResponse::exit(1));
    cloudflare::keep_current(&*remote).await?;
    assert!(Server::find_or_fail(shop.server.id).await?.cloudflare_list.is_none());
    // Without a site behind Cloudflare nobody is asked anything.
    let site = &mut shop.site;
    update!(site {
        arrival: Json(Arrival::Direct)
    })
    .await?;
    app.travel(2.days());
    cloudflare::keep_current(&*remote).await?;
    assert_eq!(http.recorded().len(), 1);
    Ok(())
}

#[laravel::test]
async fn a_server_that_lost_its_list_gets_it_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = Box::pin(shop_with_agent(
        &app,
        vec![],
        "0.16.0 protocol 1 configured\ncloudflare_list_lost=true\nsokmo-agent 0.16.0",
    ))
    .await?;
    let server = &mut shop.server;
    update!(server {
        agent_version: Some("0.16.0"),
        cloudflare_list: Some("newest"),
    })
    .await?;
    let connection = app.resolve::<dyn Remote>().await.connect(server).await?;
    agent_updates::keep_current(&connection, server).await?;
    assert!(Server::find_or_fail(shop.server.id).await?.cloudflare_list.is_none());
    Ok(())
}

/// Otherwise an older list could land after a newer one.
#[laravel::test]
async fn a_server_gets_one_list_at_a_time(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = behind_cloudflare(&app).await?;
    let remote = app.resolve::<dyn Remote>().await;
    let mut known = CloudflareList::current().await?;
    let mut networks = CloudflareNetworks::default();
    networks.ipv4.push("203.0.112.0/22".parse().unwrap());
    update!(known {
        networks: Some(Json(networks)),
        checked_at: laravel::now(),
    })
    .await?;
    let connection = remote.connect(&shop.server).await?;
    let site = shop.fresh().await?;
    // Somebody else gives it one now.
    let turn = cache::lock(&format!("server:cloudflare:{}", shop.server.id), 1.minutes())?;
    let other = turn.get(async || {
        tokio::time::sleep(Duration::from_millis(500)).await;
        Ok::<_, laravel::Error>(shop.sent("cloudflare.apply").len())
    });
    let (meanwhile, given) = tokio::join!(other, cloudflare::before_site(&connection, shop.server.id, &site));
    given?;
    assert_eq!(meanwhile?, Some(0));
    assert_eq!(shop.sent("cloudflare.apply").len(), 1);
    let server = Server::find_or_fail(shop.server.id).await?;
    assert!(server.cloudflare_list.is_some());
    Ok(())
}

#[laravel::test]
async fn a_bad_list_changes_nothing(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = behind_cloudflare(&app).await?;
    let remote = app.resolve::<dyn Remote>().await;
    let mut wide = newer();
    wide.push("0.0.0.0/0".into());
    let mut private = newer();
    private.push("10.0.0.0/8".into());
    let short = newer()[..3].to_vec();
    for (answer, problem) in [
        (client::response().json(list(&[])), "no IPv4 networks"),
        (
            client::response().json(list(&short.iter().map(String::as_str).collect::<Vec<_>>())),
            "has 3 IPv4 networks",
        ),
        (
            client::response().json(list(&wide.iter().map(String::as_str).collect::<Vec<_>>())),
            "0.0.0.0/0",
        ),
        (
            client::response().json(list(&private.iter().map(String::as_str).collect::<Vec<_>>())),
            "10.0.0.0/8",
        ),
        (client::response().body("<html>Sign in</html>"), "cannot be read"),
        (client::response().body("x".repeat(70_000)), "too long"),
        (client::response().status(503), "503"),
    ] {
        let _http = client::fake().with(CLOUDFLARE_URL, answer);
        cloudflare::keep_current(&*remote).await?;
        let known = CloudflareList::current().await?;
        assert!(known.networks.is_none() && known.checked_at.is_none(), "{problem}");
        let said = known.problem.clone().unwrap_or_default();
        assert!(said.contains(problem), "{said}");
        assert_eq!(known.list(), CloudflareNetworks::default());
    }
    assert!(shop.runner.keys().is_empty());
    Ok(())
}

#[laravel::test]
async fn a_list_without_an_end_is_not_read_to_the_end(_app: Application) -> laravel::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/ips", listener.local_addr()?);
    let endless = tokio::spawn(async move {
        let (mut visitor, _) = listener.accept().await.unwrap();
        let _ = visitor.read(&mut [0; 1024]).await;
        let _ = visitor.write_all(b"HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n").await;
        while visitor.write_all(&[b'x'; 16 * 1024]).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    let limit = Duration::from_secs(5);
    let answer = tokio::time::timeout(limit, cloudflare::published(&url)).await;
    let error = answer.expect("it stops by itself").unwrap_err();
    assert!(error.to_string().contains("too long"), "{error}");
    tokio::time::timeout(limit, endless).await.unwrap().unwrap();
    Ok(())
}

/// The first site behind Cloudflare on a server finds the newest list there.
#[laravel::test]
async fn the_setup_brings_the_newest_list(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = behind_cloudflare(&app).await?;
    let mut known = CloudflareList::current().await?;
    let mut networks = CloudflareNetworks::default();
    networks.ipv4.push("203.0.112.0/22".parse().unwrap());
    update!(known {
        networks: Some(Json(networks)),
        checked_at: laravel::now(),
    })
    .await?;
    let site = set_up(&app, &shop).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    let keys = shop.runner.keys();
    let at = |key: &str| keys.iter().position(|found| found == key);
    assert!(at("cloudflare.apply").unwrap() < at("site.apply").unwrap(), "{keys:?}");
    set_up(&app, &shop).await?;
    assert_eq!(shop.sent("cloudflare.apply").len(), 1);
    Ok(())
}

#[laravel::test]
async fn an_agent_reads_and_changes_it(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let shop = shop(&app, vec![]).await?;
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
    let status = call(&read.plain_text, "site_status", json!({ "site_id": id })).await;
    assert_eq!(
        status["result"]["structuredContent"]["arrival"],
        json!({ "how": "direct", "proxies": [], "suggested": null }),
        "{status}"
    );
    let wish = json!({ "site_id": id, "how": "proxies", "proxies": ["10.20.0.0/16", "203.0.113.9"] });
    let denied = call(&read.plain_text, "set_arrival", wish.clone()).await;
    assert!(denied["error"].is_object(), "{denied}");
    queue.assert_nothing_pushed();

    let everybody = json!({ "site_id": id, "how": "proxies", "proxies": ["0.0.0.0/0", "abc"] });
    let refused = call(&admin.plain_text, "set_arrival", everybody).await;
    let text = refused["result"]["content"][0]["text"].as_str().unwrap_or_default();
    assert!(
        text.contains("the whole internet") && text.contains("\"abc\" is not"),
        "{refused}"
    );

    let set = call(&admin.plain_text, "set_arrival", wish).await;
    assert_eq!(
        set["result"]["structuredContent"],
        json!({
            "how": "proxies", "proxies": ["10.20.0.0/16", "203.0.113.9"], "suggested": null,
            "note": "10.20.0.0/16 is a private network: everything in it may say who a visitor is.",
        }),
        "{set}"
    );
    queue.assert_pushed_times::<SetUpSite>(1);
    assert_eq!(
        shop.fresh().await?.arrival.0,
        networks(&["10.20.0.0/16", "203.0.113.9/32"])
    );
    // Saved is not there yet.
    let status = call(&read.plain_text, "site_status", json!({ "site_id": id })).await;
    assert_eq!(
        status["result"]["structuredContent"]["setup"],
        json!({ "state": "waiting", "error": null }),
        "{status}"
    );
    Ok(())
}
