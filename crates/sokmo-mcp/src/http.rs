//! The Streamable HTTP endpoint with Bearer token authentication.

use std::convert::Infallible;
use std::fmt::Display;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST, ORIGIN, RETRY_AFTER, WWW_AUTHENTICATE};
use http::uri::Authority;
use http::{HeaderMap, HeaderValue, Request, Response, StatusCode, Uri};
use http_body::Body;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use serde_json::json;

use crate::audit::AuditSink;
use crate::auth::{TokenVerifier, VerifyError};
use crate::panel::PanelApi;
use crate::server::SokmoMcp;

/// The response body of [`McpService`].
pub type McpBody = BoxBody<Bytes, Infallible>;

/// Tokens longer than this are rejected before they reach the verifier.
const MAX_TOKEN_BYTES: usize = 512;

/// Settings for [`McpService`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpConfig {
    /// The `Host` values the endpoint answers, such as `panel.example.com` or
    /// `panel.example.com:8443`. Other hosts get `403`, which blocks DNS rebinding. An entry
    /// without a port matches any port; names are compared case-insensitively.
    ///
    /// The default is the loopback hosts only, so a deployed panel must list its own hostname.
    /// An empty list answers no host at all (unlike rmcp, where it turns the check off).
    pub allowed_hosts: Vec<String>,
    /// The browser origins that may call the endpoint, such as `https://panel.example.com`. A
    /// request that carries an `Origin` header must match one of them by scheme, host and port
    /// (a missing port is the scheme's default), or it gets `403` before its token is checked.
    /// This is the Streamable HTTP transport's DNS rebinding defence, and it also stops a web
    /// page from using a token it got hold of.
    ///
    /// Requests without `Origin`, which is how CLI and desktop agents call, are not affected.
    /// The default is empty: no browser origin is allowed. `Origin: null` never matches.
    pub allowed_origins: Vec<String>,
    /// Public RFC 9728 document advertised in bearer challenges.
    pub resource_metadata: Option<String>,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            allowed_hosts: vec!["localhost".into(), "127.0.0.1".into(), "::1".into()],
            allowed_origins: Vec::new(),
            resource_metadata: None,
        }
    }
}

impl McpConfig {
    /// Advertise this protected resource metadata URL to unauthenticated clients.
    #[must_use]
    pub fn with_resource_metadata(mut self, url: impl Into<String>) -> Self {
        self.resource_metadata = Some(url.into());
        self
    }

    /// Answer only these hosts.
    #[must_use]
    pub fn with_allowed_hosts(mut self, hosts: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.allowed_hosts = hosts.into_iter().map(Into::into).collect();
        self
    }

    /// Let browser pages from these origins call the endpoint, such as `https://panel.example.com`.
    #[must_use]
    pub fn with_allowed_origins(mut self, origins: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.allowed_origins = origins.into_iter().map(Into::into).collect();
        self
    }
}

/// The MCP endpoint as a tower service, ready to mount at `/mcp`.
///
/// Each request must carry `Authorization: Bearer <token>`. The token goes to the
/// [`TokenVerifier`]; on success the [`Caller`](crate::Caller) is attached to the request and
/// the request is served by rmcp's Streamable HTTP transport in stateless mode, with plain JSON
/// responses. Missing, malformed, unknown and revoked tokens get `401` before any MCP message
/// is read. Before that, a `Host` or `Origin` that is not allowed gets `403` (see [`McpConfig`]),
/// so such a request never reaches the token store.
pub struct McpService<P, V, A> {
    inner: StreamableHttpService<SokmoMcp<P, A>, NeverSessionManager>,
    verifier: Arc<V>,
    allowed_hosts: Arc<[AllowedHost]>,
    allowed_origins: Arc<[Origin]>,
    resource_metadata: Option<String>,
}

impl<P, V, A> Clone for McpService<P, V, A> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            verifier: Arc::clone(&self.verifier),
            allowed_hosts: Arc::clone(&self.allowed_hosts),
            allowed_origins: Arc::clone(&self.allowed_origins),
            resource_metadata: self.resource_metadata.clone(),
        }
    }
}

