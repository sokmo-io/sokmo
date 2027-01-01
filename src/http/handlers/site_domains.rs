use laravel::inertia;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::actions::site_domains::{self, AppUrl, DomainCheck, Domains};
use crate::models::{DomainChangeState, DomainRole, Server, Site, SiteDomainChange, SitePolicy, User};
use crate::services::remote::Remote;
use crate::services::{dns, public_http};

#[derive(Serialize)]
struct Named {
    name: String,
    role: DomainRole,
}

#[derive(Serialize)]
struct LastChange {
    from: String,
    to: String,
    state: DomainChangeState,
    undo: bool,
    can_undo: bool,
    app_url: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    at: Timestamp,
}

/// The domains of a site for its Settings tab.
#[derive(Serialize)]
pub struct SiteDomains {
    others: Vec<Named>,
    app_url: AppUrl,
    /// The site's server cannot change the main domain before it has the agent.
    needs_agent: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    change: Option<LastChange>,
}

impl SiteDomains {
    pub async fn load(site: &Site) -> laravel::Result<Self> {
        let last = SiteDomainChange::latest(site.id)
            .await?
            .filter(|change| change.readable() || change.unfinished());
        let change = last.map(|change| LastChange {
            can_undo: change.can_undo(site),
            state: match change.state {
                _ if !change.readable() => DomainChangeState::Unknown,
                DomainChangeState::Queued | DomainChangeState::Running if !change.unfinished() => {
                    DomainChangeState::Failed
                }
                state => state,
            },
            undo: change.undo,
            app_url: change.app_url,
            error: match change.state {
                _ if !change.readable() => None,
                DomainChangeState::Queued if !change.unfinished() => Some(SiteDomainChange::TOO_LATE.to_owned()),
                _ => change.error,
            },
            at: change.updated_at,
            from: change.from_domain,
            to: change.to_domain,
        });
        Ok(Self {
            others: Domains::of(site)
                .others()
                .into_iter()
                .map(|(name, role)| Named { name, role })
                .collect(),
            app_url: site_domains::app_url(site),
            needs_agent: site.server.ssh_user != sokmo_engine::agent::USER,
            change,
        })
    }
}

#[laravel::query]
pub struct Only {
    #[transform(lowercase)]
    #[validate(max_length(253))]
    pub name: Option<String>,
}

/// What a visitor of each domain meets now. Nothing is stored, so it is never old.
pub async fn index(
    Authenticated(user): Authenticated<User>,
    site: Site,
    dns: Inject<dyn dns::Resolver>,
    http: Inject<public_http::Resolver>,
    remote: Inject<dyn Remote>,
    Query(only): Query<Only>,
) -> laravel::Result<Json<Vec<DomainCheck>>> {
    user.authorize(SitePolicy::update, &site).await?;
    let mut names = vec![site.domain.clone()];
    names.extend(Domains::of(&site).others().into_iter().map(|(name, _)| name));
    if let Some(name) = only.name {
        names.retain(|known| *known == name);
    }
    let server = Server::find_or_fail(site.server_id).await?.public_addresses();
    let seen = Box::pin(site_domains::check_all(&site, names, &server, &*dns, &http, &*remote)).await?;
    Ok(Json(seen))
}

#[laravel::input]
#[validate(authorize(SitePolicy::update, route))]
pub struct NewDomain {
    #[transform(lowercase)]
    #[validate(
        required,
        max_length(253),
        regex(r"\A([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}\z")
            .message("Enter a domain without https:// or a path, like shop.example.com.")
    )]
    pub domain: String,
    #[validate(not_one_of([DomainRole::Unknown]))]
    pub role: DomainRole,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    site: Site,
    Valid(input): Valid<NewDomain>,
) -> laravel::Result<Redirect> {
    if Domains::of(&site).role(&input.domain).is_some() {
        laravel::validation::invalid!(domain => "This site has this domain already.");
    }
    let site = Box::pin(site_domains::set(&user, &site, &input.domain, input.role)).await?;
    inertia::flash("success", format!("Added {}.", input.domain))?;
    Ok(redirect!(super::sites::show, &site, "settings"))
}

#[laravel::input]
#[validate(authorize(SitePolicy::update, route))]
pub struct DomainUse {
    #[validate(not_one_of([DomainRole::Unknown]))]
    pub role: DomainRole,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params((_, name)): Params<(String, String)>,
    site: Site,
    Valid(input): Valid<DomainUse>,
) -> laravel::Result<Redirect> {
    if Domains::of(&site).role(&name).is_none() {
        return Err(laravel::abort(404));
    }
    let site = Box::pin(site_domains::set(&user, &site, &name, input.role)).await?;
    inertia::flash(
        "success",
        match input.role {
            DomainRole::Serve => format!("{name} shows the site."),
            DomainRole::Redirect => format!("{name} redirects to {}.", site.domain),
            DomainRole::Unknown => return Err(laravel::abort(422)),
        },
    )?;
    Ok(redirect!(super::sites::show, &site, "settings"))
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    Params((_, name)): Params<(String, String)>,
    site: Site,
) -> laravel::Result<Redirect> {
    user.authorize(SitePolicy::update, &site).await?;
    let site = Box::pin(site_domains::remove(&user, &site, &name)).await?;
    inertia::flash("success", format!("Removed {name}."))?;
    Ok(redirect!(super::sites::show, &site, "settings"))
}
