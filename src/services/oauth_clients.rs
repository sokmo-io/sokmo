//! Registration and resolution of public OAuth clients.
use std::net::SocketAddr;
use std::time::Duration;

use async_trait::async_trait;
use laravel::container::singleton;
use laravel::db;
use laravel::http::client::reqwest;
use laravel::model::{create, row};
use laravel::prelude::*;
use serde::Deserialize;
use serde_json::json;
use tokio::time::{Instant, timeout_at};
use url::{Host, Url};

use crate::models::OAuthClient;
use crate::notifications::{is_local_name, is_public_ip};
use crate::services::dns::Resolver;
use crate::services::public_http::{first_few, time_to_connect};

const DOCUMENT_LIMIT: usize = 64 * 1024;
const DOCUMENT_TIMEOUT: Duration = Duration::from_secs(5);

/// The longest address of an app that registers now. Real ones have about a hundred characters.
const ADDRESS_LIMIT: usize = 2048;

/// Registrations that no person allowed yet, for the whole panel. Apps register once and are allowed
/// within minutes, so honest ones stay far below this.
pub const MOST_UNUSED: u64 = 5_000;

#[derive(Deserialize)]
pub struct Metadata {
    client_id: Option<String>,
    client_name: Option<String>,
    redirect_uris: Vec<String>,
    token_endpoint_auth_method: Option<String>,
}

impl Metadata {
    fn validate(&self, cimd: bool) -> Result<String, &'static str> {
        if self
            .token_endpoint_auth_method
            .as_deref()
            .is_some_and(|method| method != "none")
        {
            return Err("invalid_client_metadata");
        }
        let too_long = |uri: &String| !cimd && uri.len() > ADDRESS_LIMIT;
        if !(1..=10).contains(&self.redirect_uris.len())
            || self
                .redirect_uris
                .iter()
                .any(|uri| too_long(uri) || redirect_url(uri).is_none())
        {
            return Err("invalid_redirect_uri");
        }
        let name = match &self.client_name {
            // Control and bidirectional-override characters could make one app's name read as another's.
            Some(name) => name
                .chars()
                .filter(|c| {
                    !c.is_control()
                        && !matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
                })
                .collect::<String>(),
            None if !cimd => "MCP client".to_owned(),
            None => return Err("invalid_client_metadata"),
        };
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 100 {
            return Err("invalid_client_metadata");
        }
        Ok(name.to_owned())
    }

    pub async fn register(self, most_unused: u64) -> laravel::Result<Result<OAuthClient, &'static str>> {
        let name = match self.validate(false) {
            Ok(name) => name,
            Err(error) => return Ok(Err(error)),
        };
        let unused = || OAuthClient::query().filter(OAuthClient::kind.eq("dcr") & OAuthClient::last_used_at.is_null());
        db::transaction(async |_| {
            // One after the other, or two would both take the last place.
            db::query!("SELECT pg_advisory_xact_lock(hashtextextended('oauth registrations', 572))")
                .statement()
                .await?;
            let too_many = (unused().count().await? + 1).saturating_sub(most_unused);
            if too_many > 0 {
                // Somebody may still be on the page of a younger one.
                let an_hour_ago = laravel::now().minus(1.hour()).timestamp();
                let old = || unused().filter(OAuthClient::created_at.le(an_hour_ago));
                if old().count().await? < too_many {
                    return Ok(Err("temporarily_unavailable"));
                }
                // One statement for all of them: a panel from before can have more than fit in a list of ids.
                let oldest = old()
                    .order_by(OAuthClient::created_at)
                    .order_by(OAuthClient::id)
                    .limit(too_many)
                    .select_column(OAuthClient::id);
                unused().filter(OAuthClient::id.is_in(oldest)).delete().await?;
            }
            let client = create!(OAuthClient {
                client_id: format!("dcr_{}", laravel::str::random(40)),
                kind: "dcr",
                name,
                redirect_uris: json!(self.redirect_uris),
            })
            .await?;
            Ok(Ok(client))
        })
        .await
    }
}

fn authority(raw: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = raw.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") && scheme != "http" {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, suffix) = rest.split_at(end);
    if host.is_empty()
        || host.contains('@')
        || host.ends_with(':')
        || raw.contains('\\')
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    Some((host, suffix))
}

fn loopback(raw: &str) -> Option<(&str, &str)> {
    raw.strip_prefix("http://")?;
    let (authority, suffix) = authority(raw)?;
    let host = authority
        .rsplit_once(':')
        .filter(|(_, port)| port.parse::<u16>().is_ok())
        .map_or(authority, |(host, _)| host);
    matches!(host, "localhost" | "127.0.0.1" | "[::1]").then_some((host, suffix))
}

/// Whether an address leads to an app on the person's own computer.
pub fn is_loopback(raw: &str) -> bool {
    loopback(raw).is_some()
}

