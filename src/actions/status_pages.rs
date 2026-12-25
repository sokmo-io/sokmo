//! Creating and changing status pages.

use std::collections::{HashMap, HashSet};

use laravel::db;
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::{InvalidInput, invalid};
use serde::Serialize;
use url::Url;

use crate::actions::status_domains::{self, DomainChoice};
use crate::actions::status_images::Cleaned;
use crate::actions::status_report::Listed;
use crate::models::{
    AuditLog, ImageKind, ImageVersion, PageLayout, PageLink, PageTheme, Site, StatusPage, StatusPageImage,
    StatusPageSite, User,
};

/// A site as the form sends it, in the order visitors see.
#[laravel::input]
#[derive(Clone, Serialize)]
pub struct SiteChoice {
    #[validate(required)]
    pub id: Uuid,
    #[validate(required, max_length(60), label = "public name")]
    pub name: String,
    #[serde(default)]
    pub show_domain: bool,
    #[validate(max_length(40))]
    pub group: Option<String>,
}

/// How a page looks, without its images.
#[laravel::input]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Look {
    pub layout: PageLayout,
    pub theme: PageTheme,
    #[validate(regex(r"\A#[0-9a-fA-F]{6}\z").message("Write the colour as # and six digits, such as #0b5394."))]
    pub accent: Option<String>,
    #[validate(max_length(200), label = "short text")]
    pub intro: Option<String>,
    #[serde(default)]
    #[validate(max_items(5).message("A page can have at most 5 links."))]
    pub links: Vec<PageLink>,
    pub show_bars: bool,
    pub show_uptime: bool,
    pub show_past_incidents: bool,
}

impl From<&StatusPage> for Look {
    fn from(page: &StatusPage) -> Self {
        Self {
            layout: page.layout,
            theme: page.theme,
            accent: page.accent.clone(),
            intro: page.intro.clone(),
            links: page.links.0.clone(),
            show_bars: page.show_bars,
            show_uptime: page.show_uptime,
            show_past_incidents: page.show_past_incidents,
        }
    }
}

impl Look {
    /// Writes every link the way a browser reads it, and refuses the ones that are not a web address.
    pub fn check(mut self) -> laravel::Result<Self> {
        let mut errors = InvalidInput::default();
        for (link, index) in self.links.iter_mut().zip(0..) {
            match web_address(&link.url) {
                Ok(url) => link.url = url,
                Err(why) => {
                    errors.add(format!("look.links.{index}.url"), why);
                }
            }
        }
        if !errors.is_empty() {
            return Err(errors.into());
        }
        self.accent = self.accent.map(|accent| accent.to_lowercase());
        Ok(self)
    }
}

/// A visitor follows these links, so nothing but a plain web page is allowed.
fn web_address(text: &str) -> Result<String, &'static str> {
    const START: &str = "Start the address with https:// or http://.";
    let url = Url::parse(text).map_err(|_| START)?;
    if !matches!(url.scheme(), "https" | "http") || !url.has_host() {
        return Err(START);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Leave the user name and password out of the address.");
    }
    Some(String::from(url))
        .filter(|url| url.len() <= 2_000)
        .ok_or("This address is too long.")
}

/// The whole page as the form has it.
pub struct Draft {
    pub name: String,
    pub slug: String,
    pub indexable: bool,
    pub sites: Vec<SiteChoice>,
    /// `None` leaves the look as it is.
    pub look: Option<Look>,
    pub images: Vec<(ImageKind, Cleaned)>,
    pub remove_images: Vec<ImageKind>,
    /// `None` leaves the page's own domain as it is.
    pub domain: Option<DomainChoice>,
}

impl Draft {
    async fn save_domain(&self, user: &User, page: &mut StatusPage) -> laravel::Result<()> {
        match &self.domain {
            Some(choice) => status_domains::change(user, page, choice.name.as_deref()).await,
            None => Ok(()),
        }
    }

    /// Somebody can take the domain between the check of the form and this save.
    async fn explain(&self, page_id: Option<u64>, team_id: u64, error: laravel::Error) -> laravel::Error {
        if db::is_unique_violation(&error)
            && let Some(domain) = self.domain.as_ref().and_then(|choice| choice.name.as_deref())
            && let Err(taken) = status_domains::check_name(page_id, team_id, domain).await
        {
            return taken;
        }
        error
    }
}

