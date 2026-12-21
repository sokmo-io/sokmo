use laravel::prelude::*;

use crate::models::{Site, SitePolicy, User};

#[laravel::query]
pub struct Version {
    v: Option<String>,
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    site: Site,
    Query(query): Query<Version>,
) -> laravel::Result<Response> {
    user.authorize(SitePolicy::view, &site).await?;
    let icon = site.favicon().first_or_fail().await?;
    let bytes = icon.bytes.or_abort(404)?;
    let content_type = icon.content_type.or_abort(404)?;
    let cache = if query.v.is_some() && query.v == icon.version {
        "private, max-age=31536000, immutable"
    } else {
        "private, no-cache"
    };

    Ok(bytes.with_headers([
        ("content-type", content_type.as_str()),
        ("x-content-type-options", "nosniff"),
        ("content-security-policy", "default-src 'none'; sandbox"),
        ("content-disposition", "inline"),
        ("cache-control", cache),
    ]))
}