fn redirect_url(raw: &str) -> Option<Url> {
    authority(raw)?;
    let url = Url::parse(raw).ok()?;
    if !url.has_host() || url.fragment().is_some() || !(url.scheme() == "https" || loopback(raw).is_some()) {
        return None;
    }
    Some(url)
}

impl OAuthClient {
    fn redirects(&self) -> impl Iterator<Item = &str> {
        self.redirect_uris
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s.as_str())
    }

    pub fn callback(&self, raw: &str) -> Option<Url> {
        let url = redirect_url(raw)?;
        self.redirects()
            .any(|registered| {
                registered == raw || loopback(raw).is_some_and(|parts| Some(parts) == loopback(registered))
            })
            .then_some(url)
    }

    pub fn terminal_only(&self) -> bool {
        self.redirects().all(|uri| loopback(uri).is_some())
    }

    pub fn verified(&self) -> bool {
        self.kind == "cimd"
            && Url::parse(&self.client_id).is_ok_and(|url| {
                matches!(
                    url.host_str(),
                    Some("claude.ai" | "anthropic.com" | "openai.com" | "chatgpt.com")
                )
            })
    }
}

#[async_trait]
pub trait MetadataFetcher: Send + Sync {
    /// The caller gives up at `until`.
    async fn fetch(&self, url: Url, addresses: &[SocketAddr], until: Instant) -> Option<(Vec<u8>, String)>;
}

struct HttpsFetcher;

#[singleton(as = dyn MetadataFetcher)]
async fn fetcher() -> laravel::Result<HttpsFetcher> {
    Ok(HttpsFetcher)
}

