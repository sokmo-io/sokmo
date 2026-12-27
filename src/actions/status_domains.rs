//! A status page's own domain: which names it may use, the DNS record it needs, and what the panel
//! sees of it.

use std::net::IpAddr;
use std::time::Duration;

use laravel::db::{self, Builder};
use laravel::http::client::{self, reqwest};
use laravel::model::update;
use laravel::prelude::*;
use laravel::stream::TryStreamExt;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::time::{Instant, timeout, timeout_at};
use url::{Host, Url};

use crate::config::sokmo::Sokmo;
use crate::jobs::CheckStatusDomain;
use crate::models::{AuditLog, DomainState, StatusPage, User};
use crate::services::dns;
use crate::services::public_http::{self, is_local_name, is_public_ip};

/// Answers on a page's domain with [`proof`], so the panel knows that a visitor would reach it.
pub const PROOF_PATH: &str = "/.well-known/sokmo-status-page";

const LOOKUP: Duration = Duration::from_secs(5);
/// The first visit waits for the certificate. When that takes longer, the next check sees it.
const HTTPS: Duration = Duration::from_secs(20);
const HTTP: Duration = Duration::from_secs(5);
/// How long visitors still go to a domain whose DNS gives no answer.
const UNANSWERED_HOURS: i64 = 3;

#[laravel::input]
#[derive(Clone, Debug)]
pub struct DomainChoice {
    /// Empty for none.
    #[transform(lowercase)]
    #[validate(
        max_length(253),
        regex(r"\A([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z][a-z0-9-]{0,61}[a-z0-9]\z")
            .message("Enter a domain without https:// or a path, like status.example.com.")
    )]
    pub name: Option<String>,
}

/// The host name of `APP_URL`.
pub fn panel_host() -> Option<String> {
    match Url::parse(&laravel::config().app.url).ok()?.host()? {
        Host::Domain(name) => Some(name.to_ascii_lowercase()),
        _ => None,
    }
}

/// Refuses a name that something else uses. About another team it says no more than that.
pub async fn check_name(page_id: Option<u64>, team_id: u64, domain: &str) -> laravel::Result<()> {
    if panel_host().is_some_and(|host| host == domain) {
        invalid!("domain.name" => "This is the address of the panel. Choose another one, like status.example.com.");
    }
    if is_local_name(domain) {
        invalid!("domain.name" => "Choose a domain that everybody on the internet can open.");
    }

    #[derive(db::FromRow)]
    struct User {
        team_id: i64,
        name: String,
        page: bool,
    }
    let (page_id, own) = (i64::try_from(page_id.unwrap_or_default())?, i64::try_from(team_id)?);
    let www = sokmo_engine::www_counterpart(domain);
    let used = db::query!(
        "SELECT team_id, name, false AS page FROM sites
         WHERE domain = {domain} OR aliases @> to_jsonb({domain}::text) OR redirects @> to_jsonb({domain}::text)
            OR (www_redirect AND domain = {www})
         UNION ALL
         SELECT team_id, name, true AS page FROM status_pages WHERE domain = {domain} AND id <> {page_id}"
    )
    .select_as::<User>()
    .await?;
    let Some(user) = used.first() else { return Ok(()) };
    if user.team_id != own {
        invalid!("domain.name" => "This domain cannot be used for a status page. Choose another one.");
    }
    let what = if user.page { "status page" } else { "site" };
    invalid!("domain.name" => format!("Your {what} {} uses this domain. Choose another one.", user.name));
}

/// Gives the page another domain, or none. The caller runs it in a transaction.
pub async fn change(user: &User, page: &mut StatusPage, domain: Option<&str>) -> laravel::Result<()> {
    if page.domain.as_deref() == domain {
        return Ok(());
    }
    let (action, name) = match domain {
        Some(domain) => ("status_page.domain.set", domain.to_owned()),
        None => ("status_page.domain.remove", page.domain.clone().unwrap_or_default()),
    };
    update!(page {
        domain,
        domain_state: DomainState::Waiting,
        domain_addresses: Vec::<IpAddr>::new(),
        domain_set_at: domain.map(|_| laravel::now().timestamp()),
        domain_checked_at: None::<Timestamp>,
        domain_https_since: None::<Timestamp>,
        domain_live_at: None::<Timestamp>,
        domain_unanswered_at: None::<Timestamp>,
    })
    .await?;
    let meta = json!({ "domain": name });
    AuditLog::user(user, action, &page.name, "succeeded", Some(meta)).await?;
    Ok(())
}

