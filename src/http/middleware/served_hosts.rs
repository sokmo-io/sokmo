//! Which host name gets what. Every request passes here before a route or a file is looked up.

use std::net::IpAddr;

use http::{Method, Uri};
use laravel::http::{Next, Request, Response, middleware};
use laravel::prelude::*;

use crate::actions::status_domains;
use crate::http::handlers::{machine, status};
use crate::http::status_page;
use crate::support::status_assets;

/// On a request that came to a status page's own domain.
#[derive(Clone, Copy, Debug)]
pub struct OwnDomain;

/// - The panel answers only at the host of `APP_URL`.
/// - A status page's own domain gives the page, its history, JSON, badge and pictures, and nothing
///   of the panel. These routes start no session, so no cookie is ever set there.
/// - Programs on this server, at a loopback address, get the health check and the permission for
///   certificates.
/// - Every other name gets "not found". In development it is the panel, so any address works.
#[middleware]
pub async fn check_host(request: Request, next: Next) -> laravel::Result<Response> {
    let host = request.host().trim_end_matches('.').to_ascii_lowercase();
    let config = laravel::config();
    let from_here = is_loopback(&host);
    let path = request.path().to_owned();

    if status_domains::panel_host().is_some_and(|panel| panel == host) || panel_at_address(&host) {
        return Ok(next.run(request).await);
    }
    if from_here && matches!(path.as_str(), "/up" | machine::CERTIFICATES) {
        return Ok(next.run(request).await);
    }

    let slug = if from_here {
        None
    } else {
        status_page::at_domain(&host).await?
    };
    if slug.is_none() && config.app.env.is_local() {
        return Ok(next.run(request).await);
    }
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return status::missing();
    }
    // Also for a name without a page, whose "not found" has the same style.
    if status_assets::is_used(&config.app.public_path(""), &path) {
        return Ok(next.run(request).await);
    }
    let Some(slug) = slug else {
        return status::missing();
    };
    if path == status_domains::PROOF_PATH {
        return Ok(status_domains::proof(&host).with_header("cache-control", "no-store"));
    }
    let Some(inside) = route_on_panel(&slug, &path) else {
        return status::missing();
    };
    let mut request = request.into_http();
    let to = match request.uri().query() {
        Some(query) => format!("{inside}?{query}"),
        None => inside,
    };
    *request.uri_mut() = to.parse::<Uri>()?;
    request.extensions_mut().insert(OwnDomain);
    Ok(next.run(Request::from_http(request)).await)
}

/// For a route that answers only programs on this server. It stands on the route itself, because one route has
/// more than one spelling of its path.
#[middleware]
pub async fn only_from_this_server(request: Request, next: Next) -> laravel::Result<Response> {
    let host = request.host().trim_end_matches('.').to_ascii_lowercase();
    if is_loopback(&host) && sent_from_here(&request) {
        Ok(next.run(request).await)
    } else {
        status::missing()
    }
}

/// The panel's route for a path on the page's own domain.
fn route_on_panel(slug: &str, path: &str) -> Option<String> {
    Some(match path {
        "/" => format!("/status/{slug}"),
        "/status.json" => format!("/status/{slug}.json"),
        "/history" | "/badge.svg" => format!("/status/{slug}{path}"),
        _ => {
            let file = path.strip_prefix("/images/")?;
            let plain = file.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'.');
            plain.then(|| format!("/status/{slug}/images/{file}"))?
        }
    })
}

fn is_loopback(host: &str) -> bool {
    host == "localhost"
        || host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

/// Whether the panel itself is used at an IP address, such as `http://10.0.0.5:8000`.
fn panel_at_address(host: &str) -> bool {
    url::Url::parse(&laravel::config().app.url).is_ok_and(|url| {
        matches!(url.host(), Some(url::Host::Ipv4(_) | url::Host::Ipv6(_))) && url.host_str() == Some(host)
    })
}

/// Not through the web server in front, which names the visitor in these headers.
fn sent_from_here(request: &Request) -> bool {
    request.ip().is_loopback()
        && ["forwarded", "x-forwarded-for", "x-forwarded-host", "x-real-ip"]
            .iter()
            .all(|name| request.header(*name).is_none())
}
