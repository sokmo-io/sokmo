use std::time::Duration;

use laravel::db;
use laravel::http::client::{self, reqwest};
use laravel::model::row;
use laravel::prelude::*;
use laravel::stream::TryStreamExt;
use sha2::{Digest, Sha256};
use tokio::time::{Instant, timeout};
use url::Url;

use crate::jobs::FetchFavicon;
use crate::models::{Site, SiteFavicon, SiteStatus};
use crate::services::public_http::{PublicHost, ResolveError, Resolver};

const TIMEOUT: Duration = Duration::from_secs(5);
const HTML_LIMIT: usize = 256 * 1024;
const IMAGE_LIMIT: usize = 100 * 1024;

/// Every five minutes. A site that does not answer holds its worker for some seconds, and the checks of
/// all sites need the same workers.
const AT_ONCE: u64 = 20;

pub async fn refresh_due() -> laravel::Result<()> {
    let now = laravel::now();
    let cutoff = now.minus(23.hours()).timestamp();
    let sites = Site::for_work()
        .filter(Site::status.is_in([SiteStatus::Up, SiteStatus::Down]))
        .filter(Site::current_release_id.is_not_null() & Site::removing_at.is_null())
        .doesnt_have_where(Site::favicon, SiteFavicon::checked_at.ge(cutoff))
        .limit(AT_ONCE)
        .get()
        .await?;
    for site in sites {
        // Before the job, so that no copies of it pile up while the workers are away.
        let rows = row!([SiteFavicon {
            site_id: site.id,
            checked_at: now.timestamp()
        }]);
        SiteFavicon::upsert(rows, [SiteFavicon::site_id], [SiteFavicon::checked_at]).await?;
        FetchFavicon { site_id: site.id }.dispatch().await?;
    }
    Ok(())
}

pub async fn fetch(site: &Site, resolver: &Resolver) -> laravel::Result<()> {
    if site.removing() || site.current_release_id.is_none() {
        return Ok(());
    }
    let result = discover(&site.domain, resolver).await;
    db::transaction(async |_| {
        // A removal can finish while the network requests are in flight.
        let current = Site::for_work()
            .filter(Site::id.eq(site.id) & Site::domain.eq(&site.domain))
            .filter(Site::removing_at.is_null() & Site::current_release_id.is_not_null())
            .lock_for_update()
            .value(Site::id)
            .await?;
        if let Some(site_id) = current {
            store(site_id, result).await?;
        }
        Ok(())
    })
    .await
}

pub struct Icon {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
}

#[derive(Debug, thiserror::Error)]
#[error("The site could not be checked for a favicon.")]
pub struct TemporaryFailure;

async fn store(site_id: u64, result: Result<Option<Icon>, TemporaryFailure>) -> laravel::Result<()> {
    let checked_at = laravel::now().timestamp();
    let Ok(icon) = result else {
        let rows = row!([SiteFavicon { site_id, checked_at }]);
        SiteFavicon::upsert(rows, [SiteFavicon::site_id], [SiteFavicon::checked_at]).await?;
        return Ok(());
    };

    let version = icon.as_ref().map(|icon| hex::encode(&Sha256::digest(&icon.bytes)[..8]));
    let rows = row!([SiteFavicon {
        site_id,
        checked_at,
        version,
        content_type: icon.as_ref().map(|icon| icon.content_type.to_owned()),
        bytes: icon.map(|icon| icon.bytes),
    }]);
    SiteFavicon::upsert(
        rows,
        [SiteFavicon::site_id],
        (
            SiteFavicon::checked_at,
            SiteFavicon::version,
            SiteFavicon::content_type,
            SiteFavicon::bytes,
        ),
    )
    .await?;
    Ok(())
}

pub async fn discover(domain: &str, resolver: &Resolver) -> Result<Option<Icon>, TemporaryFailure> {
    if sokmo_engine::target::validate_domain(domain).is_err() {
        return Ok(None);
    }
    let Ok(page) = Url::parse(&format!("https://{domain}/")) else {
        return Ok(None);
    };
    let host = match timeout(TIMEOUT, resolver.resolve(&page)).await {
        Ok(Ok(host)) => host,
        Ok(Err(ResolveError::Blocked)) => return Ok(None),
        _ => return Err(TemporaryFailure),
    };

    let mut fallback = page.clone();
    fallback.set_path("/favicon.ico");
    if let Some(html) = get(&host, &page, Body::Page).await?
        && let Some(url) = icon_link(&page, &html)
        && url != fallback
        && let Some(icon) = image(&host, &url).await?
    {
        return Ok(Some(icon));
    }

    image(&host, &fallback).await
}

async fn image(host: &PublicHost, url: &Url) -> Result<Option<Icon>, TemporaryFailure> {
    let Some(bytes) = get(host, url, Body::Image).await? else {
        return Ok(None);
    };
    Ok(content_type(&bytes).map(|content_type| Icon { bytes, content_type }))
}

enum Body {
    Page,
    Image,
}

async fn get(host: &PublicHost, url: &Url, body: Body) -> Result<Option<Vec<u8>>, TemporaryFailure> {
    // The streaming client's own timeout resets for each chunk.
    timeout(TIMEOUT, async {
        let response = host
            .pin(client::get(url.as_str()), Instant::now() + TIMEOUT)
            .redact_url()
            .header("accept-encoding", "identity")
            .configure_transport(|transport| transport.no_proxy().redirect(reqwest::redirect::Policy::none()))
            .stream()
            .await
            .map_err(|_| TemporaryFailure)?;
        if response.server_error() || matches!(response.status().as_u16(), 408 | 429) {
            return Err(TemporaryFailure);
        }
        if !response.successful() {
            return Ok(None);
        }

        read_body(response, body).await
    })
    .await
    .map_err(|_| TemporaryFailure)?
}

