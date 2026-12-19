use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use serde::Serialize;
use serde_json::json;

use crate::actions::environments::{with_key, without_key};
use crate::http::resources::SiteDetail;
use crate::jobs::PushEnvironment;
use crate::models::{AuditLog, SetupStatus, Site, SitePolicy, User};

/// What a masked value looks like: the same for every key, so nothing about the value leaks...
const MASK: &str = "••••••••";

#[laravel::input]
#[validate(authorize(SitePolicy::update, route))]
pub struct UpdateEnvironment {
    #[validate(required, max_length(128), regex(r"\A[A-Z_][A-Z0-9_]*\z").message("Use capital letters, digits and underscores, like ORDER_EXPORT_BUCKET."))]
    pub key: String,
    #[validate(max_length(4096), not_regex(r"[\r\n]").message("A value must fit on one line."))]
    pub value: Option<String>,
    #[serde(default)]
    pub remove: bool,
}

#[derive(Serialize)]
struct EnvironmentKey {
    key: String,
    masked: &'static str,
}

pub async fn edit(Authenticated(user): Authenticated<User>, mut site: Site) -> laravel::Result<Page> {
    user.authorize(SitePolicy::update, &site).await?;

    site.load(SiteDetail::relations()).await?;

    let keys: Vec<EnvironmentKey> = site
        .environment_keys()
        .into_iter()
        .map(|key| EnvironmentKey { key, masked: MASK })
        .collect();
    let can_manage = user.can(SitePolicy::update, &site).await?;

    head::merge(Head::new().title(format!("Environment · {}", site.domain)));

    Ok(inertia::render(
        "Sites/Environment",
        props! { site => SiteDetail::from(&site), keys, can_manage },
    ))
}

/// Sets or removes one key. Values never come back to the browser...
pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut site: Site,
    Valid(input): Valid<UpdateEnvironment>,
) -> laravel::Result<Redirect> {
    let current = site.environment.as_deref().map(String::as_str).unwrap_or_default();
    let environment = if input.remove {
        without_key(current, &input.key)
    } else {
        with_key(current, &input.key, input.value.as_deref().unwrap_or_default())
    };

    update!(site {
        environment: environment.as_str()
    })
    .await?;

    // The server gets the new `.env` in the background; the app reads it at its next restart.
    PushEnvironment { site: site.clone() }.dispatch().await?;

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
    if site.setup_status == SetupStatus::Ok {
        message.push_str(" Restart the app to apply it.");
    }
    if input.key == "APP_DEBUG"
        && !input.remove
        && input
            .value
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case("true"))
    {
        message.push_str(" APP_DEBUG=true shows error details to every visitor: turn it off again soon.");
    }

    inertia::flash("success", message)?;

    Ok(Redirect::back())
}
