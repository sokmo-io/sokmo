use laravel::inertia;
use laravel::prelude::*;
use serde_json::json;

use crate::actions::environments::{self, UpdateEnvironment};
use crate::models::{AuditLog, Site, SitePolicy, User};

/// The environment is a tab of the site page. Old links (and `?key=`) land on it.
pub async fn edit(Authenticated(user): Authenticated<User>, site: Site, request: Request) -> laravel::Result<Redirect> {
    user.authorize(SitePolicy::view, &site).await?;
    let key = request
        .uri()
        .query()
        .and_then(|query| url::form_urlencoded::parse(query.as_bytes()).find(|(name, _)| name == "key"))
        .map(|(_, value)| value.into_owned())
        .filter(|key| key.len() <= 128 && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
    let mut to = format!("/sites/{}?tab=environment", site.public_id);
    if let Some(key) = key {
        to.push_str("&key=");
        to.push_str(&key);
    }
    Ok(Redirect::to(to))
}

/// Sets or removes one key without echoing its value.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    site: Site,
    Valid(input): Valid<UpdateEnvironment>,
) -> laravel::Result<Redirect> {
    let saved = Box::pin(environments::save(&user, &site, std::slice::from_ref(&input))).await?;
    let mut message = if saved.environment_pending_at.is_some() {
        format!("Queued an update for {}.", input.key)
    } else if input.remove {
        format!("Removed {}.", input.key)
    } else {
        format!("Saved {}.", input.key)
    };
    if input.key == "APP_DEBUG"
        && !input.remove
        && input
            .value
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case("true"))
    {
        message.push_str(" Debug mode shows error details to every visitor. Turn it off again soon.");
    }

    inertia::flash("success", message)?;

    Ok(Redirect::back())
}

pub mod applications {
    use super::*;

    pub async fn store(Authenticated(user): Authenticated<User>, site: Site) -> laravel::Result<Redirect> {
        user.authorize(SitePolicy::deploy, &site).await?;
        Box::pin(environments::save(&user, &site, &[])).await?;
        Ok(Redirect::back())
    }
}

pub mod reveals {
    use super::*;

    #[laravel::input]
    #[validate(authorize(SitePolicy::update, route))]
    pub struct Reveal {
        #[validate(required, max_length(128), regex(r"\A[A-Z_][A-Z0-9_]*\z"))]
        key: String,
    }

    pub async fn store(
        Authenticated(user): Authenticated<User>,
        site: Site,
        Valid(input): Valid<Reveal>,
    ) -> laravel::Result<Response> {
        let Some(value) = environments::config_value(&user, &site, &input.key).await? else {
            return Ok("Only Config values can be shown."
                .with_status(403)
                .with_header("cache-control", "no-store"));
        };
        AuditLog::user(
            &user,
            "environment.reveal",
            &site.domain,
            "succeeded",
            Some(json!({"key": input.key})),
        )
        .await?;
        Ok(Json(json!({"value": value})).with_header("cache-control", "no-store"))
    }
}
