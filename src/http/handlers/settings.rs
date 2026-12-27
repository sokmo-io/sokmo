use crate::models::{AuditLog, SshKey, Team, User};
use laravel::db::{self, col};
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::time::Timestamp;

/// `/settings` has no page of its own: it opens the first section.
pub async fn index() -> Redirect {
    redirect!(show)
}

/// Storage, GitHub and Notifications were under `/settings` once: old links keep their query.
pub async fn moved(request: Request) -> Redirect {
    let path = request.path().trim_start_matches("/settings");
    Redirect::to(match request.uri().query() {
        Some(query) => format!("{path}?{query}"),
        None => path.to_owned(),
    })
}

pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    Team::current(&user).await?;
    let ssh_key_count = SshKey::query().filter(SshKey::user_id.eq(user.id)).count().await?;
    let sessions = &laravel::config().session;
    let activity: Vec<(Timestamp, Option<String>)> =
        if matches!(sessions.driver, laravel::config::session::Driver::Database) {
            let query = match &sessions.connection {
                Some(name) => db::connection(name)?.table(sessions.table.as_str()),
                None => db::table(sessions.table.as_str()),
            };
            query
                .filter(
                    col("user_id").eq(user.id as i64)
                        & col("last_activity")
                            .ge(laravel::now().timestamp() - std::time::Duration::from(sessions.lifetime)),
                )
                .order_by(col("last_activity").desc())
                .limit(5)
                .select(["last_activity", "ip_address"])
                .get()
                .await?
        } else {
            Vec::new()
        };
    head::merge(Head::new().title("Profile"));
    Ok(inertia::render(
        "Settings/Profile",
        props! { ssh_key_count, two_factor => user.has_two_factor(), activity },
    ))
}

#[laravel::input]
#[validate(authenticated)]
pub struct Profile {
    #[validate(required, max_length(255))]
    name: String,
}

pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    Valid(input): Valid<Profile>,
) -> laravel::Result<Redirect> {
    db::transaction(async |_| {
        Team::current(&user).await?;
        update!(user {
            name: input.name.trim()
        })
        .await?;
        AuditLog::user(&user, "profile.update", "profile", "succeeded", None).await?;
        Ok(())
    })
    .await?;
    inertia::flash("success", "Name updated.")?;
    Ok(redirect!(show))
}

pub mod password {
    use super::*;
    use crate::services::{confirmation, trusted_devices};
    use laravel::auth::Auth;
    use laravel::hash::Password;

    #[laravel::input]
    #[validate(authenticated)]
    pub struct ChangePassword {
        #[validate(required, current_password)]
        pub current_password: Password,
        #[validate(required, min_length(12), confirmed)]
        password: Password,
    }

    pub async fn update(
        auth: Auth<User>,
        Authenticated(user): Authenticated<User>,
        session: Session,
        Valid(input): Valid<ChangePassword>,
    ) -> laravel::Result<Response> {
        let user = db::transaction(async |_| {
            Team::current(&user).await?;
            let mut user = user.lock_for_security().await?;
            auth.update_password(&input.password).await?;
            AuditLog::user(&user, "password.update", "password", "succeeded", None).await?;
            trusted_devices::sign_out_everywhere(&mut user).await?;
            Ok(user)
        })
        .await?;
        confirmation::forget(&session);
        inertia::flash("success", "Password changed. Other sessions have been signed out.")?;
        trusted_devices::keep_this_session(&session, &user, redirect!(super::show))
    }
}

pub mod appearance {
    use super::*;
    use crate::support::look::{self, AccountLook, Change, Key, Look, OwnTheme};
    use laravel::validation::invalid;
    use serde::Serialize;