impl<P: PanelApi, V: TokenVerifier, A: AuditSink> McpService<P, V, A> {
    /// The endpoint over `panel`, checking tokens with `verifier` and auditing to `audit`.
    pub fn new(panel: Arc<P>, verifier: Arc<V>, audit: Arc<A>, config: McpConfig) -> Self {
        let server = SokmoMcp::new(panel, audit);
        let allowed_hosts = config
            .allowed_hosts
            .iter()
            .filter_map(|host| AllowedHost::parse(host))
            .collect();
        let allowed_origins = config
            .allowed_origins
            .iter()
            .filter_map(|origin| Origin::parse(origin))
            .collect();
        // rmcp's own Origin check stays off: ours runs first and never fails open.
        let http = StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_sse_keep_alive(None)
            .with_allowed_hosts(config.allowed_hosts);
        let inner = StreamableHttpService::new(
            move || Ok(server.clone()),
            Arc::new(NeverSessionManager::default()),
            http,
        );
        Self {
            inner,
            verifier,
            allowed_hosts,
            allowed_origins,
            resource_metadata: config.resource_metadata,
        }
    }

    /// Serve one HTTP request. Handy from a framework handler that is not a tower service.
    pub async fn handle<B>(&self, mut request: Request<B>) -> Response<McpBody>
    where
        B: Body + Send + 'static,
        B::Error: Display,
        B::Data: Send + 'static,
    {
        // The Host and Origin checks come first, so a rebinding page never reaches the token
        // store, and they do not depend on rmcp, which skips each check when its list is empty.
        if !host_is_allowed(&request, &self.allowed_hosts) {
            tracing::warn!("MCP request for a host that is not allowed (possible DNS rebinding)");
            return json_response(
                StatusCode::FORBIDDEN,
                "host_not_allowed",
                "This Sokmo panel does not answer MCP requests for this host name.",
            );
        }
        if !origin_is_allowed(request.headers(), &self.allowed_origins) {
            tracing::warn!("MCP request from a browser origin that is not allowed");
            return json_response(
                StatusCode::FORBIDDEN,
                "origin_not_allowed",
                "This Sokmo panel does not answer MCP requests from this web page.",
            );
        }
        let verified = match bearer_token(request.headers()) {
            Ok(token) => self.verifier.verify(token).await,
            Err(rejection) => return unauthorized(rejection, self.resource_metadata.as_deref()),
        };
        match verified {
            Ok(Some(caller)) => {
                // The token is not needed past this point; keep it out of what rmcp hands
                // to the tools.
                request.headers_mut().remove(AUTHORIZATION);
                request.extensions_mut().insert(caller);
                self.inner.handle(request).await
            }
            Ok(None) => unauthorized(Rejection::UnknownToken, self.resource_metadata.as_deref()),
            Err(VerifyError::RateLimited { retry_after }) => too_many_requests(retry_after),
            Err(error) => {
                tracing::error!(%error, "MCP token check failed");
                token_check_unavailable()
            }
        }
    }
}

impl<B, P, V, A> tower_service::Service<Request<B>> for McpService<P, V, A>
where
    B: Body + Send + 'static,
    B::Error: Display,
    B::Data: Send + 'static,
    P: PanelApi,
    V: TokenVerifier,
    A: AuditSink,
{
    type Response = Response<McpBody>;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Infallible>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request<B>) -> Self::Future {
        let service = self.clone();
        Box::pin(async move { Ok(service.handle(request).await) })
    }
}

/// One entry of [`McpConfig::allowed_hosts`]: a lowercase host and an optional port.
#[derive(Clone, Debug, PartialEq, Eq)]
struct AllowedHost {
    host: String,
    port: Option<u16>,
}

impl AllowedHost {
    /// `None` for a blank or unparsable entry, which then matches nothing.
    fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        if value.is_empty() {
            return None;
        }
        let (host, port) = match value.parse::<Authority>() {
            Ok(authority) => (authority.host().to_owned(), authority.port_u16()),
            // A bare IPv6 address such as `::1` is not an authority.
            Err(_) => (value.to_owned(), None),
        };
        Some(Self {
            host: normalize_host(&host),
            port,
        })
    }

    fn matches(&self, host: &str, port: Option<u16>) -> bool {
        self.host == host && self.port.is_none_or(|allowed| port == Some(allowed))
    }
}

fn normalize_host(host: &str) -> String {
    host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase()
}

/// Whether the request's `Host` (or, for HTTP/2, its `:authority`) is one of `allowed`.
fn host_is_allowed<B>(request: &Request<B>, allowed: &[AllowedHost]) -> bool {
    let authority = match request.headers().get(HOST) {
        Some(value) => value.to_str().ok().and_then(|value| value.parse::<Authority>().ok()),
        None => request.uri().authority().cloned(),
    };
    let Some(authority) = authority else {
        return false;
    };
    let host = normalize_host(authority.host());
    allowed.iter().any(|entry| entry.matches(&host, authority.port_u16()))
}

