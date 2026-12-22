//! The public side of a status page: its HTML, JSON, badge and images. The first three are made from
//! one [`Report`] and kept in memory for a short time, so many visitors cost one build.

mod view;

use base64ct::{Base64, Encoding};
use laravel::cache::{self, LockTimeout};
use laravel::prelude::*;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::actions::status_pages::{self, Look};
use crate::actions::status_report::{self, Report};
use crate::models::{ImageKind, StatusPage, StatusPageImage};

pub use view::{PERIOD_DAYS, PERIODS, Picture, preview};

/// How old a public page can be, in seconds. Browsers and proxies keep it as long.
pub const FRESH_SECONDS: i64 = 20;

/// The history page shows this many incidents.
const HISTORY_SHOWN: usize = 100;

#[derive(Clone, Serialize, Deserialize)]
pub struct Published {
    id: u64,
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

fn key(slug: &str) -> String {
    format!("status-page:{slug}")
}

fn history_key(slug: &str) -> String {
    format!("status-page-history:{slug}")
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
pub async fn published(slug: &str) -> laravel::Result<Option<Published>> {
    let key = key(slug);
    if let Some(page) = cache::store("memory")?.get::<Published>(&key).await? {
        return Ok(Some(page));
    }
    let Some(found) = find(slug).await? else {
        return Ok(None);
    };
    Ok(Some(fresh(&key, async || build(&found).await).await?))
}

async fn find(slug: &str) -> laravel::Result<Option<StatusPage>> {
    StatusPage::first_where(StatusPage::slug.eq(slug) & StatusPage::published.eq(true)).await
}

async fn build(page: &StatusPage) -> laravel::Result<Published> {
    let listed = status_pages::listed_on(&[page.id])
        .await?
        .remove(&page.id)
        .unwrap_or_default();
    let report = Report::build(&page.name, &listed).await?;
    let look = Look::from(page);
    let pictures = pictures(page).await?;
    let rendered = view::show(&report, &look, &pictures, &page.slug, page.indexable)?;
    Ok(Published {
        id: page.id,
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

async fn pictures(page: &StatusPage) -> laravel::Result<Vec<Picture>> {
    Ok(status_pages::images(page.id)
        .await?
        .into_iter()
        .map(|image| Picture {
            kind: image.kind,
            src: Some(format!("/status/{}/images/{}.png", page.slug, image.version)),
            version: image.version,
            width: image.width,
            height: image.height,
            clear_on_light: image.clear_on_light,
            clear_on_dark: image.clear_on_dark,
        })
        .collect())
}

/// Every incident that is still kept, by month. `None` when the page has none to show.
pub async fn history(slug: &str) -> laravel::Result<Option<Published>> {
    let Some(page) = published(slug).await?.filter(|page| page.past_incidents) else {
        return Ok(None);
    };
    let made = fresh(&history_key(slug), async || {
        let Some(found) = find(slug).await? else {
            return Ok(None);
        };
        let listed = status_pages::listed_on(&[found.id])
            .await?
            .remove(&found.id)
            .unwrap_or_default();
        let incidents = status_report::incidents(&listed, HISTORY_SHOWN as u64 + 1).await?;
        let pictures = pictures(&found).await?;
        view::history(&found, incidents, listed.len(), &Look::from(&found), &pictures).map(Some)
    })
    .await?;
    Ok(made.map(|html| Published {
        html: vec![html],
        ..page
    }))
}

/// A PNG the published page uses now. An older version is as unknown as a wrong one.
pub async fn image(slug: &str, version: &str) -> laravel::Result<Option<Vec<u8>>> {
    let Some(page) = published(slug)
        .await?
        .filter(|page| page.images.iter().any(|known| known == version))
    else {
        return Ok(None);
    };
    let store = cache::store("memory")?;
    let key = format!("status-page-image:{}:{version}", page.id);
    if let Some(kept) = store.get::<String>(&key).await? {
        return Ok(Base64::decode_vec(&kept).ok());
    }
    let bytes = StatusPageImage::query()
        .filter(StatusPageImage::status_page_id.eq(page.id) & StatusPageImage::version.eq(version))
        .value(StatusPageImage::bytes)
        .await?;
    if let Some(bytes) = &bytes {
        store.put(&key, &Base64::encode_string(bytes), 10.minutes()).await?;
    }
    Ok(bytes)
}

/// After a change in the panel, so the public page does not lag behind it.
pub async fn forget(slug: &str) -> laravel::Result<()> {
    let store = cache::store("memory")?;
    store.forget(&key(slug)).await?;
    store.forget(&history_key(slug)).await?;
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
