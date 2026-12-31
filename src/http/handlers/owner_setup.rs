//! The page that the private link of the installer opens, for the first account.
//!
//! The link holds its token after the `#`. The sign-in page sends it here once and gets a session value instead.
//! A link that was used, is too old, was replaced or never existed gets the same answer each time.

use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page};
use laravel::prelude::*;
use laravel::validation::ValidRequest;
use serde_json::json;

use super::two_factor;
use crate::config::sokmo::Sokmo;
use crate::models::{OwnerSetup, User};
use crate::services::trusted_devices;

const GRANT: &str = "owner_setup";

pub mod links {
    use super::*;

    #[laravel::input]
    #[validate(anyone)]
    pub struct SetupLink {
        /// Missing when the link was cut off.
        pub token: Option<String>,
    }

    pub async fn store(session: Session, Valid(link): Valid<SetupLink>) -> laravel::Result<Redirect> {
        let digest = OwnerSetup::digest(link.token.as_deref().unwrap_or_default());
        if OwnerSetup::open(&digest).await?.is_some() {
            session.regenerate()?;
            session.put(GRANT, digest);
        } else {
            session.forget(GRANT);
        }
        Ok(redirect!(super::create))
    }
}

pub async fn create(session: Session) -> laravel::Result<Page> {
    let opened = match session.get::<String>(GRANT) {
        Some(digest) => OwnerSetup::open(&digest).await?,
        None => None,
    };
    if opened.is_none() {
        head::merge(Head::new().title("This link no longer works"));
        let docker = laravel::config().section::<Sokmo>().docker;
        return Ok(inertia::render("Auth/SetupLink", json!({ "docker": docker })).with_status(404));
    }
    head::merge(Head::new().title("Create the owner account"));
    Ok(inertia::render("Auth/Owner", ()))
}

#[laravel::input]
#[validate(anyone)]
pub struct NewOwner {
    #[validate(required, max_length(255))]
    name: String,
    #[transform(lowercase)]
    #[validate(required, email, max_length(255))]
    email: String,
    #[validate(required, min_length(12), confirmed)]
    password: Password,
    #[validate(required, max_length(100))]
    team: String,
}

/// Makes the owner account and signs that person in. The next page is the second factor. While one is required,
/// which is the default, the panel opens no other page before it is there.
pub async fn store(auth: Auth<User>, owner: ValidRequest<NewOwner>) -> laravel::Result<Response> {
    let (input, request) = owner.into_parts();
    let Some(digest) = request.session()?.get::<String>(GRANT) else {
        return Ok(redirect!(create).into_response());
    };
    let made = OwnerSetup::finish(Some(&digest), &input.name, &input.email, &input.password, &input.team).await?;
    let Some(owner) = made else {
        return Ok(redirect!(create).into_response());
    };
    let next = redirect!(two_factor::show);
    let response = trusted_devices::sign_in_first_time(&auth, &request, &owner, next).await?;
    inertia::flash("success", "Owner account created.")?;
    Ok(response)
}
