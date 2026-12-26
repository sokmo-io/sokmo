//! A status page on its own domain: what answers there, who gets a certificate, and the DNS check.

use crate::support;

use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use app::actions::certificates::OwnServer;
use app::actions::status_domains;
use app::jobs::CheckStatusDomain;
use app::models::{AuditLog, DomainState, Site, StatusPage, StatusPageSite, Team, TeamRole, User};
use app::services::dns::Resolver;
use app::services::public_http;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::{Application, db, queue};
use serde_json::{Value, json};

const PANEL: &str = "panel.example.com";
const DOMAIN: &str = "status.example.com";
const PANEL_IP: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(203, 0, 113, 7));
const OTHER_IP: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(203, 0, 113, 99));

fn on_panel_host() -> Application {
    app::testing::configure()
        .with_env("APP_URL", format!("https://{PANEL}"))
        .create()
}

/// The panel's name leads to `PANEL_IP`, and the page's domain to what a test says. `None` is a DNS
/// server that does not answer.
#[derive(Clone)]
struct FakeDns(Arc<Mutex<Option<Vec<IpAddr>>>>, Arc<AtomicBool>);

impl FakeDns {
    fn install(app: &Application, answer: Option<Vec<IpAddr>>) -> Self {
        let dns = Self(Arc::new(Mutex::new(answer)), Arc::default());
        app.swap_as(Arc::new(dns.clone()) as Arc<dyn Resolver>);
        app.swap(public_http::Resolver::fake(vec![PANEL_IP]));
        dns
    }

    fn answer(&self, answer: Option<Vec<IpAddr>>) {
        *self.0.lock().unwrap() = answer;
    }

    /// The panel's own name gets no answer from now on.
    fn forget_the_panel(&self) {
        self.1.store(true, Ordering::Relaxed);
    }
}

#[async_trait::async_trait]
impl Resolver for FakeDns {
    async fn addresses(&self, domain: &str) -> laravel::Result<Vec<IpAddr>> {
        if domain == PANEL && self.1.load(Ordering::Relaxed) {
            return Err(laravel::Error::msg("the DNS server failed"));
        }
        if domain == PANEL {
            // As a hosts file has it on many servers.
            return Ok(vec![PANEL_IP, "127.0.1.1".parse()?]);
        }
        self.0
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| laravel::Error::msg("the DNS server failed"))
    }
}

async fn page_with(team: &Team, site: &Site, slug: &str, domain: Option<&str>) -> laravel::Result<StatusPage> {
    let page = create!(StatusPage {
        team_id: team.id,
        name: "Acme",
        slug,
        published: true,
        domain,
        domain_set_at: domain.map(|_| laravel::now().timestamp()),
    })
    .await?;
    create!(StatusPageSite {
        status_page_id: page.id,
        site_id: site.id,
        public_name: "Shop",
        position: 0,
    })
    .await?;
    Ok(page)
}

async fn setup(domain: Option<&str>) -> laravel::Result<(User, Team, Site, StatusPage)> {
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let page = page_with(&team, &site, "acme", domain).await?;
    Ok((user, team, site, page))
}

/// As the web server in front passes it on.
async fn at(app: &Application, host: &str, path: &str) -> TestResponse {
    app.get(path)
        .header("host", host)
        .header("x-forwarded-host", host)
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-for", "198.51.100.20")
        .await
}

fn form(site: &Site, domain: Value) -> Value {
    json!({
        "name": "Acme",
        "slug": "acme",
        "sites": [{ "id": site.public_id, "name": "Shop" }],
        "domain": domain,
    })
}

async fn fresh(page: &StatusPage) -> laravel::Result<StatusPage> {
    StatusPage::find_or_fail(page.id).await
}

async fn inspect(page: &StatusPage) -> laravel::Result<StatusPage> {
    CheckStatusDomain { page_id: page.id }.dispatch_sync().await?;
    fresh(page).await
}