    /// The theme that shows comes with every page (`HandleInertiaRequests`). Only this one needs the whole list.
    pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
        Team::current(&user).await?;
        head::merge(Head::new().title("Appearance"));
        let themes = look::themes(&user).await?;
        Ok(inertia::render("Settings/Appearance", props! { themes => themes }))
    }

    #[laravel::input]
    #[validate(authenticated)]
    pub struct Choice {
        /// Whose theme it is: a tab can be older than the session, and somebody else signed in since.
        #[validate(required)]
        user: u64,
        /// The record as the browser keeps it. Real ones have two to four kilobytes. Not there: only themes changed.
        #[validate(max_length(12288))]
        look: Option<String>,
        /// What was done with own themes, as a list of [`Change`].
        #[validate(max_length(12288))]
        themes: Option<String>,
        /// Save only when the account still has the choice of that moment: for what was not just pressed.
        over: Option<i64>,
    }

    #[derive(Serialize)]
    pub struct Kept {
        saved: bool,
        /// Not there when no look was sent, or when its own theme found no room.
        #[serde(skip_serializing_if = "Option::is_none")]
        at: Option<i64>,
        /// What another device saved in the meantime.
        #[serde(skip_serializing_if = "Option::is_none")]
        look: Option<Look>,
        /// The whole list, after a change of it.
        #[serde(skip_serializing_if = "Option::is_none")]
        themes: Option<Vec<OwnTheme>>,
        /// The ones that the list has no room for. They stay in the browser that sent them.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        full: Vec<Key>,
        /// Changes of themes that wait in that browser, together with the choice, until somebody says which one it is.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        held: Vec<Key>,
    }

    /// Belongs to the person and not to a team, so it is not in the diary.
    pub async fn update(
        Authenticated(user): Authenticated<User>,
        Valid(input): Valid<Choice>,
    ) -> laravel::Result<Json<Kept>> {
        if input.user != user.id {
            return Err(laravel::abort(409));
        }
        // Both are read before one of them is saved.
        let Ok(chosen) = input.look.as_deref().map(serde_json::from_str::<Look>).transpose() else {
            invalid!(look => "This is not a theme that Sokmo knows.");
        };
        let Ok(changes) = input
            .themes
            .as_deref()
            .map(serde_json::from_str::<Vec<Change>>)
            .transpose()
        else {
            invalid!(themes => "This is not a theme that Sokmo knows.");
        };
        let done = look::save(
            &user,
            chosen.as_ref(),
            changes.as_deref().unwrap_or_default(),
            input.over,
        )
        .await?;
        let mut kept = Kept {
            saved: !done.refused && (chosen.is_none() || done.at.is_some()),
            at: done.at,
            look: None,
            themes: None,
            full: done.full,
            held: done.held,
        };
        if done.refused {
            let now = AccountLook::of(&user).await?.or_abort(409)?;
            (kept.at, kept.look) = (Some(now.at), now.look);
        }
        if changes.is_some() {
            kept.themes = Some(look::themes(&user).await?);
        }
        Ok(Json(kept))
    }
}

pub mod about {
    use super::*;
    use crate::actions::panel_updates::{self, Progress, REPOSITORY};
    use crate::models::{PanelRelease, Security};
    use crate::services::panel_updater::PanelUpdater;
    use laravel::container::Inject;
    use serde::Serialize;

    /// What the panel's owner sees about updates.
    #[derive(Serialize)]
    struct Updates {
        /// Only a release newer than the one that runs.
        release: Option<NewRelease>,
        /// What is open in the running version.
        security: Option<Security>,
        checked_at: Option<Timestamp>,
        check_error: Option<String>,
        check_daily: bool,
        /// Whether this server can update from here.
        updater_installed: bool,
        last: Option<Progress>,
    }

    #[derive(Serialize)]
    struct NewRelease {
        version: String,
        notes: Option<String>,
        published_at: Option<Timestamp>,
        url: String,
        /// Whether its signature was checked. An update checks it again.
        signed: bool,
    }

    pub async fn show(
        Authenticated(user): Authenticated<User>,
        updater: Inject<PanelUpdater>,
    ) -> laravel::Result<Page> {
        Team::current(&user).await?;
        let updates = if panel_updates::is_panel_owner(&user).await? {
            let known = PanelRelease::current().await?;
            let signed = known.is_signed()?;
            Some(Updates {
                security: known.security()?,
                release: known.newer()?.map(|version| NewRelease {
                    url: format!("https://github.com/{REPOSITORY}/releases/tag/{version}"),
                    version: version.to_string(),
                    signed,
                    notes: known.notes,
                    published_at: known.published_at,
                }),
                checked_at: known.checked_at,
                check_error: known.check_error,
                check_daily: known.check_daily,
                updater_installed: updater.is_installed(),
                last: panel_updates::progress(&updater).await?,
            })
        } else {
            None
        };
        // Made for each release, so a panel built from source has none.
        let licences = laravel::config().app.public_path("licences.txt").is_file();
        head::merge(Head::new().title("About"));
        Ok(inertia::render("Settings/About", props! { updates, licences }))
    }
}
