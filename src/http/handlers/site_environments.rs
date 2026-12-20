use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::json;

use crate::actions::environments::{self, UpdateEnvironment};
use crate::http::resources::SiteDetail;
use crate::models::{AuditLog, SetupStatus, Site, SitePolicy, User};

pub async fn edit(Authenticated(user): Authenticated<User>, mut site: Site) -> laravel::Result<Page> {
    user.authorize(SitePolicy::view, &site).await?;

    site.load(SiteDetail::relations()).await?;

    let keys = environments::keys(&site);
    let can_manage = user.can(SitePolicy::update, &site).await?;

    head::merge(Head::new().title(format!("Environment · {}", site.domain)));

    Ok(inertia::render(
        "Sites/Environment",
        props! { site => SiteDetail::from(&site), keys, can_manage },
    ))
}

/// Sets or removes one key without echoing its value.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut site: Site,
    Valid(input): Valid<UpdateEnvironment>,
) -> laravel::Result<Redirect> {
    input.save(&mut site).await?;

    AuditLog::user(
        &user,
        "environment.update",
        &site.domain,
        "succeeded",
        Some(json!({ "key": input.key, "removed": input.remove })),
    )
    .await?;

    let mut message = if input.remove {
        format!("Removed {}.", input.key)
    } else {
        format!("Saved {}.", input.key)
    };
    if site.setup_status == SetupStatus::Ok && (input.remove || input.value.is_some()) {
        message.push_str(" Restart the app to apply it.");
    }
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