#[laravel::test(app = on_panel_host)]
async fn the_domain_gives_the_page_and_nothing_of_the_panel(app: Application) -> laravel::Result<()> {
    let (user, _, _, _) = setup(Some(DOMAIN)).await?;

    let page = at(&app, DOMAIN, "/").await;
    page.assert_ok();
    let html = page.text();
    assert!(
        html.contains("Acme") && html.contains("href=\"/status.json\""),
        "{html}"
    );
    assert!(html.contains("href=\"/history\""));
    assert!(!html.contains("/status/acme"), "the panel's paths do not work here");
    assert!(page.header("content-security-policy").is_some());
    for (path, kind) in [
        ("/history", "text/html"),
        ("/status.json", "application/json"),
        ("/badge.svg", "image/svg+xml"),
        ("/?ago=30", "text/html"),
        ("/.well-known/sokmo-status-page", "text/plain"),
    ] {
        let response = at(&app, DOMAIN, path).await;
        response.assert_ok();
        assert!(response.header("content-type").unwrap().starts_with(kind), "{path}");
        assert!(response.header("set-cookie").is_none(), "{path}");
    }
    assert!(at(&app, DOMAIN, "/history").await.text().contains("href=\"/\""));

    let missing = at(&app, "nobody.example.com", "/").await;
    missing.assert_not_found();
    for path in [
        "/login",
        "/register",
        "/sites",
        "/status-pages",
        "/up",
        "/mcp",
        "/api",
        "/oauth/token",
        "/.well-known/oauth-authorization-server",
        "/.well-known/oauth-protected-resource",
        "/connect/abc",
        "/status/acme",
        "/status/acme.json",
        "/status/acme/history",
        "/acme",
        "/robots.txt",
        "/favicon.ico",
        "/favicon.svg",
        "/build/manifest.json",
        "/build/assets/app.js",
        "/images/../login",
        "/images/abc.png",
        "/internal/certificates?domain=status.example.com",
    ] {
        let response = app
            .get(path)
            .header("host", DOMAIN)
            .header("x-forwarded-host", DOMAIN)
            .acting_as(&user)
            .await;
        response.assert_not_found();
        assert!(response.header("set-cookie").is_none(), "{path}");
        assert_eq!(response.text(), missing.text(), "{path}");
    }
    for path in ["/", "/login", "/mcp", "/webhooks/github", "/oauth/token"] {
        let response = app
            .post(path)
            .header("x-forwarded-host", DOMAIN)
            .json(json!({ "_method": "GET" }))
            .await;
        response.assert_not_found();
        assert!(response.header("set-cookie").is_none(), "{path}");
    }
    Ok(())
}

#[laravel::test(app = on_panel_host)]
async fn only_the_host_of_the_panel_is_the_panel(app: Application) -> laravel::Result<()> {
    setup(Some(DOMAIN)).await?;
    for host in [
        PANEL,
        "PANEL.example.com",
        "panel.example.com:443",
        "panel.example.com.",
    ] {
        at(&app, host, "/login").await.assert_ok();
        at(&app, host, "/up").await.assert_ok();
    }
    for host in [
        "nobody.example.com",
        "www.panel.example.com",
        "203.0.113.7",
        "127.0.0.1:8000",
        "localhost",
        "[::1]:8000",
    ] {
        let response = at(&app, host, "/login").await;
        response.assert_not_found();
        assert!(response.header("set-cookie").is_none(), "{host}");
    }
    // The installer asks this one.
    app.get("/up").header("host", "127.0.0.1:8000").await.assert_ok();
    at(&app, "nobody.example.com", "/up").await.assert_not_found();
    Ok(())
}

