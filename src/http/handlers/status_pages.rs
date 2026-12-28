//! The panel's side of status pages. Visitors get [`super::status`].

pub mod images;
pub mod previews;

use laravel::db;
use laravel::head::{self, Head};
use laravel::http::UploadedFile;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::{InvalidInput, invalid};
use serde::Serialize;

use crate::actions::status_domains::{self, DomainChoice};
use crate::actions::status_images::{self, Cleaned};
use crate::actions::status_pages::{self, Draft, Look, SiteChoice};
use crate::actions::status_report::{self, Progress, State};
use crate::http::handlers::status;
use crate::http::status_page;
use crate::http::status_page::domain::{self, DomainView};
use crate::models::{ImageKind, ImageVersion, IncidentState, Site, StatusPage, StatusPagePolicy, StatusPageSite, User};

#[derive(Serialize)]
struct PageRow {
    id: Uuid,
    name: String,
    url: String,
    published: bool,
    state: State,
    headline: String,
    sites: usize,
}

pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    user.authorize(StatusPagePolicy::view_any, ()).await?;

    let pages = StatusPage::query()
        .filter(StatusPage::team_id.eq(user.current_team_id))
        .order_by(StatusPage::name)
        .order_by(StatusPage::id)
        .get()
        .await?;
    let page_ids: Vec<u64> = pages.iter().map(|page| page.id).collect();
    let mut listed = status_pages::listed_on(&page_ids).await?;
    let mut site_ids: Vec<u64> = listed.values().flatten().map(|site| site.site_id).collect();
    site_ids.sort_unstable();
    site_ids.dedup();
    let states = status_report::states(&site_ids).await?;

    let pages = pages
        .into_iter()
        .map(|page| {
            let sites = listed.remove(&page.id).unwrap_or_default();
            let now: Vec<(&str, State)> = sites
                .iter()
                .map(|site| {
                    let state = states.get(&site.site_id).copied().unwrap_or(State::NoData);
                    (site.name.as_str(), state)
                })
                .collect();
            Ok(PageRow {
                id: page.public_id,
                url: status_page::url(&page)?,
                name: page.name,
                published: page.published,
                state: status_report::overall(&now),
                headline: status_report::headline(&now),
                sites: sites.len(),
            })
        })
        .collect::<laravel::Result<Vec<_>>>()?;
    let can_manage = user.can(StatusPagePolicy::create, ()).await?;
    let has_sites = Site::query()
        .filter(Site::team_id.eq(user.current_team_id))
        .exists()
        .await?;

    head::merge(Head::new().title("Status pages"));

    Ok(inertia::render(
        "StatusPages/Index",
        props! { pages, can_manage, has_sites },
    ))
}

#[derive(db::FromRow, Serialize)]
struct SiteOption {
    id: Uuid,
    name: String,
    domain: String,
    project_id: Uuid,
    project: String,
    server_id: Uuid,
    server: String,
}

/// Every site of the team, project by project.
async fn site_options(team_id: u64) -> laravel::Result<Vec<SiteOption>> {
    let team_id = i64::try_from(team_id)?;
    db::query!(
        "SELECT s.public_id AS id, s.name, s.domain, p.public_id AS project_id, p.name AS project,
            h.public_id AS server_id, h.name AS server
         FROM sites s JOIN servers h ON h.id = s.server_id JOIN projects p ON p.id = s.project_id
         WHERE s.team_id = {team_id} ORDER BY lower(p.name), p.id, lower(h.name), h.id, s.domain"
    )
    .select_as::<SiteOption>()
    .await
}