/// Queues a check of the page's domain. The scheduler makes up for one that cannot be queued.
pub async fn check_soon(page: &StatusPage) {
    if page.domain.is_none() {
        return;
    }
    if let Err(error) = (CheckStatusDomain { page_id: page.id }).dispatch().await {
        tracing::warn!(page_id = page.id, %error, "could not queue the check of a status page's domain");
    }
}

/// Every minute while somebody waits for it, otherwise every hour. HTTPS slows down after a few
/// minutes: each try can cost an attempt at the certificate authority, which allows only a few.
pub async fn check_due() -> laravel::Result<()> {
    #[derive(db::FromRow)]
    struct Due {
        id: i64,
    }
    let ago = |minutes: i64| laravel::now().minus(minutes.minutes()).timestamp();
    let (minute, quarter, hour) = (laravel::now().minus(50.seconds()).timestamp(), ago(15), ago(60));
    let (just_right, just_set) = (ago(5), ago(2 * 24 * 60));
    let due = db::query!(
        "SELECT id FROM status_pages WHERE domain IS NOT NULL AND (
            domain_checked_at IS NULL OR domain_checked_at <= {hour}
            OR (domain_state <> 'ready' AND domain_set_at > {just_set} AND domain_checked_at <= {minute})
            OR (domain_https_since IS NOT NULL AND domain_live_at IS NULL
                AND domain_checked_at <= CASE WHEN domain_https_since > {just_right} THEN {minute} ELSE {quarter} END)
         ) ORDER BY id"
    )
    .select_as::<Due>()
    .await?;
    for page in due {
        CheckStatusDomain {
            page_id: u64::try_from(page.id)?,
        }
        .dispatch()
        .await?;
    }
    Ok(())
}

/// Whether the web server may ask for a certificate for `domain`. One lookup in a unique index.
pub async fn may_have_certificate(domain: &str) -> laravel::Result<bool> {
    let domain = domain.to_ascii_lowercase();
    verified().filter(StatusPage::domain.eq(domain)).exists().await
}

/// Every name that may have one.
pub async fn with_certificates() -> laravel::Result<Vec<String>> {
    let names = verified()
        .filter(StatusPage::domain.is_not_null())
        .order_by(StatusPage::domain)
        .pluck(StatusPage::domain)
        .await?;
    Ok(names.into_iter().flatten().collect())
}

fn verified() -> Builder<StatusPage> {
    StatusPage::query().filter(StatusPage::published.eq(true) & StatusPage::domain_state.eq(DomainState::Ready))
}

/// What a page's DNS record can name to reach this panel.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Target {
    /// The panel's own name, when it leads to a public address.
    pub host: Option<String>,
    pub addresses: Vec<IpAddr>,
    /// Addresses that are right too, such as the one the panel sends from.
    others: Vec<IpAddr>,
}

impl Target {
    pub fn known(&self) -> dns::Addresses {
        dns::Addresses::new(self.addresses.clone(), self.others.clone())
    }
}

/// `None` when the DNS did not answer.
pub async fn target(dns: &dyn dns::Resolver) -> Option<Target> {
    let host = panel_host().filter(|host| !is_local_name(host));
    let mut named = match &host {
        Some(host) => lookup(dns, host).await?,
        None => Vec::new(),
    };
    // /etc/hosts can give the panel's own name a local address.
    named.retain(|address| is_public_ip(*address));

    let config = laravel::config();
    let settings = config.section::<Sokmo>();
    let mut others: Vec<IpAddr> = settings
        .panel_ip()
        .unwrap_or_default()
        .split([',', ' '])
        .filter_map(|address| address.trim().parse().ok())
        .collect();
    others.extend(dns.own_addresses().await);
    others.retain(|address| is_public_ip(*address));
    others.sort_unstable();
    others.dedup();

    Some(if named.is_empty() {
        Target {
            host: None,
            addresses: others,
            others: Vec::new(),
        }
    } else {
        Target {
            host,
            addresses: named,
            others,
        }
    })
}

async fn lookup(dns: &dyn dns::Resolver, name: &str) -> Option<Vec<IpAddr>> {
    let mut found = timeout(LOOKUP, dns.addresses(name)).await.ok()?.ok()?;
    found.sort_unstable();
    found.dedup();
    Some(found)
}

