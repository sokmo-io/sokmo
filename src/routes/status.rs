use laravel::http::middleware::CacheHeaders;
use laravel::prelude::*;

use crate::http::handlers::status;
use crate::http::middleware::limit_status_visitors;
use crate::http::status_page::FRESH_SECONDS;

/// Public pages, read only. No session, so no cookie, and every visitor gets the same answer.
pub fn routes(route: &mut Router) {
    route
        .middleware(limit_status_visitors)
        .middleware(CacheHeaders::new().public().max_age(FRESH_SECONDS.seconds()).etag())
        .group(|route| {
            // `{page}` is a slug, or a slug with `.json`: a route cannot hold text after a parameter.
            route.get("/status/{page}", status::show);
            route.get("/status/{slug}/badge.svg", status::badge);
            route.get("/status/{slug}/history", status::history);
            route.get("/status/{slug}/images/{file}", status::image);
        });
}
