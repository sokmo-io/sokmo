use laravel::prelude::*;

use crate::http::handlers::{connections, github_webhooks, mcp};

/// Routes for machines: no session, no CSRF token. Each checks its caller itself (an access token,
/// or GitHub's webhook signature).
pub fn routes(route: &mut Router) {
    use laravel::http::middleware::Throttle;
    route
        .get("/connect/{token}", connections::show)
        .middleware(Throttle::per_minute(30).bucket("connect"));
    route
        .post("/connect/{token}/report", connections::reports::store)
        .middleware(Throttle::per_minute(20).bucket("connect-report"));
    route.any("/mcp", mcp::handle);
    route.post("/webhooks/github", github_webhooks::store);
}
