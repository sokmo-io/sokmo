use laravel::inertia;
use laravel::prelude::*;
use serde_json::json;

use crate::http::handlers::agents;
use crate::models::{AccessToken, AccessTokenPolicy, AuditLog, TokenScope, User};

#[laravel::input]
#[validate(authorize(AccessTokenPolicy::create))]
pub struct NewAccessToken {
    #[validate(required, max_length(100))]
    pub name: String,
    pub scope: TokenScope,
    #[validate(one_of(["never", "30", "90"]))]
    pub expires_in: Option<String>,
}

/// Creates a token. Its plain text is flashed as `flash.token` for the next page only...
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<NewAccessToken>,
) -> laravel::Result<Redirect> {
    let issued = match input.expires_in.as_deref() {
        Some("never") => AccessToken::issue_until(&user, &input.name, input.scope, None).await?,
        Some("30") => {
            AccessToken::issue_until(
                &user,
                &input.name,
                input.scope,
                Some(laravel::now().plus(30.days()).timestamp()),
            )
            .await?
        }
        _ => AccessToken::issue(&user, &input.name, input.scope).await?,
    };

    AuditLog::user(
        &user,
        "token.create",
        &issued.token.name,
        "succeeded",
        Some(json!({ "scope": input.scope, "expires_at": issued.token.expires_at })),
    )
    .await?;

    inertia::flash("token", issued.plain_text)?;
    inertia::flash("success", "Copy the token now. It won't be shown again.")?;

    Ok(redirect!(agents::index))
}

pub async fn destroy(Authenticated(user): Authenticated<User>, access_token: AccessToken) -> laravel::Result<Redirect> {
    user.authorize(AccessTokenPolicy::delete, &access_token).await?;

    let name = access_token.name.clone();
    access_token.delete().await?;

    AuditLog::user(&user, "token.revoke", &name, "succeeded", None).await?;

    inertia::flash("success", format!("Revoked {name}."))?;

    Ok(redirect!(agents::index))
}