#[laravel::test(app = on_panel_host)]
async fn a_certificate_is_only_for_a_published_page_whose_record_is_right(app: Application) -> laravel::Result<()> {
    let (_, _, _, mut page) = setup(Some(DOMAIN)).await?;
    let ask = async |domain: &str| {
        app.get(format!("/internal/certificates?domain={domain}"))
            .header("host", "127.0.0.1:8000")
            .await
            .status()
            .as_u16()
    };
    for state in [
        DomainState::Waiting,
        DomainState::Missing,
        DomainState::Elsewhere,
        DomainState::Proxied,
    ] {
        update!(page { domain_state: state }).await?;
        assert_eq!(ask(DOMAIN).await, 404, "{state:?}");
    }
    update!(page {
        domain_state: DomainState::Ready
    })
    .await?;
    assert_eq!(ask(DOMAIN).await, 200);
    assert_eq!(ask("STATUS.example.com").await, 200);
    for other in [
        "",
        "example.com",
        "www.status.example.com",
        PANEL,
        "%25",
        "status.example.com.",
    ] {
        assert_eq!(ask(other).await, 404, "{other}");
    }
    // The same answer for all names at once, for a web server that cannot ask one by one.
    let all = async || {
        let response = app
            .get("/internal/certificates?all=1")
            .header("host", "127.0.0.1:8000")
            .await;
        response.assert_ok();
        response.text()
    };
    assert_eq!(all().await, DOMAIN);
    update!(page { published: false }).await?;
    assert_eq!(ask(DOMAIN).await, 404);
    assert_eq!(all().await, "");
    update!(page { published: true }).await?;

    // Nobody outside can ask, whatever they write in the headers.
    for host in [PANEL, DOMAIN, "127.0.0.1:8000"] {
        at(&app, host, "/internal/certificates?all=1").await.assert_not_found();
    }
    // Also not in another spelling of the path.
    for path in [
        "/internal/certificates/",
        "//internal/certificates",
        "/internal//certificates",
        "/internal/./certificates",
        "/internal/%63ertificates",
        "/internal%2Fcertificates",
        "/INTERNAL/certificates",
    ] {
        let answer = at(&app, PANEL, &format!("{path}?all=1")).await;
        assert_eq!(answer.status(), 404, "{path}");
    }
    let url = format!("/internal/certificates?domain={DOMAIN}");
    for host in [PANEL, DOMAIN, "127.0.0.1:8000"] {
        at(&app, host, &url).await.assert_not_found();
    }
    app.get(&url)
        .header("host", "127.0.0.1:8000")
        .with_ip([198, 51, 100, 20])
        .await
        .assert_not_found();
    app.get(&url)
        .header("host", "127.0.0.1:8000")
        .header("x-forwarded-for", "127.0.0.1")
        .await
        .assert_not_found();
    app.get(&url).await.assert_not_found();
    Ok(())
}

#[laravel::test(app = on_panel_host)]
async fn the_check_follows_the_record_until_the_page_answers(app: Application) -> laravel::Result<()> {
    let (_, _, _, page) = setup(Some(DOMAIN)).await?;
    let dns = FakeDns::install(&app, Some(vec![]));
    let _http = client::fake()
        .with("https://status.example.com/*", status_domains::proof(DOMAIN))
        .with("http://status.example.com/*", "somebody else");

    let seen = inspect(&page).await?;
    assert_eq!(seen.domain_state, DomainState::Missing);
    assert!(seen.domain_checked_at.is_some() && seen.domain_live_at.is_none());

    dns.answer(Some(vec![OTHER_IP]));
    let seen = inspect(&page).await?;
    assert_eq!(seen.domain_state, DomainState::Elsewhere);
    assert_eq!(seen.domain_addresses.0, [OTHER_IP]);

    // One right address of two sends half of the visitors away.
    dns.answer(Some(vec![PANEL_IP, OTHER_IP]));
    assert_eq!(inspect(&page).await?.domain_state, DomainState::Elsewhere);

    app.get("/status/acme").await.assert_ok();
    dns.answer(Some(vec![PANEL_IP]));
    let seen = inspect(&page).await?;
    assert_eq!(seen.domain_state, DomainState::Ready);
    assert!(seen.domain_live_at.is_some());

    // Visitors move, and what programs use stays.
    app.travel(21.seconds());
    let moved = app.get("/status/acme?ago=30").await;
    moved.assert_status(302);
    assert_eq!(moved.header("location"), Some("https://status.example.com/?ago=30"));
    let moved = app.get("/status/acme/history").await;
    assert_eq!(moved.header("location"), Some("https://status.example.com/history"));
    app.get("/status/acme.json").await.assert_ok();
    app.get("/status/acme/badge.svg").await.assert_ok();
    at(&app, DOMAIN, "/").await.assert_ok();

    // A DNS server that fails says nothing about the record.
    dns.answer(None);
    let seen = inspect(&page).await?;
    assert_eq!(seen.domain_state, DomainState::Ready);
    assert!(seen.domain_live_at.is_some());

    dns.answer(Some(vec![OTHER_IP]));
    let seen = inspect(&page).await?;
    assert_eq!(seen.domain_state, DomainState::Elsewhere);
    assert!(seen.domain_live_at.is_none() && seen.domain_https_since.is_none());
    app.travel(21.seconds());
    app.get("/status/acme").await.assert_ok();
    Ok(())
}

