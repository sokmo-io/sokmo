use laravel::container::Inject;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::actions::protection_seen::Answer;
use crate::actions::site_protection::{self, NewAllowance, Saved, Wish};
use crate::actions::team_members::role_of;
use crate::http::site_protection::{Filter, TeamProtection};
use crate::models::{Site, SitePolicy, SiteProtectionAllowance, Team, User};
use crate::services::remote::Remote;

/// The protection of every site of the team, to read.
pub async fn index(Authenticated(user): Authenticated<User>, Query(filter): Query<Filter>) -> laravel::Result<Page> {
    let team = Team::current(&user).await?;
    let may_manage = role_of(&user, team.id).await?.can_manage();
    let TeamProtection {
        counts,
        needs,
        held,
        sites,
        only,
    } = TeamProtection::load(team.id, may_manage, &filter).await?;
    head::merge(Head::new().title("Protection"));
    Ok(inertia::render(
        "Sites/Protection",
        props! { counts, needs, held, sites, only },
    ))
}

#[laravel::query]
pub struct SeenQuery {
    zone: Option<String>,
}

/// Who was refused. It has addresses of visitors, so only for whoever may change the site.
pub async fn show(
    Authenticated(user): Authenticated<User>,
    mut site: Site,
    remote: Inject<dyn Remote>,
    Query(query): Query<SeenQuery>,
) -> laravel::Result<Response> {
    user.authorize(SitePolicy::update, &site).await?;
    site.load(Site::server).await?;
    if !site_protection::supported(&site.server) {
        return Err(laravel::abort(404));
    }
    let answer = Box::pin(Answer::load(&*remote, &site, query.zone.as_deref())).await?;
    Ok(Json(answer).with_header("cache-control", "no-store"))
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    site: Site,
    remote: Inject<dyn Remote>,
    Valid(wish): Valid<Wish>,
) -> laravel::Result<Redirect> {
    let (mut site, saved) = Box::pin(site_protection::save(&user, &site, &*remote, &wish)).await?;
    let answer = back(&site, saved)?;
    site.load(Site::server).await?;
    // After Off its tab can be gone, when the server never heard of it.
    if site_protection::shown_mode(&site, &site.server).is_none() {
        return Ok(redirect!(super::sites::show, &site));
    }
    Ok(answer)
}

fn back(site: &Site, saved: Saved) -> laravel::Result<Redirect> {
    let (kind, words) = match saved {
        Saved::Same => ("success", "It is so already.".to_owned()),
        Saved::Kept => ("success", "Saved.".to_owned()),
        Saved::Later => ("success", "Saved. The setup of the site uses it.".to_owned()),
        Saved::Started => ("started", format!("Saved. Updating {} on its server.", site.domain)),
    };
    inertia::flash(kind, words)?;
    Ok(redirect!(super::sites::show, site, "protection"))
}

/// What the checks let through.
pub mod allowed {
    use super::*;

    pub async fn store(
        Authenticated(user): Authenticated<User>,
        site: Site,
        Valid(new): Valid<NewAllowance>,
    ) -> laravel::Result<Redirect> {
        let (site, saved) = Box::pin(site_protection::allow(&user, &site, &new)).await?;
        back(&site, saved)
    }

    pub async fn destroy(
        Authenticated(user): Authenticated<User>,
        site: Site,
        allowance: SiteProtectionAllowance,
    ) -> laravel::Result<Redirect> {
        user.authorize(SitePolicy::update, &site).await?;
        if allowance.site_id != site.id {
            return Err(laravel::abort(404));
        }
        let (site, saved) = Box::pin(site_protection::undo(&user, &site, allowance.public_id)).await?;
        back(&site, saved)
    }
}
