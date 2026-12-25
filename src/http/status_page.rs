//! The public side of a status page: its HTML, JSON, badge and images. The first three are made from
//! one [`Report`] and kept in memory for a short time, so many visitors cost one build.

pub mod domain;
mod view;

use base64ct::{Base64, Encoding};
use laravel::cache::{self, LockTimeout};
use laravel::prelude::*;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::actions::status_pages::{self, Look};
use crate::actions::status_report::{self, Report};
use crate::http::handlers::status;
use crate::models::{ImageKind, StatusPage, StatusPageImage};

pub use view::{PERIOD_DAYS, PERIODS, Picture, preview};

/// How old a public page can be, in seconds. Browsers and proxies keep it as long.
pub const FRESH_SECONDS: i64 = 20;

/// The history page shows this many incidents.
const HISTORY_SHOWN: usize = 100;

/// Where a visitor opens the page. The links in it stay on that address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// `/status/{slug}` on the panel.
    Panel,
    /// The root of the page's own domain.
    Own,
}

/// The paths of a page and what belongs to it, for the visitor's browser.
#[derive(Clone, Debug, Serialize)]
struct Links {
    home: String,
    history: String,
    json: String,
    #[serde(skip)]
    images: String,
}

impl Links {
    fn new(place: Place, slug: &str) -> Self {
        match place {
            Place::Panel => Self {
                home: format!("/status/{slug}"),
                history: format!("/status/{slug}/history"),
                json: format!("/status/{slug}.json"),
                images: format!("/status/{slug}/images"),
            },
            Place::Own => Self {
                home: "/".to_owned(),
                history: "/history".to_owned(),
                json: "/status.json".to_owned(),
                images: "/images".to_owned(),
            },
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Published {
    id: u64,
    /// The address visitors use now, when it is not on the panel.
    pub moved_to: Option<String>,
    /// The newest period, then the earlier ones.
    html: Vec<String>,
    pub json: String,
    pub badge: String,
    pub indexable: bool,
    /// What the security policy allows for the page's own colours.
    pub style: Option<String>,
    past_incidents: bool,
    images: Vec<String>,
}

impl Published {
    /// The page for the period that ends `ago` days ago. An address nobody made shows the newest one.
    pub fn html(&self, ago: Option<&str>) -> &str {
        let period = PERIODS.iter().position(|days| ago == Some(days.to_string().as_str()));
        self.html
            .get(period.unwrap_or_default())
            .or(self.html.first())
            .map_or("", String::as_str)
    }
}

fn key(slug: &str, place: Place) -> String {
    format!("status-page:{place:?}:{slug}")
}

fn history_key(slug: &str, place: Place) -> String {
    format!("status-page-history:{place:?}:{slug}")
}

fn domain_key(domain: &str) -> String {
    format!("status-page-domain:{domain}")
}

/// The slug of the published page whose own domain this is.
pub async fn at_domain(domain: &str) -> laravel::Result<Option<String>> {
    let store = cache::store("memory")?;
    let key = domain_key(domain);
    if let Some(kept) = store.get::<String>(&key).await? {
        return Ok(Some(kept));
    }
    let slug = StatusPage::query()
        .filter(StatusPage::domain.eq(domain) & StatusPage::published.eq(true))
        .value(StatusPage::slug)
        .await?;
    // Names without a page are not kept: anybody can send as many as they like.
    if let Some(slug) = &slug {
        store.put(&key, slug, FRESH_SECONDS.seconds()).await?;
    }
    Ok(slug)
}

/// What `make` gives, kept for [`FRESH_SECONDS`]. One visitor makes it; the others wait.
async fn fresh<T: Serialize + DeserializeOwned>(
    key: &str,
    make: impl AsyncFnOnce() -> laravel::Result<T>,
) -> laravel::Result<T> {
    // The default store can be the database; this one asks nobody.
    let store = cache::store("memory")?;
    if let Some(kept) = store.get::<T>(key).await? {
        return Ok(kept);
    }
    let made = store
        .lock(&format!("{key}:build"), 10.seconds())
        .block(5.seconds())
        .get(async || {
            if let Some(kept) = store.get::<T>(key).await? {
                return Ok(kept);
            }
            let made = make().await?;
            store.put(key, &made, FRESH_SECONDS.seconds()).await?;
            Ok(made)
        })
        .await;
    match made {
        Err(error) if error.is::<LockTimeout>() => Err(laravel::abort(503).with_header("retry-after", "10")),
        made => made,
    }
}

/// The published page at `slug`, or `None` for one that is unknown or not published.
pub async fn published(slug: &str, place: Place) -> laravel::Result<Option<Published>> {
    let key = key(slug, place);
    if let Some(page) = cache::store("memory")?.get::<Published>(&key).await? {
        return Ok(Some(page));
    }
    let Some(found) = find(slug).await? else {
        return Ok(None);
    };
    Ok(Some(fresh(&key, async || build(&found, place).await).await?))
}

async fn find(slug: &str) -> laravel::Result<Option<StatusPage>> {
    StatusPage::first_where(StatusPage::slug.eq(slug) & StatusPage::published.eq(true)).await
}

async fn build(page: &StatusPage, place: Place) -> laravel::Result<Published> {
    let listed = status_pages::listed_on(&[page.id])
        .await?
        .remove(&page.id)
        .unwrap_or_default();
    let report = Report::build(&page.name, &listed).await?;
    let look = Look::from(page);
    let links = Links::new(place, &page.slug);
    let pictures = pictures(page, &links).await?;
    let rendered = view::show(&report, &look, &pictures, &links, page.indexable)?;
    Ok(Published {
        id: page.id,
        moved_to: page.own_address().filter(|_| place == Place::Panel),
        html: rendered.html,
        json: serde_json::to_string(&report)?,
        badge: view::badge(&report)?,
        indexable: page.indexable,
        style: rendered.style.as_deref().map(allowed),
        past_incidents: page.show_past_incidents,
        images: pictures.into_iter().map(|picture| picture.version).collect(),
    })
}

/// A page's style as the security policy names it.
fn allowed(style: &str) -> String {
    format!("'sha256-{}'", Base64::encode_string(&Sha256::digest(style)))
}

async fn pictures(page: &StatusPage, links: &Links) -> laravel::Result<Vec<Picture>> {
    Ok(status_pages::images(page.id)
        .await?
        .into_iter()
        .map(|image| Picture {
            kind: image.kind,
            src: Some(format!("{}/{}.png", links.images, image.version)),
            version: image.version,
            width: image.width,
            height: image.height,
            clear_on_light: image.clear_on_light,
            clear_on_dark: image.clear_on_dark,
        })
        .collect())
}

/// Every incident that is still kept, by month. `None` when the page has none to show.
pub async fn history(slug: &str, place: Place) -> laravel::Result<Option<Published>> {
    let Some(page) = published(slug, place).await?.filter(|page| page.past_incidents) else {
        return Ok(None);
    };
    let made = fresh(&history_key(slug, place), async || {
        let Some(found) = find(slug).await? else {
            return Ok(None);
        };
        let listed = status_pages::listed_on(&[found.id])
            .await?
            .remove(&found.id)
            .unwrap_or_default();
        let incidents = status_report::incidents(&listed, HISTORY_SHOWN as u64 + 1).await?;
        let links = Links::new(place, slug);
        let pictures = pictures(&found, &links).await?;
        view::history(&found, incidents, listed.len(), &Look::from(&found), &pictures, &links).map(Some)
    })
    .await?;
    Ok(made.map(|html| Published {
        html: vec![html],
        ..page
    }))
}

/// How many pictures stay in memory: those of 20 pages. The database has the others.
const IMAGE_PLACES: u64 = 60;

fn image_place(page: u64, place: usize) -> u64 {
    page.wrapping_mul(3).wrapping_add(place as u64) % IMAGE_PLACES
}

/// A PNG the published page uses now. An older version is as unknown as a wrong one.
pub async fn image(slug: &str, version: &str, place: Place) -> laravel::Result<Option<Vec<u8>>> {
    let Some(page) = published(slug, place).await? else {
        return Ok(None);
    };
    let Some(place) = page.images.iter().position(|known| known == version) else {
        return Ok(None);
    };
    let store = cache::store("memory")?;
    // A new picture takes the place of the old one, and there are only so many places.
    let key = format!("status-page-image:{}", image_place(page.id, place));
    if let Some((id, known, kept)) = store.get::<(u64, String, String)>(&key).await?
        && id == page.id
        && known == version
    {
        return Ok(Base64::decode_vec(&kept).ok());
    }
    let bytes = StatusPageImage::query()
        .filter(StatusPageImage::status_page_id.eq(page.id) & StatusPageImage::version.eq(version))
        .value(StatusPageImage::bytes)
        .await?;
    if let Some(bytes) = &bytes {
        let kept = (page.id, version, Base64::encode_string(bytes));
        store.put(&key, &kept, 10.minutes()).await?;
    }
    Ok(bytes)
}

/// The page's address, for people and programs outside.
pub fn url(page: &StatusPage) -> laravel::Result<String> {
    match page.own_address() {
        Some(address) => Ok(address),
        None => Ok(route!(status::show, &page.slug)?),
    }
}

pub fn json_url(page: &StatusPage) -> laravel::Result<String> {
    match page.own_address() {
        Some(address) => Ok(format!("{address}/status.json")),
        None => Ok(format!("{}.json", route!(status::show, &page.slug)?)),
    }
}

pub fn badge_url(page: &StatusPage) -> laravel::Result<String> {
    match page.own_address() {
        Some(address) => Ok(format!("{address}/badge.svg")),
        None => Ok(route!(status::badge, &page.slug)?),
    }
}

/// After a change in the panel, so the public page does not lag behind it.
pub async fn forget(slug: &str, domain: Option<&str>) -> laravel::Result<()> {
    let store = cache::store("memory")?;
    for place in [Place::Panel, Place::Own] {
        store.forget(&key(slug, place)).await?;
        store.forget(&history_key(slug, place)).await?;
    }
    if let Some(domain) = domain {
        store.forget(&domain_key(domain)).await?;
    }
    Ok(())
}

/// The name of a kind of image in the panel's forms.
pub fn field(kind: ImageKind) -> &'static str {
    match kind {
        ImageKind::Logo => "logo",
        ImageKind::LogoDark => "logo_dark",
        ImageKind::Icon => "icon",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_have_so_many_places_and_those_of_a_page_have_their_own() {
        for page in (0..500).chain([u64::MAX]) {
            let mut places: Vec<u64> = (0..3).map(|place| image_place(page, place)).collect();
            assert!(places.iter().all(|place| *place < IMAGE_PLACES));
            places.dedup();
            assert_eq!(places.len(), 3);
        }
    }
}