#[laravel::test(app = on_panel_host)]
async fn a_domain_without_dns_gets_no_visitors_for_long(app: Application) -> laravel::Result<()> {
    let (user, _, _, page) = setup(Some(DOMAIN)).await?;
    let dns = FakeDns::install(&app, Some(vec![PANEL_IP]));
    let _http = client::fake().with("https://status.example.com/*", status_domains::proof(DOMAIN));
    assert!(inspect(&page).await?.domain_live_at.is_some());
    let shown = async |unanswered: bool, live: bool| {
        app.get(format!("/status-pages/{}", page.public_id))
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("page.domain.unanswered", unanswered)
            .equals("page.domain.live", live);
    };

    // An outage of an hour or two sends nobody back and forth.
    dns.answer(None);
    for hours in [0, 1, 1] {
        app.travel(hours.hours());
        assert!(inspect(&page).await?.domain_live_at.is_some());
        app.get("/status/acme").await.assert_status(302);
    }

    app.travel(1.hours());
    let seen = inspect(&page).await?;
    assert!(seen.domain_live_at.is_none());
    // Only the DNS of the panel can be the one that fails, so the domain keeps its certificate.
    assert_eq!(seen.domain_state, DomainState::Ready);
    assert_eq!(status_domains::with_certificates().await?, [DOMAIN]);
    app.get("/status/acme").await.assert_ok();
    at(&app, DOMAIN, "/").await.assert_ok();
    shown(true, false).await;

    app.travel(16.minutes());
    let queue = queue::fake();
    status_domains::check_due().await?;
    queue.assert_pushed_times::<CheckStatusDomain>(1);
    drop(queue);
    dns.answer(Some(vec![PANEL_IP]));
    assert!(inspect(&page).await?.domain_live_at.is_some());
    shown(false, true).await;

    // A later outage has its own three hours.
    dns.answer(None);
    app.travel(5.hours());
    assert!(inspect(&page).await?.domain_live_at.is_some());
    Ok(())
}

/// The domain has another name server than the panel, so a visitor still gets there.
#[laravel::test(app = on_panel_host)]
async fn a_domain_stays_live_while_only_the_name_of_the_panel_has_no_dns(app: Application) -> laravel::Result<()> {
    let (_, _, _, page) = setup(Some(DOMAIN)).await?;
    let dns = FakeDns::install(&app, Some(vec![PANEL_IP]));
    let _http = client::fake().with("https://status.example.com/*", status_domains::proof(DOMAIN));
    assert!(inspect(&page).await?.domain_live_at.is_some());
    dns.forget_the_panel();
    for _ in 0..3 {
        app.travel(4.hours());
        let seen = inspect(&page).await?;
        assert!(seen.domain_live_at.is_some());
        assert_eq!(
            (seen.domain_state, seen.domain_unanswered_at),
            (DomainState::Ready, None)
        );
        app.get("/status/acme").await.assert_status(302);
    }
    Ok(())
}

#[laravel::test(app = on_panel_host)]
async fn a_proxy_and_a_missing_certificate_are_told_apart(app: Application) -> laravel::Result<()> {
    let (_, _, _, mut page) = setup(Some(DOMAIN)).await?;
    let dns = FakeDns::install(&app, Some(vec![OTHER_IP]));
    let _http = client::fake()
        .with("https://status.example.com/*", "not this panel")
        .with("http://status.example.com/*", status_domains::proof(DOMAIN));

    assert_eq!(inspect(&page).await?.domain_state, DomainState::Proxied);

    dns.answer(Some(vec![PANEL_IP]));
    let seen = inspect(&page).await?;
    assert_eq!(seen.domain_state, DomainState::Ready);
    assert!(seen.domain_https_since.is_some() && seen.domain_live_at.is_none());
    app.get("/status/acme").await.assert_ok();

    // Nobody can open a draft, so there is nothing to visit yet.
    update!(page { published: false }).await?;
    let seen = inspect(&page).await?;
    assert_eq!(seen.domain_state, DomainState::Ready);
    assert!(seen.domain_https_since.is_none());
    Ok(())
}

