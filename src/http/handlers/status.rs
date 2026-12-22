//! What visitors open: the status page, its history, JSON, badge and images.

use laravel::prelude::*;

use crate::http::middleware::OwnDomain;
use crate::http::status_page::{self, Place, Published};

/// Only files from the panel itself. The page can be shown in a frame on the panel, not elsewhere.
const POLICY: &str = "default-src 'none'; script-src 'self'; font-src 'self'; img-src 'self'; connect-src 'self'; \
     base-uri 'none'; form-action 'none'; frame-ancestors 'self'; style-src 'self'";

#[laravel::query]
pub struct Period {
    /// How many days ago the period ends.
    ago: Option<String>,
}

fn place(request: &Request) -> Place {
    match request.extension::<OwnDomain>() {
        Some(_) => Place::Own,
        None => Place::Panel,
    }
}

pub async fn show(
    Params(page): Params<String>,
    Query(period): Query<Period>,
    request: Request,
) -> laravel::Result<Response> {
    let place = place(&request);
    if let Some(slug) = page.strip_suffix(".json") {
        return Ok(match status_page::published(slug, place).await? {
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
    Ok(match status_page::published(&page, place).await? {
        Some(page) => html(&page, "/", period.ago.as_deref()),
        None => missing()?,
    })
}

pub async fn history(Params(slug): Params<String>, request: Request) -> laravel::Result<Response> {
    Ok(match status_page::history(&slug, place(&request)).await? {
        Some(page) => html(&page, "/history", None),
        None => missing()?,
    })
}

/// `{file}` is the image's version with `.png`.
pub async fn image(Params((slug, file)): Params<(String, String)>, request: Request) -> laravel::Result<Response> {
    let bytes = match file.strip_suffix(".png") {
        Some(version) => status_page::image(&slug, version, place(&request)).await?,
        None => None,
    };
    Ok(match bytes {
        Some(bytes) => png(bytes),
        None => missing()?,
    })
}

/// An image Sokmo made. Only the visitor's own browser keeps it, so a page that is no longer public
/// does not give it out through a shared cache.
pub fn png(bytes: Vec<u8>) -> Response {
    bytes.with_headers([
        ("content-type", "image/png"),
        ("x-content-type-options", "nosniff"),
        ("content-security-policy", "default-src 'none'; sandbox"),
        ("cache-control", "private, max-age=31536000, immutable"),
    ])
}

/// `path` is where the page's own domain has the same.
fn html(page: &Published, path: &str, ago: Option<&str>) -> Response {
    if let Some(address) = &page.moved_to {
        // Not permanent: the old address is the only one again when the domain is removed. The JSON,
        // badge and pictures stay here too, for programs that do not follow a redirect.
        let ago = ago
            .filter(|ago| ago.bytes().all(|digit| digit.is_ascii_digit()))
            .map(|ago| format!("?ago={ago}"))
            .unwrap_or_default();
        return StatusCode::FOUND.with_header("location", format!("{address}{path}{ago}"));
    }
    let headers = [
        ("content-type", "text/html; charset=utf-8"),
        ("referrer-policy", "no-referrer"),
    ];
    let response = page.html(ago).to_owned().with_headers(headers);
    with_policy(public(response, page), page.style.as_deref())
}

pub async fn badge(Params(slug): Params<String>, request: Request) -> laravel::Result<Response> {
    Ok(match status_page::published(&slug, place(&request)).await? {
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

/// `style` allows the one inline style of a page with its own colour.
fn with_policy(response: Response, style: Option<&str>) -> Response {
    // Vite serves the files from its own address while its development server runs.
    let app = &laravel::config().app;
    if app.env.is_local() && app.public_path("hot").exists() {
        response
    } else {
        let policy = [Some(POLICY), style]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        response.with_header("content-security-policy", policy)
    }
}

/// The same answer for an address nobody has and for a page that is not published.
pub fn missing() -> laravel::Result<Response> {
    Ok(with_policy(
        view("status.missing", ())
            .with_status(404)
            .into_response()
            .with_headers([("cache-control", "no-store"), ("x-robots-tag", "noindex")]),
        None,
    ))
}
