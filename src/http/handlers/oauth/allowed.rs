//! The page after Allow. The one-time code is made when the browser leaves this page, so it is never
//! in a page's props, which the browser keeps in its history.

use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::{Deserialize, Serialize};
use url::Url;

use super::authorizations::{host, send_back};
use crate::actions::oauth::{self, Continued};
use crate::models::{Team, TokenScope, User};

const ALLOWED: &str = "oauth.allowed";

/// What the code needs. Only this session and person can continue, to the address that was checked
/// when they allowed it.
#[derive(Serialize, Deserialize)]
pub(super) struct Allowed {
    pub nonce: String,
    pub user_id: u64,
    pub grant_id: u64,
    pub redirect_uri: String,
    pub code_challenge: String,
    pub state: Option<String>,
}

impl Allowed {
    pub fn remember(self, session: &Session) {
        session.put(ALLOWED, self);
    }

    fn recall(session: &Session, user: &User) -> Option<Self> {
        session
            .get::<Self>(ALLOWED)
            .filter(|allowed| allowed.user_id == user.id)
    }
}

#[derive(Serialize)]
struct AllowedApp {
    nonce: String,
    client_name: String,
    redirect_host: String,
    workspace: String,
    scope: TokenScope,
}

pub async fn show(Authenticated(user): Authenticated<User>, session: Session) -> laravel::Result<Page> {
    let app = match Allowed::recall(&session, &user) {
        Some(allowed) => app(allowed, &user).await?,
        None => None,
    };
    head::merge(Head::new().title(match &app {
        Some(app) if app.scope == TokenScope::Unknown => "This access is unknown",
        Some(_) => "Access allowed",
        None => "Nothing left to do here",
    }));
    Ok(inertia::render("OAuth/Allowed", props! { app }))
}

/// `None` once it had its code, waited too long or was disconnected.
async fn app(allowed: Allowed, user: &User) -> laravel::Result<Option<AllowedApp>> {
    let Some(grant) = oauth::awaiting_code(allowed.grant_id, user).await? else {
        return Ok(None);
    };
    Ok(Some(AllowedApp {
        nonce: allowed.nonce,
        client_name: grant.client.name.clone(),
        redirect_host: host(&Url::parse(&allowed.redirect_uri)?).to_owned(),
        workspace: Team::find_or_fail(grant.team_id).await?.name,
        scope: grant.scope,
    }))
}

#[laravel::input]
#[validate(authenticated)]
pub struct Continue {
    nonce: String,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    session: Session,
    Valid(input): Valid<Continue>,
) -> laravel::Result<Response> {
    let Some(allowed) = Allowed::recall(&session, &user).filter(|allowed| allowed.nonce == input.nonce) else {
        return Ok(redirect!(show).into_response());
    };
    session.forget(ALLOWED);
    let url = Url::parse(&allowed.redirect_uri)?;
    let state = allowed.state.as_deref();
    match oauth::issue_code(allowed.grant_id, &user, &allowed.redirect_uri, &allowed.code_challenge).await? {
        Continued::Code(code) => send_back(url, state, "code", &code),
        Continued::Denied => send_back(url, state, "error", "access_denied"),
        Continued::UnknownScope => send_back(url, state, "error", "invalid_scope"),
        Continued::Over => Ok(redirect!(show).into_response()),
    }
}
