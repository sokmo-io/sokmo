use laravel::inertia;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::json;

use crate::actions::environment_imports::{self, PastedKey};
use crate::actions::environments::{self, UpdateEnvironment};
use crate::models::{AuditLog, Site, SitePolicy, User};

/// Sets or removes one key without echoing its value.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    site: Site,
    Valid(input): Valid<UpdateEnvironment>,
) -> laravel::Result<Redirect> {
    let saved = Box::pin(environments::save(&user, &site, std::slice::from_ref(&input))).await?;
    let queued = saved.environment_pending_at.is_some();
    let mut message = if queued {
        writing(&input.key, &saved)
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

    inertia::flash(if queued { "started" } else { "success" }, message)?;

    Ok(Redirect::back())
}

fn writing(what: &str, site: &Site) -> String {
    let then = if site.environment_restart {
        " and restarting the app"
    } else {
        ""
    };
    format!("Writing {what} to the server{then}. The Environment tab shows when it is done.")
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

/// A whole pasted `.env`. Values come in the body only, and no answer repeats one.
pub mod imports {
    use super::*;

    #[laravel::input]
    #[validate(authorize(SitePolicy::update, route))]
    pub struct Import {
        #[validate(required, max_items(200))]
        entries: Vec<PastedKey>,
        #[serde(default)]
        restart: bool,
        #[serde(default)]
        replace_app_key: Option<Uuid>,
    }

    pub async fn store(
        Authenticated(user): Authenticated<User>,
        site: Site,
        Valid(input): Valid<Import>,
    ) -> laravel::Result<Redirect> {
        let (saved, count) = Box::pin(environment_imports::save(
            &user,
            &site,
            &input.entries,
            input.restart,
            input.replace_app_key,
        ))
        .await?;
        let keys = if count == 1 {
            "1 key".to_owned()
        } else {
            format!("{count} keys")
        };
        if saved.environment_pending_at.is_some() {
            inertia::flash("started", writing(&keys, &saved))?;
        } else {
            inertia::flash("success", format!("Saved {keys}."))?;
        }
        Ok(Redirect::back())
    }

    pub mod previews {
        use super::*;

        pub async fn store(
            Authenticated(user): Authenticated<User>,
            site: Site,
            Valid(input): Valid<Import>,
        ) -> laravel::Result<Response> {
            environment_imports::admit(&user, &site, &input.entries).await?;
            Ok(Json(json!({
                "keys": environment_imports::compare(&site, &input.entries),
                "app_key_revision": environments::app_key_revision(&site),
            }))
            .with_header("cache-control", "no-store"))
        }
    }
}

/// Settings marked Secret that a person chose to show.
pub mod settings {
    use super::*;

    #[laravel::input]
    #[validate(authorize(SitePolicy::update, route))]
    pub struct Show {
        #[validate(required, max_items(50), each(max_length(128)))]
        keys: Vec<String>,
    }

    pub async fn store(
        Authenticated(user): Authenticated<User>,
        site: Site,
        Valid(input): Valid<Show>,
    ) -> laravel::Result<Redirect> {
        let shown = environments::show_settings(&user, &site, &input.keys).await?;
        if shown.is_empty() {
            inertia::flash(
                "error",
                "None of these can be shown. Enter a new value and choose Config.",
            )?;
        } else {
            inertia::flash("success", format!("Now shown: {}.", shown.join(", ")))?;
        }
        Ok(Redirect::back())
    }
}