/// The panel's own server has no agent. With Nginx a file there says why.
#[laravel::test(app = on_panel_host)]
async fn a_page_says_why_its_domain_has_no_certificate(app: Application) -> laravel::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    let (user, _, _, mut page) = setup(Some(DOMAIN)).await?;
    FakeDns::install(&app, Some(vec![PANEL_IP]));
    let folder = tempfile::tempdir()?;
    let owner = std::fs::metadata(folder.path())?.uid();
    app.swap(OwnServer::fake(folder.path().into(), owner));
    let now = laravel::now().timestamp();
    update!(page {
        domain_state: DomainState::Ready,
        domain_https_since: now
    })
    .await?;
    let path = format!("/status-pages/{}", page.public_id);
    let reason = async || {
        let shown = app.get(&path).acting_as(&user).await.assert_inertia();
        shown.page().props["page"]["domain"]["certificate"].clone()
    };
    assert_eq!(reason().await, Value::Null, "there is no file, as with Caddy");

    let file = folder.path().join(DOMAIN);
    let text = "here=yes\nnext=1766700900\ntried=1766700000\nby=https://acme-v02.api.letsencrypt.org/directory\n\
                type=connection\nsaid=203.0.113.99: Fetching http://status.example.com/x: Connection refused\n";
    std::fs::write(&file, text)?;
    std::fs::set_permissions(&file, PermissionsExt::from_mode(0o644))?;
    let known = reason().await;
    assert_eq!(
        known["text"],
        "Let's Encrypt reached 203.0.113.99 at the last try, and that is not this server. The DNS of status.example.com \
         does not name it now. It can take some hours until everybody sees the change."
    );
    let old: std::net::IpAddr = "203.0.113.99".parse().unwrap();
    let addresses = page.domain_addresses.0.clone();
    update!(page {
        domain_addresses: vec![old]
    })
    .await?;
    assert_eq!(
        reason().await["text"],
        "Let's Encrypt reached 203.0.113.99 at the last try, and that is not this server. Remove this address from the \
         DNS of status.example.com. It can take some hours until everybody sees the change."
    );
    update!(page {
        domain_addresses: addresses
    })
    .await?;
    assert_eq!(known["next"], "2025-12-25T22:15:00Z");
    let form = app.get(format!("{path}/edit")).acting_as(&user).await.assert_inertia();
    assert_eq!(form.page().props["domain_status"]["certificate"], known);

    // Only a small plain file that nobody else could write counts.
    std::fs::set_permissions(&file, PermissionsExt::from_mode(0o666))?;
    assert_eq!(reason().await, Value::Null);
    std::fs::set_permissions(&file, PermissionsExt::from_mode(0o644))?;
    std::fs::write(&file, format!("{text}{}", "x".repeat(5_000)))?;
    assert_eq!(reason().await, Value::Null);
    std::fs::write(folder.path().join("elsewhere"), text)?;
    std::fs::remove_file(&file)?;
    symlink(folder.path().join("elsewhere"), &file)?;
    assert_eq!(reason().await, Value::Null);
    std::fs::remove_file(&file)?;
    std::fs::write(&file, text)?;
    assert_eq!(reason().await, known);
    app.swap(OwnServer::fake(folder.path().into(), owner + 1));
    assert_eq!(reason().await, Value::Null);
    app.swap(OwnServer::fake(folder.path().into(), owner));

    // Once visitors reach it, an old file says nothing.
    update!(page { domain_live_at: now }).await?;
    assert_eq!(reason().await, Value::Null);
    Ok(())
}