/// A browser origin: lowercase scheme and host, and the port with the scheme's default filled in.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Origin {
    scheme: String,
    host: String,
    port: u16,
}

impl Origin {
    /// `None` for anything but an `http` or `https` origin without path, query or user info,
    /// including the opaque origin `null`.
    fn parse(value: &str) -> Option<Self> {
        let uri = value.trim().parse::<Uri>().ok()?;
        let scheme = uri.scheme_str()?.to_ascii_lowercase();
        let default_port = match scheme.as_str() {
            "http" => 80,
            "https" => 443,
            _ => return None,
        };
        let authority = uri.authority()?;
        let path_is_empty = matches!(uri.path_and_query().map(|path| path.as_str()), None | Some("" | "/"));
        if !path_is_empty || authority.as_str().contains('@') || authority.host().is_empty() {
            return None;
        }
        Some(Self {
            host: normalize_host(authority.host()),
            port: authority.port_u16().unwrap_or(default_port),
            scheme,
        })
    }
}

/// Whether the request may go on: it has no `Origin` header, or exactly one that is in `allowed`.
fn origin_is_allowed(headers: &HeaderMap, allowed: &[Origin]) -> bool {
    let mut values = headers.get_all(ORIGIN).iter();
    let Some(value) = values.next() else {
        return true;
    };
    if values.next().is_some() {
        return false;
    }
    value
        .to_str()
        .ok()
        .and_then(Origin::parse)
        .is_some_and(|origin| allowed.contains(&origin))
}

/// Why a request was turned away before reaching the verifier, or by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rejection {
    Missing,
    Malformed,
    UnknownToken,
}

/// The token from `Authorization: Bearer <token>`.
fn bearer_token(headers: &HeaderMap) -> Result<&str, Rejection> {
    let mut values = headers.get_all(AUTHORIZATION).iter();
    let value = values.next().ok_or(Rejection::Missing)?;
    if values.next().is_some() {
        return Err(Rejection::Malformed);
    }
    let value = value.to_str().map_err(|_| Rejection::Malformed)?;
    let (scheme, token) = value.split_once(' ').ok_or(Rejection::Malformed)?;
    let token = token.trim();
    if !scheme.eq_ignore_ascii_case("bearer") || token.is_empty() || token.len() > MAX_TOKEN_BYTES {
        return Err(Rejection::Malformed);
    }
    Ok(token)
}

