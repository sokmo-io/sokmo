//! What visitors open: the status page, its JSON and its badge.

use laravel::prelude::*;

use crate::http::status_page::{self, Published};

/// Only files from the panel itself. The page can be shown in a frame on the panel, not elsewhere.
const POLICY: &str = "default-src 'none'; style-src 'self'; script-src 'self'; font-src 'self'; img-src 'self'; \
     connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'";

pub async fn show(Params(page): Params<String>) -> laravel::Result<Response> {
    if let Some(slug) = page.strip_suffix(".json") {
        return Ok(match status_page::published(slug).await? {
            Some(page) => {
                let headers = [
                    ("content-type", "application/json"),
                    // Public data: a page on another site may read it.
                    ("access-control-allow-origin", "*"),
                ];
                public(page.json.clone().with_headers(headers), &page)
            }
            None => missing()?,
        });
    }
    Ok(match status_page::published(&page).await? {
        Some(page) => {
            let headers = [
                ("content-type", "text/html; charset=utf-8"),
                ("referrer-policy", "no-referrer"),
            ];
            with_policy(public(page.html.clone().with_headers(headers), &page))
        }
        None => missing()?,
    })
}

pub async fn badge(Params(slug): Params<String>) -> laravel::Result<Response> {
    Ok(match status_page::published(&slug).await? {
        Some(page) => {
            let headers = [
                ("content-type", "image/svg+xml"),
                ("content-security-policy", "default-src 'none'; sandbox"),
            ];
            public(page.badge.clone().with_headers(headers), &page)
        }
        None => missing()?,
    })
}

fn public(response: Response, page: &Published) -> Response {
    if page.indexable {
        response
    } else {
        response.with_header("x-robots-tag", "noindex")
    }
}

fn with_policy(response: Response) -> Response {
    // Vite serves the files from its own address while its development server runs.
    let app = &laravel::config().app;
    if app.env.is_local() && app.public_path("hot").exists() {
        response
    } else {
        response.with_header("content-security-policy", POLICY)
    }
}

/// The same answer for an address nobody has and for a page that is not published.
fn missing() -> laravel::Result<Response> {
    Ok(with_policy(
        view("status.missing", ())
            .with_status(404)
            .into_response()
            .with_headers([("cache-control", "no-store"), ("x-robots-tag", "noindex")]),
    ))
}
