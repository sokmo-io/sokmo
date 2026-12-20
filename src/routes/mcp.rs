use laravel::prelude::*;

use crate::http::handlers::{connections, github_webhooks, mcp, oauth};

/// Machine routes have no session or CSRF token. Protected endpoints verify their own credentials.
pub fn routes(route: &mut Router) {
    use laravel::http::middleware::Throttle;
    route
        .get("/connect/{token}", connections::show)
        .middleware(Throttle::per_minute(30).bucket("connect"));
    route
        .post("/connect/{token}/report", connections::reports::store)
        .middleware(Throttle::per_minute(20).bucket("connect-report"));
    route.any("/mcp", mcp::handle);
    route.middleware(oauth::no_store).group(|route| {
        route.middleware(oauth::cors).group(|route| {
            route.get("/.well-known/oauth-protected-resource", oauth::protected_resource);
            route.get("/.well-known/oauth-protected-resource/mcp", oauth::mcp_resource);
            route.get("/.well-known/oauth-authorization-server", oauth::authorization_server);
            route.post("/oauth/token", oauth::tokens::store);
            route.options("/oauth/token", oauth::preflight);
        });
        route.post("/oauth/register", oauth::registrations::store);
        route.post("/oauth/revoke", oauth::revocations::store);
    });
    route.post("/webhooks/github", github_webhooks::store);
}