fn unauthorized(rejection: Rejection, metadata: Option<&str>) -> Response<McpBody> {
    let (challenge, error, message) = match rejection {
        Rejection::Missing => (
            r#"Bearer realm="sokmo""#,
            "missing_token",
            "Send a Sokmo access token as `Authorization: Bearer <token>`. \
             A team owner can create one in Sokmo under Agents.",
        ),
        Rejection::Malformed => (
            r#"Bearer realm="sokmo", error="invalid_request""#,
            "invalid_request",
            "Send exactly one `Authorization: Bearer <token>` header.",
        ),
        Rejection::UnknownToken => (
            r#"Bearer realm="sokmo", error="invalid_token""#,
            "invalid_token",
            "This access token is unknown or was revoked. Create a new one in Sokmo under Agents.",
        ),
    };
    let mut response = json_response(StatusCode::UNAUTHORIZED, error, message);
    let challenge = metadata
        .and_then(|url| {
            let error = if rejection == Rejection::Missing {
                ""
            } else {
                r#", error="invalid_token""#
            };
            HeaderValue::from_str(&format!(r#"Bearer resource_metadata="{url}"{error}"#)).ok()
        })
        .unwrap_or_else(|| HeaderValue::from_static(challenge));
    response.headers_mut().insert(WWW_AUTHENTICATE, challenge);
    response
}

fn too_many_requests(retry_after: Duration) -> Response<McpBody> {
    let seconds = retry_after.as_secs() + u64::from(retry_after.subsec_nanos() > 0 || retry_after.is_zero());
    let mut response = json_response(
        StatusCode::TOO_MANY_REQUESTS,
        "too_many_requests",
        &format!("This access token made too many requests. Try again in {seconds} s."),
    );
    response.headers_mut().insert(RETRY_AFTER, HeaderValue::from(seconds));
    response
}

fn token_check_unavailable() -> Response<McpBody> {
    json_response(
        StatusCode::SERVICE_UNAVAILABLE,
        "token_check_unavailable",
        "Sokmo could not check the access token right now. Try again in a moment.",
    )
}

fn json_response(status: StatusCode, error: &str, message: &str) -> Response<McpBody> {
    let body = json!({ "error": error, "message": message }).to_string();
    let mut response = Response::new(Full::new(Bytes::from(body)).boxed());
    *response.status_mut() = status;
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(values: &[&'static str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(AUTHORIZATION, HeaderValue::from_static(value));
        }
        headers
    }

    fn allows(host: &str, allowed: &[&str]) -> bool {
        let request = Request::post("/mcp").header(HOST, host).body(()).expect("a request");
        let allowed: Vec<AllowedHost> = allowed.iter().filter_map(|entry| AllowedHost::parse(entry)).collect();
        host_is_allowed(&request, &allowed)
    }

    #[test]
    fn matches_hosts_like_rmcp_but_never_fails_open() {
        let defaults = McpConfig::default().allowed_hosts;
        let defaults: Vec<&str> = defaults.iter().map(String::as_str).collect();
        assert!(allows("localhost:8080", &defaults));
        assert!(allows("[::1]:8080", &defaults));
        assert!(allows("127.0.0.1", &defaults));
        assert!(!allows("localhost.attacker.example", &defaults));

        assert!(allows("Panel.Example.com", &["panel.example.com"]));
        assert!(allows("panel.example.com:8443", &["panel.example.com:8443"]));
        assert!(!allows("panel.example.com:9000", &["panel.example.com:8443"]));
        assert!(!allows("panel.example.com", &[]));
        assert!(!allows("panel.example.com", &["", "  "]));
        assert!(!allows("bad host", &["panel.example.com"]));
    }

    fn origin_allowed(values: &[&'static str], allowed: &[&str]) -> bool {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(ORIGIN, HeaderValue::from_static(value));
        }
        let allowed: Vec<Origin> = allowed.iter().filter_map(|entry| Origin::parse(entry)).collect();
        origin_is_allowed(&headers, &allowed)
    }

    #[test]
    fn requests_without_an_origin_pass_and_others_must_match() {
        assert!(origin_allowed(&[], &[]));
        assert!(origin_allowed(&[], &["https://panel.example.com"]));

        let panel = ["https://panel.example.com"];
        assert!(origin_allowed(&["https://panel.example.com"], &panel));
        assert!(origin_allowed(&["HTTPS://Panel.Example.com:443"], &panel));
        assert!(origin_allowed(
            &["https://panel.example.com"],
            &["https://panel.example.com/"]
        ));
        assert!(origin_allowed(&["http://localhost:8000"], &["http://localhost:8000"]));
        assert!(origin_allowed(&["http://[::1]:8000"], &["http://[::1]:8000"]));

        assert!(!origin_allowed(&["https://panel.example.com"], &[]));
        assert!(!origin_allowed(&["http://panel.example.com"], &panel), "scheme");
        assert!(!origin_allowed(&["https://panel.example.com:8443"], &panel), "port");
        assert!(!origin_allowed(&["https://panel.example.com.attacker.example"], &panel));
        assert!(!origin_allowed(&["https://attacker.example"], &panel));
        assert!(!origin_allowed(&["null"], &panel));
        assert!(!origin_allowed(&["null"], &["null"]));
        assert!(!origin_allowed(&[""], &panel));
        assert!(!origin_allowed(&["panel.example.com"], &panel));
        assert!(!origin_allowed(&["https://panel.example.com/path"], &panel));
        assert!(!origin_allowed(&["https://user@panel.example.com"], &panel));
        assert!(
            !origin_allowed(&["https://panel.example.com", "https://panel.example.com"], &panel),
            "exactly one Origin header"
        );
        assert!(!origin_allowed(
            &["https://panel.example.com"],
            &["", "  ", "*", "panel.example.com"]
        ));
    }

    #[test]
    fn reads_a_bearer_token_in_any_case() {
        assert_eq!(bearer_token(&headers(&["Bearer abc"])), Ok("abc"));
        assert_eq!(bearer_token(&headers(&["bearer abc"])), Ok("abc"));
    }

    #[test]
    fn rejects_missing_and_malformed_headers() {
        assert_eq!(bearer_token(&headers(&[])), Err(Rejection::Missing));
        assert_eq!(bearer_token(&headers(&["Basic abc"])), Err(Rejection::Malformed));
        assert_eq!(bearer_token(&headers(&["Bearer "])), Err(Rejection::Malformed));
        assert_eq!(bearer_token(&headers(&["Bearer"])), Err(Rejection::Malformed));
        assert_eq!(
            bearer_token(&headers(&["Bearer a", "Bearer b"])),
            Err(Rejection::Malformed)
        );
    }
}