/// Its own address is no other server while the DNS does not say which one it has.
#[laravel::test(app = on_panel_host)]
async fn a_panel_that_does_not_know_its_address_blames_no_other_server(app: Application) -> laravel::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let (user, _, _, mut page) = setup(Some(DOMAIN)).await?;
    let dns = FakeDns::install(&app, Some(vec![PANEL_IP]));
    dns.forget_the_panel();
    let now = laravel::now().timestamp();
    update!(page {
        domain_state: DomainState::Ready,
        domain_https_since: now
    })
    .await?;
    let folder = tempfile::tempdir()?;
    let file = folder.path().join(DOMAIN);
    std::fs::write(
        &file,
        "here=yes\ntried=1766700000\ntype=connection\nsaid=203.0.113.7: Fetching http://status.example.com/x: Timeout\n",
    )?;
    std::fs::set_permissions(&file, PermissionsExt::from_mode(0o644))?;
    app.swap(OwnServer::fake(
        folder.path().into(),
        std::fs::metadata(folder.path())?.uid(),
    ));

    let shown = app
        .get(format!("/status-pages/{}", page.public_id))
        .acting_as(&user)
        .await;
    assert_eq!(
        shown.assert_inertia().page().props["page"]["domain"]["certificate"]["text"],
        "Let's Encrypt gets no answer from 203.0.113.7 on port 80. Open the port in the firewall of the server and at \
         its provider."
    );
    Ok(())
}

#[laravel::test(app = on_panel_host)]
async fn a_page_leaves_its_domain_at_once(app: Application) -> laravel::Result<()> {
    let (user, _, site, mut page) = setup(Some(DOMAIN)).await?;
    FakeDns::install(&app, Some(vec![PANEL_IP]));
    let _queue = queue::fake();
    let now = laravel::now().timestamp();
    let id = page.public_id;
    update!(page {
        domain_state: DomainState::Ready,
        domain_https_since: now,
        domain_live_at: now
    })
    .await?;
    at(&app, DOMAIN, "/").await.assert_ok();
    app.get("/status/acme").await.assert_status(302);

    app.put(format!("/status-pages/{id}/publication"))
        .acting_as(&user)
        .json(json!({ "published": false }))
        .await;
    at(&app, DOMAIN, "/").await.assert_not_found();
    at(&app, DOMAIN, "/.well-known/sokmo-status-page")
        .await
        .assert_not_found();

    app.put(format!("/status-pages/{id}/publication"))
        .acting_as(&user)
        .json(json!({ "published": true }))
        .await;
    at(&app, DOMAIN, "/").await.assert_ok();
    assert!(fresh(&page).await?.domain_live_at.is_none(), "it proves itself again");

    // Without the field nothing changes, and an empty one takes the domain away.
    let mut old_form = form(&site, Value::Null);
    old_form.as_object_mut().unwrap().remove("domain");
    app.put(format!("/status-pages/{id}"))
        .acting_as(&user)
        .json(old_form)
        .await;
    assert_eq!(fresh(&page).await?.domain.as_deref(), Some(DOMAIN));
    app.put(format!("/status-pages/{id}"))
        .acting_as(&user)
        .json(form(&site, json!({ "name": "" })))
        .await;
    let seen = fresh(&page).await?;
    assert_eq!((seen.domain, seen.domain_state), (None, DomainState::Waiting));
    at(&app, DOMAIN, "/").await.assert_not_found();
    app.get("/status/acme").await.assert_ok();

    app.put(format!("/status-pages/{id}"))
        .acting_as(&user)
        .json(form(&site, json!({ "name": DOMAIN })))
        .await;
    at(&app, DOMAIN, "/").await.assert_ok();
    app.delete(format!("/status-pages/{id}")).acting_as(&user).await;
    at(&app, DOMAIN, "/").await.assert_not_found();

    let actions = AuditLog::query().pluck(AuditLog::action).await?;
    assert!(actions.iter().any(|action| action == "status_page.domain.set"));
    assert!(actions.iter().any(|action| action == "status_page.domain.remove"));
    Ok(())
}