/// Looks at the domain as a visitor would, and keeps what it saw.
pub async fn inspect(page_id: u64, dns: &dyn dns::Resolver, http: &public_http::Resolver) -> laravel::Result<()> {
    let Some(page) = StatusPage::find(page_id).await? else {
        return Ok(());
    };
    let Some(domain) = page.domain.as_deref() else {
        return Ok(());
    };
    // As long as nobody changes the domain or publishes the page while this looks.
    let same = || {
        StatusPage::query()
            .filter(StatusPage::id.eq(page.id) & StatusPage::domain.eq(domain))
            .filter(StatusPage::published.eq(page.published))
    };
    let (found, target) = tokio::join!(lookup(dns, domain), target(dns));
    let now = laravel::now().timestamp();
    let Some(found) = found else {
        // A DNS server that does not answer says nothing about the record, so the domain keeps its certificate.
        // After some hours most visitors get no answer either, and the panel's own address shows the page again.
        let since = page.domain_unanswered_at.unwrap_or(now);
        let long = since <= laravel::now().minus(UNANSWERED_HOURS.hours()).timestamp();
        return same()
            .update()
            .domain_checked_at(now)
            .domain_unanswered_at(since)
            .domain_live_at(page.domain_live_at.filter(|_| !long))
            .await
            .map(|_| ());
    };
    let Some(target) = target else {
        // Only the panel's own name has no answer, so nothing is known against the domain.
        return same()
            .update()
            .domain_checked_at(now)
            .domain_unanswered_at(None::<Timestamp>)
            .await
            .map(|_| ());
    };

    let state = if found.is_empty() {
        DomainState::Missing
    } else if target.known().reached_by(&found) {
        DomainState::Ready
    } else if page.published && reaches_panel(http, "http", domain, HTTP).await {
        DomainState::Proxied
    } else {
        DomainState::Elsewhere
    };
    let ready = state == DomainState::Ready && page.published;
    if ready && page.domain_https_since.is_none() {
        // The web server asks for this before it makes the certificate that the visit below needs.
        same().update().domain_state(state).domain_https_since(now).await?;
    }
    let mut live = ready && reaches_panel(http, "https", domain, HTTPS).await;
    if ready && !live && page.domain_live_at.is_some() {
        // One lost answer must not send visitors back and forth between two addresses.
        tokio::time::sleep(Duration::from_secs(2)).await;
        live = reaches_panel(http, "https", domain, HTTPS).await;
    }

    same()
        .update()
        .domain_state(state)
        .domain_addresses(found)
        .domain_checked_at(now)
        .domain_unanswered_at(None::<Timestamp>)
        .domain_https_since(page.domain_https_since.or(Some(now)).filter(|_| ready))
        .domain_live_at(page.domain_live_at.or(Some(now)).filter(|_| live))
        .await?;
    Ok(())
}

/// What only this panel can answer for `domain`.
pub fn proof(domain: &str) -> String {
    let key = laravel::config().app.key.clone().unwrap_or_default();
    let inner = Sha256::digest(format!("{key}\0status-domain\0{domain}"));
    hex::encode(Sha256::digest(inner))
}

async fn reaches_panel(http: &public_http::Resolver, scheme: &str, domain: &str, limit: Duration) -> bool {
    let until = Instant::now() + limit;
    timeout_at(until, answers_with_proof(http, scheme, domain, until))
        .await
        .ok()
        .flatten()
        .unwrap_or(false)
}

async fn answers_with_proof(http: &public_http::Resolver, scheme: &str, domain: &str, until: Instant) -> Option<bool> {
    let url = Url::parse(&format!("{scheme}://{domain}{PROOF_PATH}")).ok()?;
    let host = http.resolve(&url).await.ok()?;
    let response = host
        .pin(client::get(url.as_str()), until)
        .timeout(until.duration_since(Instant::now()))
        .header("accept-encoding", "identity")
        .configure_transport(|transport| transport.no_proxy().redirect(reqwest::redirect::Policy::none()))
        .stream()
        .await
        .ok()?;
    if !response.successful() {
        return Some(false);
    }
    let expected = proof(domain);
    let mut chunks = response.chunks();
    let mut body = Vec::new();
    // Anybody can own the server at that address, so read no more than a proof is long.
    while let Some(chunk) = chunks.try_next().await.ok()? {
        body.extend_from_slice(&chunk);
        if body.len() > expected.len() {
            return Some(false);
        }
    }
    Some(body == expected.as_bytes())
}
