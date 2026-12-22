//! Creating and changing status pages.

use std::collections::{HashMap, HashSet};

use laravel::db;
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::Serialize;

use crate::actions::status_report::Listed;
use crate::models::{AuditLog, Site, StatusPage, StatusPageSite, User};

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
}

/// The whole page as the form has it.
pub struct Draft {
    pub name: String,
    pub slug: String,
    pub indexable: bool,
    pub sites: Vec<SiteChoice>,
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
        });
    }
    Ok(listed)
}

/// The sites of saved pages, by page id and in their order.
pub async fn listed_on(page_ids: &[u64]) -> laravel::Result<HashMap<u64, Vec<Listed>>> {
    #[derive(db::FromRow)]
    struct Row {
        status_page_id: i64,
        site_id: i64,
        public_name: String,
        domain: Option<String>,
    }

    let ids: Vec<String> = page_ids.iter().map(ToString::to_string).collect();
    let ids = format!("{{{}}}", ids.join(","));
    let rows = db::query!(
        "SELECT p.status_page_id, p.site_id, p.public_name, CASE WHEN p.show_domain THEN s.domain END AS domain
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
            });
    }
    Ok(pages)
}

pub async fn create(user: &User, draft: &Draft) -> laravel::Result<StatusPage> {
    let sites = listed(user.current_team_id, &draft.sites).await?;
    Box::pin(db::transaction(async |_| {
        let page = create!(StatusPage {
            team_id: user.current_team_id,
            name: draft.name.trim(),
            slug: &draft.slug,
            indexable: draft.indexable,
        })
        .await?;
        save_sites(&page, &sites).await?;
        AuditLog::user(user, "status_page.create", &page.name, "succeeded", None).await?;
        Ok(page)
    }))
    .await
}

pub async fn change(user: &User, page: &mut StatusPage, draft: &Draft) -> laravel::Result<()> {
    let sites = listed(page.team_id, &draft.sites).await?;
    Box::pin(db::transaction(async |_| {
        update!(page {
            name: draft.name.trim(),
            slug: &draft.slug,
            indexable: draft.indexable,
        })
        .await?;
        StatusPageSite::query()
            .filter(StatusPageSite::status_page_id.eq(page.id))
            .delete()
            .await?;
        save_sites(page, &sites).await?;
        AuditLog::user(user, "status_page.update", &page.name, "succeeded", None).await?;
        Ok(())
    }))
    .await
}

async fn save_sites(page: &StatusPage, sites: &[Listed]) -> laravel::Result<()> {
    for (site, position) in sites.iter().zip(0..) {
        create!(StatusPageSite {
            status_page_id: page.id,
            site_id: site.site_id,
            public_name: &site.name,
            show_domain: site.domain.is_some(),
            position,
        })
        .await?;
    }
    Ok(())
}

pub async fn publish(user: &User, page: &mut StatusPage, published: bool) -> laravel::Result<()> {
    if page.published == published {
        return Ok(());
    }
    Box::pin(db::transaction(async |_| {
        update!(page { published }).await?;
        let action = if published {
            "status_page.publish"
        } else {
            "status_page.unpublish"
        };
        AuditLog::user(user, action, &page.name, "succeeded", None).await?;
        Ok(())
    }))
    .await
}

pub async fn delete(user: &User, page: StatusPage) -> laravel::Result<()> {
    Box::pin(db::transaction(async |_| {
        AuditLog::user(user, "status_page.delete", &page.name, "succeeded", None).await?;
        page.delete().await?;
        Ok(())
    }))
    .await
}