async fn read_body(response: client::StreamedResponse, body: Body) -> Result<Option<Vec<u8>>, TemporaryFailure> {
    let mut chunks = response.chunks();
    let mut bytes = Vec::new();
    while let Some(chunk) = chunks.try_next().await.map_err(|_| TemporaryFailure)? {
        match body {
            Body::Page if chunk.len() >= HTML_LIMIT - bytes.len() => {
                bytes.extend_from_slice(&chunk[..HTML_LIMIT - bytes.len()]);
                break;
            }
            Body::Image if chunk.len() > IMAGE_LIMIT - bytes.len() => return Ok(None),
            _ => bytes.extend_from_slice(&chunk),
        }
    }
    Ok(Some(bytes))
}

fn content_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', 13, 10, 26, 10, ..] => Some("image/png"),
        [0, 0, 1, 0, ..] => Some("image/x-icon"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        _ => None,
    }
}

fn icon_link(page: &Url, html: &[u8]) -> Option<Url> {
    let html = String::from_utf8_lossy(html);
    let mut first = None;
    for tag in html.split('<').skip(1) {
        let Some((tag, _)) = tag.split_once('>') else { continue };
        let Some((name, attrs)) = tag.split_once(char::is_whitespace) else {
            continue;
        };
        if !name.eq_ignore_ascii_case("link") {
            continue;
        }
        let Some((url, preferred)) = link(page, attrs) else {
            continue;
        };
        if preferred {
            return Some(url);
        }
        first.get_or_insert(url);
    }
    first
}

fn link(page: &Url, mut attrs: &str) -> Option<(Url, bool)> {
    let (mut rel, mut href, mut kind) = ("", "", "");
    attrs = attrs.trim();
    while !attrs.is_empty() {
        let (name, value, rest) = attribute(attrs)?;
        match name.to_ascii_lowercase().as_str() {
            "rel" => rel = value,
            "href" => href = value.trim(),
            "type" => kind = value,
            _ => {}
        }
        attrs = rest.trim_start();
    }
    if href.is_empty()
        || !rel
            .split_ascii_whitespace()
            .any(|token| token.eq_ignore_ascii_case("icon"))
    {
        return None;
    }
    let url = icon_url(page, href)?;
    let path = url.path().to_ascii_lowercase();
    let kind = kind.trim().to_ascii_lowercase();
    if path.ends_with(".svg") || path.ends_with(".svgz") || kind.starts_with("image/svg") {
        return None;
    }
    let preferred =
        path.ends_with(".png") || path.ends_with(".ico") || matches!(kind.as_str(), "image/png" | "image/x-icon");
    Some((url, preferred))
}

fn icon_url(page: &Url, href: &str) -> Option<Url> {
    let mut url = page.join(&href.replace("&amp;", "&")).ok()?;
    if url.scheme() != "https"
        || url.host() != page.host()
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    url.set_fragment(None);
    Some(url)
}

fn attribute(attrs: &str) -> Option<(&str, &str, &str)> {
    let end = attrs
        .find(|c: char| c.is_ascii_whitespace() || c == '=')
        .unwrap_or(attrs.len());
    let (name, rest) = attrs.split_at(end);
    let Some(value) = rest.trim_start().strip_prefix('=') else {
        return Some((name, "", rest));
    };
    let value = value.trim_start();
    let (value, rest) = match value.chars().next()? {
        quote @ ('"' | '\'') => value[1..].split_once(quote)?,
        _ => value.split_at(value.find(char::is_whitespace).unwrap_or(value.len())),
    };
    Some((name, value, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_only_supported_signatures() {
        for (bytes, expected) in [
            (b"\x89PNG\r\n\x1a\n".as_slice(), "image/png"),
            (b"\0\0\x01\0", "image/x-icon"),
            (b"GIF87a", "image/gif"),
            (b"GIF89a", "image/gif"),
            (b"RIFF1234WEBP", "image/webp"),
            (b"\xff\xd8\xff", "image/jpeg"),
        ] {
            assert_eq!(content_type(bytes), Some(expected));
            assert_eq!(content_type(&bytes[..bytes.len() - 1]), None);
        }
        assert_eq!(content_type(b"<svg/>"), None);
    }

    #[test]
    fn incomplete_tags_and_invalid_utf8_are_safe() {
        let page = Url::parse("https://site.test/").unwrap();
        let html = b"\xff<link data-name=\xE2\x82\xAC href='image.png' rel=icon>";
        for end in 0..html.len() {
            assert!(icon_link(&page, &html[..end]).is_none());
        }
        assert_eq!(icon_link(&page, html).unwrap().path(), "/image.png");
    }

    #[test]
    fn only_links_on_the_https_origin_without_credentials_are_usable() {
        let page = Url::parse("https://site.test/").unwrap();
        for href in [
            "http://site.test/path",
            "https://site.test:444/path",
            "//other.test/path",
            "https://user@site.test/path",
            "https://:password@site.test/path",
            "blob:https://site.test/path",
            "data:image/png,abc",
            "/icon.SVG?q=1",
        ] {
            let html = format!("<link rel=icon href='{href}'>");
            assert!(icon_link(&page, html.as_bytes()).is_none(), "{href}");
        }
    }
}