/// Sites that came after the page was last saved, where the page shows most sites of their project or
/// server. They are never public by themselves. A page with one site is about that site, and a page
/// with a few of many was picked by hand, so nothing is offered there.
async fn new_sites(page: &StatusPage) -> laravel::Result<Vec<SiteOption>> {
    let page_id = i64::try_from(page.id)?;
    let team_id = i64::try_from(page.team_id)?;
    let saved = page.updated_at;
    db::query!(
        "WITH known AS (
            SELECT s.server_id, s.project_id, l.id IS NOT NULL AS listed
            FROM sites s
            LEFT JOIN status_page_sites l ON l.site_id = s.id AND l.status_page_id = {page_id}
            WHERE s.team_id = {team_id} AND (s.created_at <= {saved} OR l.id IS NOT NULL)
         )
         SELECT s.public_id AS id, s.name, s.domain, p.public_id AS project_id, p.name AS project,
            h.public_id AS server_id, h.name AS server
         FROM sites s JOIN servers h ON h.id = s.server_id JOIN projects p ON p.id = s.project_id
         WHERE s.team_id = {team_id} AND s.created_at > {saved}
            AND NOT EXISTS (SELECT 1 FROM status_page_sites l WHERE l.status_page_id = {page_id} AND l.site_id = s.id)
            AND (SELECT count(*) FROM known WHERE listed) > 1
            AND (EXISTS (SELECT 1 FROM known WHERE project_id = p.id HAVING count(*) FILTER (WHERE listed) * 2 > count(*))
                OR EXISTS (SELECT 1 FROM known WHERE server_id = h.id HAVING count(*) FILTER (WHERE listed) * 2 > count(*)))
         ORDER BY s.domain"
    )
    .select_as::<SiteOption>()
    .await
}

/// The address before the slug, as visitors will see it.
fn address() -> laravel::Result<String> {
    let mut url = route!(status::show, "-")?;
    url.pop();
    Ok(url)
}

#[laravel::query]
pub struct Start {
    /// The project whose sites are chosen already.
    project: Option<Uuid>,
    /// The server whose sites are chosen already.
    server: Option<Uuid>,
    /// The one site that is chosen already.
    site: Option<Uuid>,
}

pub async fn create(Authenticated(user): Authenticated<User>, Query(start): Query<Start>) -> laravel::Result<Page> {
    user.authorize(StatusPagePolicy::create, ()).await?;
    head::merge(Head::new().title("Add a status page"));

    let sites = site_options(user.current_team_id).await?;
    let chosen: Vec<Uuid> = sites
        .iter()
        .filter(|site| {
            sites.len() == 1
                || start.project == Some(site.project_id)
                || start.server == Some(site.server_id)
                || start.site == Some(site.id)
        })
        .map(|site| site.id)
        .collect();
    Ok(inertia::render(
        "StatusPages/Create",
        props! {
            slug => StatusPage::random_slug(),
            sites,
            chosen,
        },
    ))
}

#[laravel::input]
#[validate(authenticated)]
pub struct PageInput {
    #[validate(required, max_length(80))]
    pub name: String,
    #[validate(
        required.message("Give the page an address."),
        min_length(3).message("Use at least 3 characters."),
        max_length(64).message("Use at most 64 characters."),
        regex(r"\A[a-z0-9]+(-[a-z0-9]+)*\z").message("Use small letters, numbers and single dashes."),
    )]
    pub slug: String,
    #[serde(default)]
    pub indexable: bool,
    #[validate(
        required.message("Choose at least one site."),
        max_items(50).message("A page can list at most 50 sites."),
    )]
    pub sites: Vec<SiteChoice>,
    pub look: Option<Look>,
    pub domain: Option<DomainChoice>,
    #[validate(max_kilobytes(1_024).message("Choose a picture of at most 1 MB."))]
    pub logo: Option<UploadedFile>,
    #[validate(max_kilobytes(1_024).message("Choose a picture of at most 1 MB."))]
    pub logo_dark: Option<UploadedFile>,
    #[validate(max_kilobytes(1_024).message("Choose a picture of at most 1 MB."))]
    pub icon: Option<UploadedFile>,
    #[serde(default)]
    pub remove_images: Vec<ImageKind>,
    /// Makes a draft public with the same press that saves it.
    #[serde(default)]
    pub publish: bool,
}

