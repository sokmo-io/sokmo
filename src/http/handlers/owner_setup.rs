use laravel::hash::Password;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page};
use laravel::prelude::*;

use super::sessions;
use crate::models::OwnerSetup;

const GRANT: &str = "owner_setup";

pub mod links {
    use super::*;

    #[laravel::input]
    #[validate(anyone)]
    pub struct SetupLink {
        pub token: String,
    }

    pub async fn store(session: Session, Valid(link): Valid<SetupLink>) -> laravel::Result<Redirect> {
        let digest = OwnerSetup::digest(&link.token);
        OwnerSetup::verify(&digest).await?;
        session.regenerate()?;
        session.put(GRANT, digest);
        Ok(redirect!(super::create))
    }
}

fn grant(session: &Session) -> laravel::Result<String> {
    session.get(GRANT).ok_or_else(|| laravel::abort(404))
}

pub async fn create(session: Session) -> laravel::Result<Page> {
    OwnerSetup::verify(&grant(&session)?).await?;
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

pub async fn store(session: Session, Valid(input): Valid<NewOwner>) -> laravel::Result<Redirect> {
    OwnerSetup::finish(
        Some(&grant(&session)?),
        &input.name,
        &input.email,
        &input.password,
        &input.team,
    )
    .await?;
    session.forget(GRANT);
    inertia::flash("success", "Owner account created. Sign in to continue.")?;
    Ok(redirect!(sessions::create))
}
