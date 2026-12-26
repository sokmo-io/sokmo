//! Logins for people and tools in the database of a site.

use laravel::inertia;
use laravel::prelude::*;
use sokmo_engine::database::MAX_LOGINS;

use crate::actions::database_people;
use crate::http::handlers::sites;
use crate::models::{LoginAccess, SetupStatus, Site, SiteDatabaseLogin, SitePolicy, User};
use crate::services::remote::Remote;

#[laravel::input]
#[validate(authorize(SitePolicy::update, route))]
pub struct NewLogin {
    #[validate(
        required,
        max_length(60),
        regex(r"\A[^\p{C}]+\z").message("Use letters, digits and spaces.")
    )]
    label: String,
    #[validate(required)]
    access: LoginAccess,
}

/// The only answer that ever holds the password of this login.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    remote: Inject<dyn Remote>,
    site: Site,
    Valid(input): Valid<NewLogin>,
) -> laravel::Result<Response> {
    let login = Box::pin(database_people::add(&user, &*remote, &site, &input.label, input.access)).await?;
    Ok(Json(login).with_header("cache-control", "no-store"))
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    remote: Inject<dyn Remote>,
    site: Site,
    site_database_login: SiteDatabaseLogin,
) -> laravel::Result<Redirect> {
    user.authorize(SitePolicy::update, &site).await?;
    if site_database_login.site_id != site.id {
        return Err(laravel::abort(404));
    }
    let label = site_database_login.label.clone();
    Box::pin(database_people::remove(&user, &*remote, &site, site_database_login)).await?;
    inertia::flash("success", format!("{label} can no longer open the database."))?;
    Ok(redirect!(sites::show, &site, "database"))
}

/// The card on the page of the database.
#[derive(serde::Serialize)]
pub struct DatabaseLogins {
    pub most: usize,
    /// None on the other tabs, which do not look them up.
    pub logins: Option<Vec<LoginRow>>,
}

#[derive(serde::Serialize)]
pub struct LoginRow {
    pub id: String,
    pub label: String,
    pub username: String,
    pub access: LoginAccess,
    /// False when the server never said that it made the login.
    pub ready: bool,
}

impl DatabaseLogins {
    /// For the other tabs: the card can stand there while the Database tab asks for its rows.
    pub fn later(site: &Site) -> Option<Self> {
        database_people::possible(site).then_some(Self {
            most: MAX_LOGINS,
            logins: None,
        })
    }

    /// Nothing for a site without a database of Sokmo.
    pub async fn load(site: &Site) -> laravel::Result<Option<Self>> {
        if !database_people::possible(site) {
            return Ok(None);
        }
        let logins = SiteDatabaseLogin::query()
            .filter(SiteDatabaseLogin::site_id.eq(site.id))
            .order_by(SiteDatabaseLogin::id)
            .get()
            .await?;
        // A login that is there can go, also when a later setup failed.
        if logins.is_empty() && (site.setup_status != SetupStatus::Ok || site.login_missing()) {
            return Ok(None);
        }
        Ok(Some(Self {
            most: MAX_LOGINS,
            logins: Some(
                logins
                    .into_iter()
                    .map(|login| LoginRow {
                        id: login.public_id.to_string(),
                        label: login.label,
                        username: login.username,
                        access: login.access,
                        ready: login.ready_at.is_some(),
                    })
                    .collect(),
            ),
        }))
    }
}
