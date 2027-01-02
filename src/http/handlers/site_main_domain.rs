use laravel::prelude::*;
use laravel::validation::invalid;

use crate::actions::site_domains::{self, Domains, MainDomain};
use crate::models::{DomainRole, Server, Site, SiteDomainChange, SitePolicy, User};
use crate::services::remote::Remote;
use crate::services::{dns, public_http};

#[laravel::input]
#[validate(authorize(SitePolicy::update, route))]
pub struct NewMainDomain {
    #[transform(lowercase)]
    #[validate(required, max_length(253))]
    pub domain: String,
    /// What the old main domain does afterwards.
    #[validate(not_one_of([DomainRole::Unknown]))]
    pub old_role: DomainRole,
    /// Whether `APP_URL` gets the new domain too.
    #[serde(default)]
    pub app_url: bool,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    site: Site,
    dns: Inject<dyn dns::Resolver>,
    http: Inject<public_http::Resolver>,
    remote: Inject<dyn Remote>,
    Valid(input): Valid<NewMainDomain>,
) -> laravel::Result<Redirect> {
    let choice = MainDomain {
        domain: &input.domain,
        old_role: input.old_role,
        app_url: input.app_url,
        undo: false,
    };
    Box::pin(change(&user, &site, &choice, &*dns, &http, &*remote)).await
}

/// Takes the last change back.
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    site: Site,
    dns: Inject<dyn dns::Resolver>,
    http: Inject<public_http::Resolver>,
    remote: Inject<dyn Remote>,
) -> laravel::Result<Redirect> {
    user.authorize(SitePolicy::update, &site).await?;
    let last = SiteDomainChange::latest(site.id).await?;
    let Some(last) = last.filter(|change| change.can_undo(&site)) else {
        invalid!(domain => "There is no change to undo. Choose the main domain in the list.");
    };
    Box::pin(change(&user, &site, &site_domains::undo(&last), &*dns, &http, &*remote)).await
}

async fn change(
    user: &User,
    site: &Site,
    choice: &MainDomain<'_>,
    dns: &dyn dns::Resolver,
    http: &public_http::Resolver,
    remote: &dyn Remote,
) -> laravel::Result<Redirect> {
    crate::actions::site_move::check(site, "domain").await?;
    if choice.domain == site.domain {
        invalid!(domain => "This is the main domain already.");
    }
    if Domains::of(site).role(choice.domain).is_none() {
        invalid!(domain => "Add this domain to the site first.");
    }
    let server = Server::find_or_fail(site.server_id).await?.public_addresses();
    let names = vec![choice.domain.to_owned()];
    let seen = site_domains::check_all(site, names, &server, dns, http, remote).await?;
    let seen = seen.first().or_abort(404)?;
    site_domains::make_main(user, site, choice, seen).await?;
    laravel::inertia::flash("success", format!("Changing the main domain to {}…", choice.domain))?;
    Ok(redirect!(super::sites::show, site, "settings"))
}