#[async_trait]
impl MetadataFetcher for HttpsFetcher {
    async fn fetch(&self, url: Url, addresses: &[SocketAddr], until: Instant) -> Option<(Vec<u8>, String)> {
        let client = reqwest::Client::builder()
            .https_only(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(time_to_connect(until))
            .resolve_to_addrs(url.host_str()?, addresses)
            .build()
            .ok()?;
        let mut response = client.get(url).header("accept", "application/json").send().await.ok()?;
        if response.status() != StatusCode::OK {
            return None;
        }
        let mime = response
            .headers()
            .get("content-type")?
            .to_str()
            .ok()?
            .split(';')
            .next()?
            .trim();
        if !mime.eq_ignore_ascii_case("application/json") && !mime.to_ascii_lowercase().ends_with("+json") {
            return None;
        }
        let cache = response
            .headers()
            .get("cache-control")
            .and_then(|h| h.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if body.len() + chunk.len() > DOCUMENT_LIMIT {
                return None;
            }
            body.extend_from_slice(&chunk);
        }
        Some((body, cache))
    }
}

fn max_age(cache: &str) -> i64 {
    cache
        .split(',')
        .find_map(|part| {
            let (key, value) = part.trim().split_once('=')?;
            key.trim()
                .eq_ignore_ascii_case("max-age")
                .then(|| value.trim().trim_matches('"').parse().ok())
                .flatten()
        })
        .unwrap_or(300)
        .clamp(300, 86400)
}

async fn document(
    id: &str,
    dns: &dyn Resolver,
    fetcher: &dyn MetadataFetcher,
    until: Instant,
) -> Option<(Metadata, i64)> {
    let (_, suffix) = authority(id)?;
    let path = suffix.split('?').next()?;
    if !path.starts_with('/')
        || path
            .split('/')
            .any(|part| matches!(part.to_ascii_lowercase().replace("%2e", ".").as_str(), "." | ".."))
    {
        return None;
    }
    let url = redirect_url(id)?;
    if url.scheme() != "https" {
        return None;
    }
    let addresses = match url.host()? {
        Host::Domain(name) if !is_local_name(name) => dns.addresses(name).await.ok()?,
        Host::Ipv4(ip) => vec![ip.into()],
        Host::Ipv6(ip) => vec![ip.into()],
        _ => return None,
    };
    if !addresses.iter().copied().all(is_public_ip) {
        return None;
    }
    let port = url.port_or_known_default()?;
    let addresses = first_few(addresses.into_iter().map(|address| SocketAddr::new(address, port)));
    if addresses.is_empty() {
        return None;
    }
    let (body, cache) = fetcher.fetch(url, &addresses, until).await?;
    if body.len() > DOCUMENT_LIMIT {
        return None;
    }
    let metadata: Metadata = serde_json::from_slice(&body).ok()?;
    (metadata.client_id.as_deref() == Some(id)).then(|| (metadata, max_age(&cache)))
}

pub async fn resolve(
    id: &str,
    dns: &dyn Resolver,
    fetcher: &dyn MetadataFetcher,
) -> laravel::Result<Option<OAuthClient>> {
    if id.len() > ADDRESS_LIMIT || id.chars().any(char::is_control) {
        return Ok(None);
    }
    if let Some(client) = OAuthClient::first_where(OAuthClient::client_id.eq(id)).await?
        && (client.kind == "dcr"
            || client
                .expires_at
                .is_some_and(|expiry| expiry > laravel::now().timestamp()))
    {
        return Ok(Some(client));
    }
    let until = Instant::now() + DOCUMENT_TIMEOUT;
    let Ok(Some((metadata, ttl))) = timeout_at(until, document(id, dns, fetcher, until)).await else {
        return Ok(None);
    };
    let Ok(name) = metadata.validate(true) else {
        return Ok(None);
    };
    let now = laravel::now();
    let rows = row!([OAuthClient {
        client_id: id,
        kind: "cimd",
        name,
        redirect_uris: json!(metadata.redirect_uris),
        metadata_fetched_at: now.timestamp(),
        expires_at: now.plus(ttl.seconds()).timestamp(),
    }]);
    OAuthClient::upsert(
        rows,
        [OAuthClient::client_id],
        (
            OAuthClient::name,
            OAuthClient::redirect_uris,
            OAuthClient::metadata_fetched_at,
            OAuthClient::expires_at,
        ),
    )
    .await?;
    OAuthClient::first_where(OAuthClient::client_id.eq(id)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_are_strict_except_for_loopback_ports() {
        for uri in [
            "http://127.1/cb",
            "http://0x7f000001/cb",
            "http://localhost.evil/",
            "https://@example.com",
            "https:user@example.com/path://foo",
            "https://example.com/#",
            "http://[::2]/cb",
        ] {
            assert!(redirect_url(uri).is_none(), "{uri}");
        }
        assert_eq!(loopback("http://[::1]:4141/cb"), loopback("http://[::1]/cb"));
        assert_ne!(loopback("http://localhost/cb"), loopback("http://localhost/x/../cb"));
        assert_ne!(loopback("http://localhost/cb"), loopback("http://127.0.0.1/cb"));
    }

    #[test]
    fn client_names_drop_direction_overrides() {
        let metadata = Metadata {
            client_id: None,
            client_name: Some("Evil\u{202E}edoC edualC\u{2069}".into()),
            redirect_uris: vec!["http://127.0.0.1/cb".into()],
            token_endpoint_auth_method: None,
        };
        assert_eq!(metadata.validate(false), Ok("EviledoC edualC".to_owned()));
    }

    #[test]
    fn metadata_cache_lifetime_is_bounded() {
        assert_eq!(max_age("no-store"), 300);
        assert_eq!(max_age("public, max-age=7200"), 7200);
        assert_eq!(max_age("MAX-AGE=999999"), 86400);
    }
    #[tokio::test]
    async fn metadata_never_contacts_a_private_address_or_accepts_a_substituted_identity() {
        const LOOKUP: Duration = Duration::from_millis(80);
        struct TestNetwork;

        #[async_trait]
        impl Resolver for TestNetwork {
            async fn addresses(&self, name: &str) -> laravel::Result<Vec<std::net::IpAddr>> {
                tokio::time::sleep(LOOKUP).await;
                let mut ips = vec![std::net::IpAddr::from([1, 1, 1, 1]), [1, 0, 0, 1].into()];
                if name == "mixed.example" {
                    ips.push(std::net::IpAddr::from([192, 168, 0, 1]));
                }
                Ok(ips)
            }
        }

        #[async_trait]
        impl MetadataFetcher for TestNetwork {
            async fn fetch(&self, url: Url, addresses: &[SocketAddr], until: Instant) -> Option<(Vec<u8>, String)> {
                assert_eq!(url.host_str(), Some("public.example"));
                // The lookup took some of the time.
                assert!(until.duration_since(Instant::now()) <= DOCUMENT_TIMEOUT - LOOKUP);
                assert_eq!(
                    addresses,
                    [[1, 1, 1, 1], [1, 0, 0, 1]].map(|ip| SocketAddr::from((ip, 443)))
                );
                let body = json!({
                    "client_id": "https://public.example/client",
                    "client_name": "App",
                    "redirect_uris": ["https://public.example/callback"]
                });
                Some((body.to_string().into_bytes(), String::new()))
            }
        }

        let until = Instant::now() + DOCUMENT_TIMEOUT;
        for url in [
            "https://mixed.example/client",
            "https://127.0.0.1/client",
            "https://[::ffff:127.0.0.1]/client",
            "https://public.example/another",
        ] {
            assert!(document(url, &TestNetwork, &TestNetwork, until).await.is_none());
        }
        assert!(
            document("https://public.example/client", &TestNetwork, &TestNetwork, until)
                .await
                .is_some()
        );
    }
}
