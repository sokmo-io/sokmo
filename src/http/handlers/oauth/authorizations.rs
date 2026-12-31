use laravel::config::Section;
use laravel::head::{self, Head};
use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use serde::{Deserialize, Serialize};
use url::Url;

use super::allowed::{self, Allowed};
use crate::actions::oauth;
use crate::config::sokmo::Sokmo;
use crate::models::{AccessTokenPolicy, OAuthClient, Team, TokenScope, User};
use crate::services::{
    confirmation,
    dns::Resolver,
    oauth_clients::{self, MetadataFetcher, is_loopback},
};

const PENDING: &str = "oauth.consent";

#[derive(Deserialize, Serialize)]
struct Authorization {
    client_id: String,
    redirect_uri: String,
    response_type: Option<String>,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
    state: Option<String>,
    scope: Option<String>,
    resource: Option<String>,
}

impl Authorization {
    fn requested_scope(&self) -> Result<TokenScope, &'static str> {
        if self.response_type.as_deref() != Some("code") {
            return Err("unsupported_response_type");
        }
        if self.code_challenge_method.as_deref() != Some("S256")
            || !self
                .code_challenge
                .as_deref()
                .is_some_and(|s| s.len() == 43 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)))
        {
            return Err("invalid_request");
        }
        if self.resource.as_ref().is_some_and(|r| r != &oauth::resource()) {
            return Err("invalid_target");
        }
        match &self.scope {
            Some(scope) => oauth::scope(scope).ok_or("invalid_scope"),
            None => Ok(TokenScope::Read),
        }
    }

    fn send(&self, url: Url, key: &str, value: &str) -> laravel::Result<Response> {
        send_back(url, self.state.as_deref(), key, value)
    }

    /// The app asked for something that Sokmo does not do. Nobody has seen a page of ours yet, and anybody
    /// can register an address, so one that Sokmo does not know is named first.
    fn refuse(&self, client: &OAuthClient, url: Url, error: &str) -> laravel::Result<Response> {
        if client.verified() || is_loopback(&self.redirect_uri) {
            return self.send(url, "error", error);
        }
        head::merge(Head::new().title("Couldn’t connect"));
        Ok(inertia::render(
            "OAuth/Refused",
            props! {
                client_name => &client.name,
                redirect_host => host(&url).to_owned(),
                back => answer(url, self.state.as_deref(), "error", error).to_string(),
            },
        )
        .into_response())
    }
}

/// The app's own address with the answer it waits for.
fn answer(mut url: Url, state: Option<&str>, key: &str, value: &str) -> Url {
    url.query_pairs_mut().append_pair(key, value);
    if let Some(state) = state {
        url.query_pairs_mut().append_pair("state", state);
    }
    url
}

/// Leaves the panel for the app's own address.
pub(super) fn send_back(url: Url, state: Option<&str>, key: &str, value: &str) -> laravel::Result<Response> {
    Ok(inertia::location(answer(url, state, key, value).as_str())?.into_response())
}

// Only this session can redeem the consent page, and its posted fields cannot
// substitute a different client, callback, challenge or requested scope.
#[derive(Serialize, Deserialize)]
struct Pending {
    nonce: String,
    user_id: u64,
    name: String,
    request: Authorization,
}

pub(super) fn host(url: &Url) -> &str {
    &url[url::Position::BeforeHost..url::Position::AfterPort]
}

pub async fn create(
    Authenticated(user): Authenticated<User>,
    dns: Inject<dyn Resolver>,
    fetcher: Inject<dyn MetadataFetcher>,
    request: Request,
) -> laravel::Result<Response> {
    let params: Authorization =
        serde_urlencoded::from_str(request.uri().query().unwrap_or_default()).map_err(|_| laravel::abort(400))?;
    let client = oauth_clients::resolve(&params.client_id, &*dns, &*fetcher)
        .await?
        .or_abort(400)?;
    let url = client.callback(&params.redirect_uri).or_abort(400)?;
    let max_scope = match params.requested_scope() {
        Ok(scope) => scope,
        Err(error) => return params.refuse(&client, url, error),
    };
    let nonce = laravel::str::random(40);
    request.session()?.put(
        PENDING,
        Pending {
            nonce: nonce.clone(),
            user_id: user.id,
            name: client.name.clone(),
            request: params,
        },
    );
    head::merge(Head::new().title("Connect to Sokmo"));
    Ok(inertia::render(
        "OAuth/Authorize",
        props! {
            nonce,
            client_name => &client.name,
            redirect_host => host(&url),
            loopback => client.terminal_only(),
            verified => client.verified(),
            max_scope,
        },
    )
    .into_response())
}

#[laravel::input]
#[validate(authenticated)]
pub struct Decision {
    nonce: String,
    decision: String,
    team_id: Option<Uuid>,
    #[validate(one_of([TokenScope::Read, TokenScope::Deploy, TokenScope::Admin]))]
    scope: Option<TokenScope>,
}

pub async fn store(
    Authenticated(mut user): Authenticated<User>,
    session: Session,
    config: Section<Sokmo>,
    dns: Inject<dyn Resolver>,
    fetcher: Inject<dyn MetadataFetcher>,
    Valid(input): Valid<Decision>,
) -> laravel::Result<Response> {
    let pending = session
        .get::<Pending>(PENDING)
        .filter(|p| p.nonce == input.nonce && p.user_id == user.id)
        .or_abort(400)?;
    // Before the pending request is used up, so the same answer can be sent again.
    if input.decision == "allow" {
        confirmation::require(&session, &user)?;
    }
    session.forget(PENDING);
    let params = pending.request;
    let client = oauth_clients::resolve(&params.client_id, &*dns, &*fetcher)
        .await?
        .filter(|c| c.name == pending.name)
        .or_abort(400)?;
    let url = client.callback(&params.redirect_uri).or_abort(400)?;
    if input.decision != "allow" {
        return params.send(url, "error", "access_denied");
    }
    let max_scope = match params.requested_scope() {
        Ok(scope) => scope,
        Err(error) => return params.send(url, "error", error),
    };
    let Some(scope) = input.scope.filter(|s| *s <= max_scope) else {
        return params.send(url, "error", "invalid_scope");
    };
    let Some(team_id) = input.team_id else {
        return params.send(url, "error", "access_denied");
    };
    let Some(team) = Team::first_where(Team::public_id.eq(team_id)).await? else {
        return params.send(url, "error", "access_denied");
    };
    // Evaluate the existing token policy in the selected team without switching the browser's workspace.
    user.current_team_id = team.id;
    if (config.require_two_factor && !user.has_two_factor()) || !user.can(AccessTokenPolicy::create, ()).await? {
        return params.send(url, "error", "access_denied");
    }
    let code_challenge = params.code_challenge.or_abort(400)?;
    let grant = oauth::allow(&user, &client, host(&url), scope).await?;
    Allowed {
        nonce: laravel::str::random(40),
        user_id: user.id,
        grant_id: grant.id,
        redirect_uri: params.redirect_uri,
        code_challenge,
        state: params.state,
    }
    .remember(&session);
    Ok(redirect!(allowed::show).into_response())
}
