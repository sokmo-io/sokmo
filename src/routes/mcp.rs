use laravel::prelude::*;

use crate::http::handlers::{github_webhooks, mcp};

/// Routes for machines: no session, no CSRF token. Each checks its caller itself (an access token,
/// or GitHub's webhook signature).
pub fn routes(route: &mut Router) {
    route.any("/mcp", mcp::handle);
    route.post("/webhooks/github", github_webhooks::store);
}