impl PageInput {
    async fn draft(self, team_id: u64, except: Option<u64>) -> laravel::Result<Draft> {
        let taken = StatusPage::query()
            .filter(StatusPage::slug.eq(&self.slug))
            .filter(StatusPage::id.ne(except.unwrap_or_default()))
            .exists()
            .await?;
        if taken {
            invalid!(slug => "This address is already in use.");
        }
        if let Some(domain) = self.domain.as_ref().and_then(|domain| domain.name.as_deref()) {
            status_domains::check_name(except, team_id, domain).await?;
        }
        let look = self.look.map(Look::check).transpose()?;
        let images = cleaned([
            (ImageKind::Logo, self.logo),
            (ImageKind::LogoDark, self.logo_dark),
            (ImageKind::Icon, self.icon),
        ])
        .await?;
        Ok(Draft {
            name: self.name,
            slug: self.slug,
            indexable: self.indexable,
            sites: self.sites,
            look,
            images,
            remove_images: self.remove_images,
            domain: self.domain,
        })
    }
}

/// New pictures from the uploads. What the browser sent is never kept.
async fn cleaned(
    uploads: impl IntoIterator<Item = (ImageKind, Option<UploadedFile>)>,
) -> laravel::Result<Vec<(ImageKind, Cleaned)>> {
    let mut images = Vec::new();
    let mut errors = InvalidInput::new();
    for (kind, upload) in uploads {
        let Some(upload) = upload else { continue };
        match status_images::clean(kind, upload.bytes().await?.to_vec()).await? {
            Ok(image) => images.push((kind, image)),
            Err(refused) => {
                errors.add(status_page::field(kind), refused.to_string());
            }
        }
    }
    if errors.is_empty() {
        Ok(images)
    } else {
        Err(errors.into())
    }
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<PageInput>,
) -> laravel::Result<Redirect> {
    user.authorize(StatusPagePolicy::create, ()).await?;
    let page = status_pages::create(&user, &input.draft(user.current_team_id, None).await?).await?;
    inertia::flash(
        "success",
        format!("Created {}. Change what you like, then publish it.", page.name),
    )?;
    Ok(redirect!(edit, page))
}

#[derive(Serialize)]
struct PageView {
    id: Uuid,
    name: String,
    url: String,
    json_url: String,
    badge_url: String,
    domain: Option<DomainView>,
    published: bool,
    indexable: bool,
    state: State,
    headline: String,
    sites: Vec<SiteView>,
}

#[derive(Serialize)]
struct SiteView {
    id: Uuid,
    name: String,
    domain: String,
    show_domain: bool,
    state: State,
    uptime_percent: Option<f64>,
}

#[derive(Serialize)]
struct IncidentView {
    id: Uuid,
    site_id: Option<Uuid>,
    site: String,
    title: String,
    automatic: bool,
    state: Progress,
    started_at: Timestamp,
    ended_at: Option<Timestamp>,
    duration: String,
    notes: Vec<NoteView>,
}

