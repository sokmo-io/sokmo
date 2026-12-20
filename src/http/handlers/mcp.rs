use std::sync::Arc;

use laravel::context::Context;
use laravel::prelude::*;
use sokmo_mcp::{McpBody, McpConfig, McpService};

use crate::mcp::{Audit, Call, Panel, Tokens};

/// The MCP endpoint (Streamable HTTP, stateless, JSON responses). Agents authenticate with an
/// access token as `Authorization: Bearer <token>`; there is no session and no CSRF token.
/// Requests for another host, or from a browser page on another origin, get `403`.
///
/// The service is built for each request so the panel, token check and audit run in this
/// request's application context.
pub async fn handle(request: Request) -> laravel::Result<http::Response<McpBody>> {
    let context = Context::current().or_abort(500)?;
    let app_url = &laravel::config().app.url;
    let call = Arc::new(Call::new(Some(request.ip())));
    let service = McpService::new(
        Arc::new(Panel::new(context.clone(), Arc::clone(&call))),
        Arc::new(Tokens::new(context.clone(), Arc::clone(&call))),
        Arc::new(Audit::new(context, call)),
        McpConfig::default()
            .with_resource_metadata(format!(
                "{}/.well-known/oauth-protected-resource/mcp",
                app_url.trim_end_matches('/')
            ))
            .with_allowed_hosts(allowed_hosts(app_url))
            .with_allowed_origins(allowed_origins(app_url)),
    );

    let mut response = service.handle(request.into_http()).await;
    response
        .headers_mut()
        .insert(http::header::CACHE_CONTROL, http::HeaderValue::from_static("no-store"));
    Ok(response)
}

/// The `Host` values the endpoint answers: the panel's own host from `APP_URL`, with and without
/// its port. Others get `403`, which blocks DNS rebinding.
pub fn allowed_hosts(app_url: &str) -> Vec<String> {
    let Ok(url) = url::Url::parse(app_url) else {
        return Vec::new();
    };
    let Some(host) = url.host_str() else {
        return Vec::new();
    };

    let mut hosts = vec![host.to_owned()];
    if let Some(port) = url.port_or_known_default() {
        hosts.push(format!("{host}:{port}"));
    }
    hosts
}

/// The browser origin allowed to call the endpoint: the panel's own, from `APP_URL`. Agents that
/// send no `Origin` header are not affected; any other origin gets `403`.
pub fn allowed_origins(app_url: &str) -> Vec<String> {
    let Ok(url) = url::Url::parse(app_url) else {
        return Vec::new();
    };
    let origin = url.origin();
    if !origin.is_tuple() {
        return Vec::new();
    }
    vec![origin.ascii_serialization()]
}

#[cfg(test)]
mod tests {
    use super::{allowed_hosts, allowed_origins};

    #[test]
    fn hosts_come_from_the_app_url() {
        assert_eq!(
            allowed_hosts("https://panel.example.com"),
            ["panel.example.com", "panel.example.com:443"]
        );
        assert_eq!(allowed_hosts("http://localhost:8000"), ["localhost", "localhost:8000"]);
        assert!(allowed_hosts("not a url").is_empty());
    }

    #[test]
    fn the_origin_comes_from_the_app_url() {
        assert_eq!(
            allowed_origins("https://panel.example.com/"),
            ["https://panel.example.com"]
        );
        assert_eq!(
            allowed_origins("https://panel.example.com:443"),
            ["https://panel.example.com"]
        );
        assert_eq!(allowed_origins("http://localhost:8000/sub"), ["http://localhost:8000"]);
        assert!(allowed_origins("not a url").is_empty());
        assert!(allowed_origins("file:///tmp/panel").is_empty());
    }
}
