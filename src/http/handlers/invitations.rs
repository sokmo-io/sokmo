//! The page an invitation link opens, for people with and without an account.
//!
//! The link holds its token after the `#`. The page sends it here once and gets a session value
//! instead, so the token leaves the address bar. Every step checks the invitation again.

use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::head::{self, Head};
use laravel::inertia::{self, Inertia, Page, props};
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::ValidRequest;
use serde::Serialize;

use crate::actions::team_invitations;
use crate::http::handlers::overview;
use crate::models::{TeamInvitation, TeamRole, User};
use crate::services::trusted_devices;

const GRANT: &str = "team_invitation";

/// Where the framework keeps the page to open after signing in.
const INTENDED: &str = "url.intended";

#[derive(Serialize)]
struct Invitation {
    team: String,
    role: TeamRole,
    invited_by: String,
    email: String,
    expires_at: Timestamp,
    next: Next,
}

/// What the person can do now.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Next {
    Join,
    /// They are signed in to an account with another address.
    SwitchAccount,
    SignIn,
    Register,
}

/// One page for a link that expired, was used, was cancelled or never existed: it does not say which.
pub async fn show(auth: Auth<User>, session: Session) -> laravel::Result<Page> {
    let opened = match session.get::<String>(GRANT) {
        Some(digest) => TeamInvitation::open(&digest).await?,
        None => None,
    };
    let invitation = match opened {
        Some(opened) => {
            let next = match auth.user().await? {
                Some(user) if opened.is_for(&user) => Next::Join,
                Some(_) => Next::SwitchAccount,
                None if User::query().filter(User::email.eq(&opened.email)).exists().await? => {
                    session.put(INTENDED, route!(show)?);
                    Next::SignIn
                }
                None => Next::Register,
            };
            Some(Invitation {
                team: opened.team.name.clone(),
                invited_by: opened.invited_by.name.clone(),
                role: opened.role,
                email: opened.email.clone(),
                expires_at: opened.expires_at,
                next,
            })
        }
        None => None,
    };
    head::merge(Head::new().title("Invitation"));
    Ok(inertia::render("Auth/Invitation", props! { invitation }))
}

pub mod links {
    use super::*;

    #[laravel::input]
    #[validate(anyone)]
    pub struct InvitationLink {
        pub token: String,
    }

    pub async fn store(session: Session, Valid(link): Valid<InvitationLink>) -> laravel::Result<Redirect> {
        let digest = TeamInvitation::digest(&link.token);
        if TeamInvitation::open(&digest).await?.is_some() {
            session.put(GRANT, digest);
        } else {
            session.forget(GRANT);
        }
        Ok(redirect!(super::show))
    }
}

/// Joins with the account that is signed in. Only the invited address may.
pub async fn store(auth: Auth<User>, session: Session, history: Inertia) -> laravel::Result<Redirect> {
    let (Some(user), Some(digest)) = (auth.user().await?, session.get::<String>(GRANT)) else {
        return Ok(redirect!(show));
    };
    let Some(team) = Box::pin(team_invitations::accept(&digest, &user)).await? else {
        return Ok(redirect!(show));
    };
    session.forget(GRANT);
    history.clear_history();
    inertia::flash("success", format!("You joined {}.", team.name))?;
    Ok(redirect!(overview::show))
}

pub mod accounts {
    use super::*;

    #[laravel::input]
    #[validate(anyone)]
    pub struct NewAccount {
        #[validate(required, max_length(255))]
        name: String,
        #[validate(required, min_length(12), confirmed)]
        password: Password,
    }

    /// Creates the account and signs it in. The address comes from the invitation, never the form.
    pub async fn store(auth: Auth<User>, input: ValidRequest<NewAccount>) -> laravel::Result<Response> {
        let (form, request) = input.into_parts();
        let session = request.session()?;
        let Some(digest) = session.get::<String>(GRANT) else {
            return Ok(redirect!(super::show).into_response());
        };
        if auth.user().await?.is_some() {
            return Ok(redirect!(super::show).into_response());
        }
        let joined = match Box::pin(team_invitations::register(&digest, form.name.trim(), &form.password)).await {
            Ok(joined) => joined,
            // Someone else created the account a moment ago: the page now asks to sign in.
            Err(error) if laravel::db::is_unique_violation(&error) => None,
            Err(error) => return Err(error),
        };
        let Some((user, team)) = joined else {
            return Ok(redirect!(super::show).into_response());
        };
        session.forget(GRANT);
        session.forget(INTENDED);
        inertia::flash("success", format!("Welcome. You joined {}.", team.name))?;
        trusted_devices::sign_in(&auth, &request, &user, false).await
    }
}

pub mod sessions {
    use super::*;

    /// Signs out of an account with another address, and keeps the invitation open.
    pub async fn destroy(auth: Auth<User>, session: Session, history: Inertia) -> laravel::Result<Response> {
        let digest = session.get::<String>(GRANT);
        if let Some(user) = auth.user().await? {
            trusted_devices::forget_current(&session, &user).await?;
            auth.logout().await?;
            history.clear_history();
        }
        if let Some(digest) = digest {
            session.put(GRANT, digest);
        }
        Ok(trusted_devices::without_cookie(redirect!(super::show)))
    }
}
