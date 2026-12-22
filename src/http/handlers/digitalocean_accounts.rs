//! The team's DigitalOcean account: one API token, saved only when DigitalOcean accepts it.

use laravel::db;
use laravel::inertia;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::models::{ApiToken, AuditLog, DigitaloceanAccount, DigitaloceanAccountPolicy, Team, User};
use crate::services::digitalocean::{ApiError, DigitalOcean};

#[laravel::input]
#[validate(authorize(DigitaloceanAccountPolicy::manage))]
pub struct NewToken {
    #[validate(required, max_length(256))]
    pub api_token: String,
}

/// Connects the account, or replaces its token. A token that does not work is never saved.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<NewToken>,
) -> laravel::Result<Redirect> {
    let token = ApiToken(input.api_token.trim().to_owned());
    if token.0.is_empty() || !token.0.bytes().all(|byte| byte.is_ascii_graphic()) {
        invalid!(api_token => "Paste the token as DigitalOcean shows it, without spaces.");
    }
    match DigitalOcean::new(&token).missing_scopes().await {
        Ok(missing) if missing.is_empty() => {}
        Ok(missing) => invalid!(api_token => format!(
            "This token lacks {}. DigitalOcean can’t change a token’s scopes, so make a new one with every scope in the list.",
            missing.join(", ")
        )),
        Err(ApiError::Token) => {
            invalid!(api_token => "DigitalOcean did not accept this token. Copy it again, or make a new one.")
        }
        Err(ApiError::Busy) => {
            invalid!(api_token => "DigitalOcean asked Sokmo to slow down. Wait a few minutes, then try again.")
        }
        Err(_) => invalid!(api_token => "DigitalOcean did not answer, so the token is not saved. Try again."),
    }

    let replaced = db::transaction(async |_| {
        // Two people connecting at once would both find no account.
        Team::query()
            .filter(Team::id.eq(user.current_team_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let now = laravel::now().timestamp();
        let current = DigitaloceanAccount::for_team(user.current_team_id).await?;
        let replaced = current.is_some();
        match current {
            Some(mut account) => {
                update!(account {
                    token,
                    token_changed_at: now,
                })
                .await?;
            }
            None => {
                create!(DigitaloceanAccount {
                    team_id: user.current_team_id,
                    token,
                    token_changed_at: now,
                })
                .await?;
            }
        }
        let action = if replaced {
            "digitalocean.replace"
        } else {
            "digitalocean.connect"
        };
        AuditLog::user(&user, action, "DigitalOcean", "succeeded", None).await?;
        Ok(replaced)
    })
    .await?;
    inertia::flash(
        "success",
        if replaced {
            "Replaced the DigitalOcean token."
        } else {
            "Connected DigitalOcean."
        },
    )?;

    // The form, or the page of a server whose droplet needs the new token.
    Ok(Redirect::back())
}

/// Forgets the token. Droplets, and the servers on them, stay as they are.
pub async fn destroy(Authenticated(user): Authenticated<User>) -> laravel::Result<Redirect> {
    user.authorize(DigitaloceanAccountPolicy::manage, ()).await?;
    let account = DigitaloceanAccount::for_team(user.current_team_id)
        .await?
        .or_abort(404)?;

    account.delete().await?;
    AuditLog::user(&user, "digitalocean.remove", "DigitalOcean", "succeeded", None).await?;
    inertia::flash(
        "success",
        "Removed the DigitalOcean account. Your droplets keep running.",
    )?;

    Ok(redirect!(super::droplets::create))
}