/// The chosen sites as a page lists them. A site of another team is refused like one that never existed.
pub async fn listed(team_id: u64, choices: &[SiteChoice]) -> laravel::Result<Vec<Listed>> {
    let ids: Vec<Uuid> = choices.iter().map(|choice| choice.id).collect();
    if ids.iter().collect::<HashSet<_>>().len() != ids.len() {
        invalid!(sites => "Each site can be on the page once.");
    }
    let sites: HashMap<Uuid, (u64, String)> = Site::query()
        .filter(Site::team_id.eq(team_id) & Site::public_id.is_in(ids))
        .get()
        .await?
        .into_iter()
        .map(|site| (site.public_id, (site.id, site.domain)))
        .collect();

    let mut listed = Vec::with_capacity(choices.len());
    for choice in choices {
        let Some((site_id, domain)) = sites.get(&choice.id) else {
            invalid!(sites => "Choose sites of this team.");
        };
        listed.push(Listed {
            site_id: *site_id,
            name: choice.name.trim().to_owned(),
            domain: choice.show_domain.then(|| domain.clone()),
            group: choice
                .group
                .as_deref()
                .map(str::trim)
                .filter(|group| !group.is_empty())
                .map(ToOwned::to_owned),
        });
    }
    Ok(together(listed))
}

/// The sites of one group next to each other, where the first of them stands.
fn together(sites: Vec<Listed>) -> Vec<Listed> {
    let mut groups: Vec<Vec<Listed>> = Vec::new();
    for site in sites {
        match groups.iter_mut().find(|group| group[0].group == site.group) {
            Some(group) => group.push(site),
            None => groups.push(vec![site]),
        }
    }
    groups.into_iter().flatten().collect()
}

/// The sites of saved pages, by page id and in their order.
pub async fn listed_on(page_ids: &[u64]) -> laravel::Result<HashMap<u64, Vec<Listed>>> {
    #[derive(db::FromRow)]
    struct Row {
        status_page_id: i64,
        site_id: i64,
        public_name: String,
        domain: Option<String>,
        group_name: Option<String>,
    }

    let ids: Vec<String> = page_ids.iter().map(ToString::to_string).collect();
    let ids = format!("{{{}}}", ids.join(","));
    let rows = db::query!(
        "SELECT p.status_page_id, p.site_id, p.public_name, p.group_name,
            CASE WHEN p.show_domain THEN s.domain END AS domain
         FROM status_page_sites p JOIN sites s ON s.id = p.site_id
         WHERE p.status_page_id = ANY({ids}::bigint[]) ORDER BY p.position, p.id"
    )
    .select_as::<Row>()
    .await?;

    let mut pages: HashMap<u64, Vec<Listed>> = HashMap::new();
    for row in rows {
        pages
            .entry(u64::try_from(row.status_page_id)?)
            .or_default()
            .push(Listed {
                site_id: u64::try_from(row.site_id)?,
                name: row.public_name,
                domain: row.domain,
                group: row.group_name,
            });
    }
    Ok(pages)
}

/// The images of a page, without their bytes.
pub async fn images(page_id: u64) -> laravel::Result<Vec<ImageVersion>> {
    ImageVersion::query()
        .filter(ImageVersion::status_page_id.eq(page_id))
        .order_by(ImageVersion::id)
        .get()
        .await
}

pub async fn create(user: &User, draft: &Draft) -> laravel::Result<StatusPage> {
    let sites = listed(user.current_team_id, &draft.sites).await?;
    let saved = Box::pin(db::transaction(async |_| {
        let mut page = create!(StatusPage {
            team_id: user.current_team_id,
            name: draft.name.trim(),
            slug: &draft.slug,
            indexable: draft.indexable,
        })
        .await?;
        save_sites(&page, &sites).await?;
        save_look(&mut page, draft).await?;
        AuditLog::user(user, "status_page.create", &page.name, "succeeded", None).await?;
        draft.save_domain(user, &mut page).await?;
        Ok(page)
    }))
    .await;
    match saved {
        Ok(page) => {
            status_domains::check_soon(&page).await;
            Ok(page)
        }
        Err(error) => Err(draft.explain(None, user.current_team_id, error).await),
    }
}

pub async fn change(user: &User, page: &mut StatusPage, draft: &Draft) -> laravel::Result<()> {
    let sites = listed(page.team_id, &draft.sites).await?;
    let domain = page.domain.clone();
    let saved = Box::pin(db::transaction(async |_| {
        update!(page {
            name: draft.name.trim(),
            slug: &draft.slug,
            indexable: draft.indexable,
            // Also when only the sites changed, or nothing: the sites that are new since now are
            // the ones this person has not seen.
            updated_at: laravel::now(),
        })
        .await?;
        StatusPageSite::query()
            .filter(StatusPageSite::status_page_id.eq(page.id))
            .delete()
            .await?;
        save_sites(page, &sites).await?;
        save_look(page, draft).await?;
        AuditLog::user(user, "status_page.update", &page.name, "succeeded", None).await?;
        draft.save_domain(user, page).await?;
        Ok(())
    }))
    .await;
    if let Err(error) = saved {
        return Err(draft.explain(Some(page.id), page.team_id, error).await);
    }
    if page.domain != domain {
        status_domains::check_soon(page).await;
    }
    Ok(())
}

async fn save_sites(page: &StatusPage, sites: &[Listed]) -> laravel::Result<()> {
    for (site, position) in sites.iter().zip(0..) {
        create!(StatusPageSite {
            status_page_id: page.id,
            site_id: site.site_id,
            public_name: &site.name,
            show_domain: site.domain.is_some(),
            group_name: site.group.as_deref(),
            position,
        })
        .await?;
    }
    Ok(())
}