#[derive(Serialize)]
struct NoteView {
    id: Uuid,
    state: IncidentState,
    body: String,
    author: String,
    created_at: Timestamp,
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    status_page: StatusPage,
    request: Request,
) -> laravel::Result<Page> {
    if let Some(page) = super::team_switches::offer(&user, status_page.team_id, &request).await? {
        return Ok(page);
    }
    user.authorize(StatusPagePolicy::view, &status_page).await?;

    let chosen = StatusPageSite::query()
        .filter(StatusPageSite::status_page_id.eq(status_page.id))
        .order_by(StatusPageSite::position)
        .get()
        .await?;
    let ids: Vec<u64> = chosen.iter().map(|site| site.site_id).collect();
    let mut found: std::collections::HashMap<u64, (Uuid, String)> = Site::query()
        .filter(Site::id.is_in(&ids))
        .get()
        .await?
        .into_iter()
        .map(|site| (site.id, (site.public_id, site.domain)))
        .collect();
    let states = status_report::states(&ids).await?;
    let mut uptime = status_report::uptime_days(&ids).await?;
    let incidents = incident_views(&ids, &chosen, &found).await?;
    let sites: Vec<SiteView> = chosen
        .into_iter()
        .filter_map(|site| {
            let (id, domain) = found.remove(&site.site_id)?;
            Some(SiteView {
                id,
                domain,
                name: site.public_name,
                show_domain: site.show_domain,
                state: states.get(&site.site_id).copied().unwrap_or(State::NoData),
                uptime_percent: uptime.remove(&site.site_id).and_then(|(percent, _)| percent),
            })
        })
        .collect();
    let states: Vec<(&str, State)> = sites.iter().map(|site| (site.name.as_str(), site.state)).collect();

    let can_manage = user.can(StatusPagePolicy::update, &status_page).await?;
    let can_deploy = user.can(StatusPagePolicy::open_incident, &status_page).await?;
    head::merge(Head::new().title(&status_page.name));

    let new_sites = if can_manage {
        new_sites(&status_page).await?
    } else {
        Vec::new()
    };
    let page = PageView {
        id: status_page.public_id,
        url: status_page::url(&status_page)?,
        json_url: status_page::json_url(&status_page)?,
        badge_url: status_page::badge_url(&status_page)?,
        domain: DomainView::new(&status_page).await?,
        name: status_page.name,
        published: status_page.published,
        indexable: status_page.indexable,
        state: status_report::overall(&states),
        headline: status_report::headline(&states),
        sites,
    };
    let found = page.domain.is_some().then_some(status_page.domain_addresses.0);
    Ok(inertia::render(
        "StatusPages/Show",
        props! {
            page,
            incidents,
            new_sites,
            can_manage,
            can_deploy,
            record => inertia::defer(async move || match found {
                Some(found) => domain::record(found).await.map(Some),
                None => Ok(None),
            }),
        },
    ))
}

async fn incident_views(
    ids: &[u64],
    chosen: &[StatusPageSite],
    found: &std::collections::HashMap<u64, (Uuid, String)>,
) -> laravel::Result<Vec<IncidentView>> {
    let now = laravel::now().timestamp();

    Ok(status_report::history(ids, status_report::INCIDENTS_SHOWN)
        .await?
        .into_iter()
        .map(|told| {
            let site = chosen
                .iter()
                .find(|site| site.site_id == told.incident.site_id)
                .map_or("", |site| site.public_name.as_str());
            IncidentView {
                id: told.incident.public_id,
                site_id: found.get(&told.incident.site_id).map(|(id, _)| *id),
                site: site.to_owned(),
                title: told.title(site, now),
                automatic: told.incident.automatic,
                state: told.progress(now),
                started_at: told.incident.started_at,
                ended_at: told.incident.ended_by(now),
                duration: status_report::duration(told.seconds(now)),
                notes: told
                    .notes
                    .into_iter()
                    .map(|note| NoteView {
                        id: note.public_id,
                        state: note.state,
                        body: note.body,
                        author: note.author_name,
                        created_at: note.created_at,
                    })
                    .collect(),
            }
        })
        .collect())
}

#[derive(Serialize)]
struct SavedPage {
    id: Uuid,
    name: String,
    slug: String,
    published: bool,
    indexable: bool,
    domain: SavedDomain,
    sites: Vec<SiteChoice>,
    look: Look,
    images: Vec<SavedImage>,
}

#[derive(Serialize)]
struct SavedDomain {
    name: Option<String>,
}

#[derive(Serialize)]
struct SavedImage {
    kind: ImageKind,
    src: String,
    width: i32,
    height: i32,
    clear_on_light: bool,
    clear_on_dark: bool,
}

