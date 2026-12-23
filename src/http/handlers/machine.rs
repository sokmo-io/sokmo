use laravel::prelude::*;

use crate::actions::status_domains;

/// Where the web server in front of the panel asks before it gets a certificate for a name that is
/// not in its own configuration. A 200 allows it. Any web server that can ask a URL can use it.
/// With `?all=1` it answers every such name, one on each line, for `sokmo-certificates` beside Nginx.
pub const CERTIFICATES: &str = "/internal/certificates";

pub async fn up() -> &'static str {
    "Up"
}

#[laravel::query]
pub struct Name {
    domain: Option<String>,
    all: Option<String>,
}

pub async fn certificate(Query(name): Query<Name>) -> laravel::Result<Response> {
    if name.all.is_some() {
        return Ok(status_domains::with_certificates().await?.join("\n").into_response());
    }
    let allowed = match name.domain.as_deref() {
        Some(domain) => status_domains::may_have_certificate(domain).await?,
        None => false,
    };
    Ok(if allowed { StatusCode::OK } else { StatusCode::NOT_FOUND }.into_response())
}
