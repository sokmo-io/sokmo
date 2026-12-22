//! Incidents a member opens by hand. The checks open and close the others.

use laravel::inertia;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;

use crate::actions::incidents;
use crate::http::status_page;
use crate::models::{
    IncidentState, Site, SiteIncident, SiteIncidentPolicy, StatusPage, StatusPagePolicy, StatusPageSite, User,
};

#[laravel::input]
#[validate(authorize(StatusPagePolicy::open_incident, route("status_page")))]
pub struct NewIncident {
    site: Uuid,
    #[validate(required, max_length(120))]
    title: String,
    state: IncidentState,
    #[validate(required, max_length(2000), label = "note")]
    body: String,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    status_page: StatusPage,
    Valid(input): Valid<NewIncident>,
) -> laravel::Result<Redirect> {
    let site = Site::query()
        .filter(Site::team_id.eq(status_page.team_id) & Site::public_id.eq(input.site))
        .first()
        .await?;
    let on_page = match &site {
        Some(site) => {
            StatusPageSite::query()
                .filter(StatusPageSite::status_page_id.eq(status_page.id) & StatusPageSite::site_id.eq(site.id))
                .exists()
                .await?
        }
        None => false,
    };
    let Some(site) = site.filter(|_| on_page) else {
        invalid!(site => "Choose a site of this page.");
    };
    let incident = incidents::open(&user, &site, input.title.trim(), input.state, input.body.trim()).await?;
    forget_pages(&incident).await?;
    inertia::flash("success", "Opened the incident.")?;
    Ok(Redirect::back())
}

#[laravel::input]
#[validate(authorize(SiteIncidentPolicy::update, route))]
pub struct Title {
    #[validate(required, max_length(120))]
    title: String,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    incident: SiteIncident,
    Valid(input): Valid<Title>,
) -> laravel::Result<Redirect> {
    incidents::rename(&user, &incident, input.title.trim()).await?;
    forget_pages(&incident).await?;
    inertia::flash("success", "Saved the incident.")?;
    Ok(Redirect::back())
}

pub async fn destroy(Authenticated(user): Authenticated<User>, incident: SiteIncident) -> laravel::Result<Redirect> {
    user.authorize(SiteIncidentPolicy::update, &incident).await?;
    incidents::delete(&user, &incident).await?;
    forget_pages(&incident).await?;
    inertia::flash("success", "Deleted the incident.")?;
    Ok(Redirect::back())
}

/// An incident belongs to a site, so every page that lists the site shows it.
pub(super) async fn forget_pages(incident: &SiteIncident) -> laravel::Result<()> {
    let pages = StatusPageSite::query()
        .filter(StatusPageSite::site_id.eq(incident.site_id))
        .pluck(StatusPageSite::status_page_id)
        .await?;
    for slug in StatusPage::query()
        .filter(StatusPage::id.is_in(pages))
        .pluck(StatusPage::slug)
        .await?
    {
        status_page::forget(&slug, None).await?;
    }
    Ok(())
}