impl SavedImage {
    fn new(page: Uuid, image: ImageVersion) -> laravel::Result<Self> {
        Ok(Self {
            kind: image.kind,
            src: route!(images::show, (page, format!("{}.png", image.version)))?,
            width: image.width,
            height: image.height,
            clear_on_light: image.clear_on_light,
            clear_on_dark: image.clear_on_dark,
        })
    }
}

pub async fn edit(Authenticated(user): Authenticated<User>, status_page: StatusPage) -> laravel::Result<Page> {
    user.authorize(StatusPagePolicy::update, &status_page).await?;
    let chosen = StatusPageSite::query()
        .filter(StatusPageSite::status_page_id.eq(status_page.id))
        .order_by(StatusPageSite::position)
        .get()
        .await?;
    let ids: Vec<u64> = chosen.iter().map(|site| site.site_id).collect();
    let public_ids: std::collections::HashMap<u64, Uuid> = Site::query()
        .filter(Site::id.is_in(ids))
        .get()
        .await?
        .into_iter()
        .map(|site| (site.id, site.public_id))
        .collect();
    let sites = chosen
        .into_iter()
        .filter_map(|site| {
            Some(SiteChoice {
                id: *public_ids.get(&site.site_id)?,
                name: site.public_name,
                show_domain: site.show_domain,
                group: site.group_name,
            })
        })
        .collect();
    let images = status_pages::images(status_page.id)
        .await?
        .into_iter()
        .map(|image| SavedImage::new(status_page.public_id, image))
        .collect::<laravel::Result<_>>()?;
    head::merge(Head::new().title(format!("Edit {}", status_page.name)));

    let team_id = status_page.team_id;
    let new_sites = new_sites(&status_page).await?;
    let domain_status = DomainView::new(&status_page).await?;
    let found = status_page.domain_addresses.0.clone();
    let page = SavedPage {
        look: Look::from(&status_page),
        images,
        id: status_page.public_id,
        name: status_page.name,
        slug: status_page.slug,
        published: status_page.published,
        indexable: status_page.indexable,
        domain: SavedDomain {
            name: status_page.domain,
        },
        sites,
    };
    Ok(inertia::render(
        "StatusPages/Edit",
        props! {
            page,
            domain_status,
            address => address()?,
            sites => site_options(team_id).await?,
            new_sites,
            record => inertia::defer(async move || domain::record(found).await),
        },
    ))
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut status_page: StatusPage,
    Valid(input): Valid<PageInput>,
) -> laravel::Result<Redirect> {
    user.authorize(StatusPagePolicy::update, &status_page).await?;
    let old = (status_page.slug.clone(), status_page.domain.clone());
    let publish = input.publish && !status_page.published;
    let draft = input.draft(status_page.team_id, Some(status_page.id)).await?;
    status_pages::change(&user, &mut status_page, &draft).await?;
    if publish {
        status_pages::publish(&user, &mut status_page, true).await?;
    }
    status_page::forget(&old.0, old.1.as_deref()).await?;
    status_page::forget(&status_page.slug, status_page.domain.as_deref()).await?;
    let done = if publish { "Published" } else { "Saved" };
    inertia::flash("success", format!("{done} {}.", status_page.name))?;
    Ok(redirect!(show, status_page))
}

pub async fn destroy(Authenticated(user): Authenticated<User>, status_page: StatusPage) -> laravel::Result<Redirect> {
    user.authorize(StatusPagePolicy::update, &status_page).await?;
    let (name, slug, domain) = (
        status_page.name.clone(),
        status_page.slug.clone(),
        status_page.domain.clone(),
    );
    status_pages::delete(&user, status_page).await?;
    status_page::forget(&slug, domain.as_deref()).await?;
    inertia::flash("success", format!("Deleted {name}."))?;
    Ok(redirect!(index))
}