#[laravel::test(app = on_panel_host)]
async fn a_name_in_use_is_refused_without_saying_who_has_it(app: Application) -> laravel::Result<()> {
    let (user, team, site, page) = setup(None).await?;
    let queue = queue::fake();
    page_with(&team, &site, "second", Some("ours.example.com")).await?;
    let (_, other) = support::owner().await?;
    let (mut theirs, _) = support::site_with_releases(&other, 1).await?;
    update!(theirs {
        domain: "shop.example.net",
        aliases: vec!["alias.example.net".to_owned()],
        www_redirect: true,
    })
    .await?;
    page_with(&other, &theirs, "theirs", Some("theirs.example.net")).await?;

    let save = async |domain: &str| {
        app.put(format!("/status-pages/{}", page.public_id))
            .acting_as(&user)
            .json(form(&site, json!({ "name": domain })))
            .await
    };
    let reason = |response: &TestResponse| response.json()["errors"]["domain.name"][0].to_string();
    let mut reasons = Vec::new();
    for taken in [
        "shop.example.net",
        "alias.example.net",
        "www.shop.example.net",
        "theirs.example.net",
    ] {
        let response = save(taken).await;
        response.assert_status(422);
        reasons.push(reason(&response));
    }
    reasons.dedup();
    assert_eq!(
        reasons,
        ["\"This domain cannot be used for a status page. Choose another one.\""]
    );
    assert!(reason(&save("ours.example.com").await).contains("Your status page Acme"));
    assert!(reason(&save(&site.domain.clone()).await).contains("Your site"));
    assert!(reason(&save("PANEL.example.com").await).contains("the address of the panel"));
    for wrong in [
        "localhost",
        "203.0.113.7",
        "https://status.example.com",
        "status.example.com/x",
        "*.example.com",
        "status.example.com:8443",
        "status",
        "panel.internal",
    ] {
        save(wrong).await.assert_status(422);
    }
    assert!(fresh(&page).await?.domain.is_none());

    save(" Status.Example.com ").await;
    assert_eq!(fresh(&page).await?.domain.as_deref(), Some(DOMAIN));
    queue.assert_pushed_times::<CheckStatusDomain>(1);
    Ok(())
}

#[laravel::test(app = on_panel_host)]
async fn a_site_cannot_take_the_domain_of_a_page_or_of_the_panel(app: Application) -> laravel::Result<()> {
    let (user, _, site, _) = setup(Some(DOMAIN)).await?;
    let _queue = queue::fake();
    let server = site.server().first_or_fail().await?;
    let create = |domain: &str, aliases: Value| {
        app.post("/sites").acting_as(&user).json(json!({
            "server_id": server.public_id,
            "name": "blog",
            "domain": domain,
            "aliases": aliases,
            "repository": "acme/blog",
            "branch": "main",
            "runtime": "rust",
            "binary_name": "blog",
        }))
    };
    for taken in [DOMAIN, PANEL] {
        create(taken, json!([]))
            .await
            .assert_invalid_messages(&[("domain", "This domain is already in use")]);
        create("blog.example.org", json!([taken]))
            .await
            .assert_invalid_messages(&[("aliases.0", "This domain is already in use")]);
        app.post(format!("/sites/{}/domains", site.public_id))
            .acting_as(&user)
            .json(json!({"domain": taken, "role": "serve"}))
            .await
            .assert_invalid_messages(&[("domain", "This domain is already in use")]);
    }
    create("blog.example.org", json!([])).await.assert_redirect();
    Ok(())
}

#[laravel::test(app = on_panel_host)]
async fn check_now_is_for_people_who_can_change_the_page(app: Application) -> laravel::Result<()> {
    // A slow machine must not get an attempt back.
    app.freeze_time();
    let (user, team, site, page) = setup(Some(DOMAIN)).await?;
    let without = page_with(&team, &site, "second", None).await?;
    let queue = queue::fake();
    let url = format!("/status-pages/{}/domain/checks", page.public_id);
    let (viewer, _) = support::member(TeamRole::Viewer).await?;
    app.post(&url).acting_as(&viewer).await.assert_not_found();
    app.post(format!("/status-pages/{}/domain/checks", without.public_id))
        .acting_as(&user)
        .await
        .assert_not_found();
    queue.assert_nothing_pushed();
    for _ in 0..5 {
        app.post(&url).acting_as(&user).await.assert_redirect();
    }
    queue.assert_pushed::<CheckStatusDomain>();
    app.post(&url).acting_as(&user).await.assert_status(429);
    Ok(())
}

