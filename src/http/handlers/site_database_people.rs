//! Logins for people and tools in the database of a site.

use laravel::inertia;
use laravel::prelude::*;
use sokmo_engine::database::MAX_LOGINS;

use crate::actions::database_people;
use crate::http::handlers::sites;
use crate::models::{LoginAccess, LoginProblem, SetupStatus, Site, SiteDatabaseLogin, SitePolicy, User};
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

async fn authorize(user: &User, site: &Site, login: &SiteDatabaseLogin) -> laravel::Result<()> {
    user.authorize(SitePolicy::update, site).await?;
    if login.site_id != site.id {
        return Err(laravel::abort(404));
    }
    Ok(())
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    remote: Inject<dyn Remote>,
    site: Site,
    site_database_login: SiteDatabaseLogin,
) -> laravel::Result<Redirect> {
    authorize(&user, &site, &site_database_login).await?;
    let label = site_database_login.label.clone();
    Box::pin(database_people::remove(&user, &*remote, &site, site_database_login)).await?;
    inertia::flash("success", format!("{label} can no longer open the database."))?;
    Ok(redirect!(sites::show, &site, "database"))
}

pub mod checks {
    use super::*;
    use database_people::checks::Answer;

    pub async fn store(
        Authenticated(user): Authenticated<User>,
        remote: Inject<dyn Remote>,
        site: Site,
        site_database_login: SiteDatabaseLogin,
    ) -> laravel::Result<Redirect> {
        authorize(&user, &site, &site_database_login).await?;
        let label = &site_database_login.label;
        let answer = Box::pin(database_people::checks::again(
            &user,
            &*remote,
            &site,
            &site_database_login,
        ))
        .await?;
        let (kind, words) = match answer {
            Answer::Present => ("success", format!("The server confirmed the login for {label}.")),
            Answer::Gone => (
                "success",
                format!("The login for {label} is gone. Remove it and add it again."),
            ),
            Answer::OldAgent(server) => {
                let (major, minor, patch) = sokmo_engine::copies::LOGIN_INVENTORY_AGENT;
                (
                    "error",
                    format!(
                        "{server} needs sokmo-agent {major}.{minor}.{patch} or later to check this login. Update the agent on the server page."
                    ),
                )
            }
            Answer::Unknown => (
                "error",
                format!("The server did not confirm the login for {label}. Try again in a moment."),
            ),
        };
        inertia::flash(kind, words)?;
        Ok(redirect!(sites::show, &site, "database"))
    }
}

/// The card on the page of the database.
#[derive(serde::Serialize)]
pub struct DatabaseLogins {
    pub most: usize,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub needs_setup: bool,
    /// None on the other tabs, which do not look them up.
    pub logins: Option<Vec<LoginRow>>,
}

#[derive(serde::Serialize)]
pub struct LoginRow {
    pub id: String,
    pub label: String,
    pub username: String,
    pub access: LoginAccess,
    pub ready: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<LoginProblem>,
}

impl DatabaseLogins {
    /// For the other tabs: the card can stand there while the Database tab asks for its rows.
    /// Nothing once the server has begun to remove the site: only the deletion is left to do.
    pub fn later(site: &Site) -> Option<Self> {
        if site.finish_removal().is_some() {
            return None;
        }
        let needs_setup = site.login_missing();
        // Without a network the site never had a login there, or its place is gone: then there are no rows.
        let waiting = needs_setup
            && site.database_network.is_some()
            && !site.removing()
            && site.database_program() == sokmo_engine::database::DatabaseKind::Postgresql;
        (waiting || database_people::possible(site)).then_some(Self {
            most: MAX_LOGINS,
            needs_setup,
            logins: None,
        })
    }

    /// Nothing for a site without a database of Sokmo.
    pub async fn load(site: &Site) -> laravel::Result<Option<Self>> {
        let Some(card) = Self::later(site) else {
            return Ok(None);
        };
        let logins = SiteDatabaseLogin::query()
            .filter(SiteDatabaseLogin::site_id.eq(site.id))
            .order_by(SiteDatabaseLogin::id)
            .get()
            .await?;
        // A login that is there can go, also when a later setup failed.
        let missing = card.needs_setup;
        if logins.is_empty() && (site.setup_status != SetupStatus::Ok || missing) {
            return Ok(None);
        }
        let rows = logins.into_iter().map(|login| LoginRow::of(login, missing)).collect();
        Ok(Some(Self {
            logins: Some(rows),
            ..card
        }))
    }
}

impl LoginRow {
    fn of(login: SiteDatabaseLogin, missing: bool) -> Self {
        let finished = login.ready_at.is_some();
        let problem = login
            .problem
            .or((missing && finished).then_some(LoginProblem::Unconfirmed));
        Self {
            id: login.public_id.to_string(),
            label: login.label,
            username: login.username,
            access: login.access,
            ready: finished && problem.is_none(),
            problem,
        }
    }
}