async fn save_look(page: &mut StatusPage, draft: &Draft) -> laravel::Result<()> {
    if let Some(look) = &draft.look {
        update!(page {
            layout: look.layout,
            theme: look.theme,
            accent: look.accent.as_deref(),
            intro: look.intro.as_deref(),
            links: look.links.clone(),
            show_bars: look.show_bars,
            show_uptime: look.show_uptime,
            show_past_incidents: look.show_past_incidents,
        })
        .await?;
    }
    let mut old = draft.remove_images.clone();
    old.extend(draft.images.iter().map(|(kind, _)| *kind));
    StatusPageImage::query()
        .filter(StatusPageImage::status_page_id.eq(page.id) & StatusPageImage::kind.is_in(old))
        .delete()
        .await?;
    for (kind, image) in &draft.images {
        create!(StatusPageImage {
            status_page_id: page.id,
            kind: *kind,
            bytes: image.bytes.clone(),
            version: &image.version,
            width: i32::try_from(image.width)?,
            height: i32::try_from(image.height)?,
            clear_on_light: image.clear_on_light,
            clear_on_dark: image.clear_on_dark,
        })
        .await?;
    }
    Ok(())
}

/// A page that shows this site; the one about the fewest sites when there are more.
pub async fn of_site(site_id: u64) -> laravel::Result<Option<Uuid>> {
    let site_id = i64::try_from(site_id)?;
    db::query!(
        "SELECT p.public_id FROM status_pages p JOIN status_page_sites l ON l.status_page_id = p.id
         GROUP BY p.id HAVING bool_or(l.site_id = {site_id}) ORDER BY count(*), p.id LIMIT 1"
    )
    .scalar::<Uuid>()
    .await
}

/// A published page that shows this site; the one about the fewest sites when there are more.
pub async fn public_page_of_site(site_id: u64) -> laravel::Result<Option<Uuid>> {
    let site_id = i64::try_from(site_id)?;
    db::query!(
        "SELECT p.public_id FROM status_pages p JOIN status_page_sites l ON l.status_page_id = p.id
         WHERE p.published GROUP BY p.id HAVING bool_or(l.site_id = {site_id}) ORDER BY count(*), p.id LIMIT 1"
    )
    .scalar::<Uuid>()
    .await
}

pub async fn publish(user: &User, page: &mut StatusPage, published: bool) -> laravel::Result<()> {
    if page.published == published {
        return Ok(());
    }
    Box::pin(db::transaction(async |_| {
        update!(page {
            published,
            domain_checked_at: None::<Timestamp>,
            domain_https_since: None::<Timestamp>,
            domain_live_at: None::<Timestamp>,
            domain_unanswered_at: None::<Timestamp>,
        })
        .await?;
        let action = if published {
            "status_page.publish"
        } else {
            "status_page.unpublish"
        };
        AuditLog::user(user, action, &page.name, "succeeded", None).await?;
        Ok(())
    }))
    .await?;
    if published {
        status_domains::check_soon(page).await;
    }
    Ok(())
}

pub async fn delete(user: &User, page: StatusPage) -> laravel::Result<()> {
    Box::pin(db::transaction(async |_| {
        AuditLog::user(user, "status_page.delete", &page.name, "succeeded", None).await?;
        page.delete().await?;
        Ok(())
    }))
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_go_to_web_pages_only() {
        for (text, expected) in [
            ("https://example.com", "https://example.com/"),
            ("HTTP://Example.com/Help?a=1#b", "http://example.com/Help?a=1#b"),
            (
                "https://example.com/\"onclick=\"x",
                "https://example.com/%22onclick=%22x",
            ),
        ] {
            assert_eq!(web_address(text).as_deref(), Ok(expected));
        }
        for text in [
            "",
            "example.com",
            "/help",
            "//example.com",
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            " javascript:alert(1)",
            "java\nscript:alert(1)",
            "\u{1}javascript:alert(1)",
            "data:text/html,<script>",
            "mailto:help@example.com",
            "ftp://example.com",
            "https://",
            "https://shop@example.com",
            "https://shop:secret@example.com",
        ] {
            assert!(web_address(text).is_err(), "{text}");
        }
    }

    #[test]
    fn the_sites_of_a_group_stand_together() {
        let site = |site_id: u64, group: Option<&str>| Listed {
            site_id,
            name: String::new(),
            domain: None,
            group: group.map(str::to_owned),
        };
        let sites = together(vec![
            site(1, Some("Shop")),
            site(2, None),
            site(3, Some("API")),
            site(4, Some("Shop")),
            site(5, None),
        ]);
        let order: Vec<u64> = sites.iter().map(|site| site.site_id).collect();
        assert_eq!(order, [1, 4, 2, 5, 3]);
    }
}