#[laravel::test(app = on_panel_host)]
async fn the_scheduler_looks_often_only_while_somebody_waits(app: Application) -> laravel::Result<()> {
    let (_, team, site, mut page) = setup(Some(DOMAIN)).await?;
    page_with(&team, &site, "second", None).await?;
    let ago = |minutes: i64| Some(laravel::now().minus(minutes.minutes()).timestamp());
    let due = async || {
        let queue = queue::fake();
        status_domains::check_due().await?;
        Ok::<_, laravel::Error>(queue.pushed::<CheckStatusDomain>().len())
    };
    assert_eq!(due().await?, 1, "never looked up");
    for (state, checked, set, https, live, expected) in [
        (DomainState::Missing, ago(2), ago(30), None, None, 1),
        (DomainState::Missing, ago(0), ago(30), None, None, 0),
        (DomainState::Missing, ago(2), ago(3 * 24 * 60), None, None, 0),
        (DomainState::Missing, ago(61), ago(3 * 24 * 60), None, None, 1),
        (DomainState::Ready, ago(2), ago(30), ago(3), None, 1),
        (DomainState::Ready, ago(2), ago(30), ago(10), None, 0),
        (DomainState::Ready, ago(16), ago(30), ago(20), None, 1),
        (DomainState::Ready, ago(16), ago(30), ago(20), ago(20), 0),
        (DomainState::Ready, ago(61), ago(90), ago(80), ago(80), 1),
    ] {
        update!(page {
            domain_state: state,
            domain_checked_at: checked,
            domain_set_at: set,
            domain_https_since: https,
            domain_live_at: live,
        })
        .await?;
        assert_eq!(due().await?, expected, "{state:?} {checked:?} {https:?} {live:?}");
    }
    let _ = &app;
    Ok(())
}

#[laravel::test(app = on_panel_host)]
async fn the_panel_shows_the_record_and_the_address_in_use(app: Application) -> laravel::Result<()> {
    let (user, _, _, mut page) = setup(Some(DOMAIN)).await?;
    FakeDns::install(&app, Some(vec![PANEL_IP]));
    let url = format!("/status-pages/{}", page.public_id);
    app.get(&url)
        .acting_as(&user)
        .await
        .assert_inertia()
        .component("StatusPages/Show")
        .equals("page.url", format!("https://{PANEL}/status/acme"))
        .equals("page.domain.name", DOMAIN)
        .equals("page.domain.state", "waiting")
        .equals("page.domain.live", false)
        .missing("record")
        .load_deferred_props()
        .await
        .equals("record.host", PANEL)
        .equals("record.addresses", json!(["203.0.113.7"]))
        .equals("record.wrong", json!([]));
    update!(page {
        domain_state: DomainState::Elsewhere,
        domain_addresses: vec![PANEL_IP, OTHER_IP]
    })
    .await?;
    app.get(&url)
        .acting_as(&user)
        .await
        .assert_inertia()
        .load_deferred_props()
        .await
        .equals("record.wrong", json!([OTHER_IP]));
    update!(page {
        domain_state: DomainState::Ready,
        domain_live_at: laravel::now().timestamp()
    })
    .await?;
    app.get(&url)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("page.url", format!("https://{DOMAIN}"))
        .equals("page.json_url", format!("https://{DOMAIN}/status.json"))
        .equals("page.badge_url", format!("https://{DOMAIN}/badge.svg"))
        .equals("page.domain.live", true);
    Ok(())
}

#[laravel::test(app = on_panel_host)]
async fn two_pages_cannot_get_one_domain_at_the_same_time(_app: Application) -> laravel::Result<()> {
    let (_, team, site, _) = setup(Some(DOMAIN)).await?;
    let error = page_with(&team, &site, "second", Some(DOMAIN)).await.unwrap_err();
    assert!(db::is_unique_violation(&error));
    Ok(())
}
