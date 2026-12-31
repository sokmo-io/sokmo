use laravel::inertia;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde_json::json;

use crate::http::handlers::agents;
use crate::models::{AccessToken, AccessTokenPolicy, AuditLog, Site, TokenScope, User};

#[laravel::input]
#[validate(authorize(AccessTokenPolicy::create))]
pub struct NewAccessToken {
    #[validate(required, max_length(100))]
    pub name: String,
    #[validate(one_of([TokenScope::Read, TokenScope::Deploy, TokenScope::Admin]))]
    pub scope: TokenScope,
    #[validate(one_of(["never", "30", "90"]))]
    pub expires_in: Option<String>,
    /// The only sites the token may reach; left out, it reaches every site of the team.
    pub sites: Option<Vec<Uuid>>,
}

/// Creates a token. Its plain text is flashed as `flash.token` for the next page only...
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<NewAccessToken>,
) -> laravel::Result<Redirect> {
    let sites = match &input.sites {
        Some(chosen) => Some(chosen_sites(&user, chosen).await?),
        None => None,
    };
    let expires_at = match input.expires_in.as_deref() {
        Some("never") => None,
        Some("30") => Some(laravel::now().plus(30.days()).timestamp()),
        _ => Some(laravel::now().plus(90.days()).timestamp()),
    };
    let issued = laravel::db::transaction(async |_| {
        user.lock_for_security().await?;
        let mut issued = AccessToken::issue_until(&user, &input.name, input.scope, expires_at).await?;
        if let Some(sites) = &sites {
            let ids: Vec<u64> = sites.iter().map(|site| site.id).collect();
            issued.token.limit_to_sites(&ids).await?;
        }
        Ok(issued)
    })
    .await?;
    let domains = sites.map(|sites| sites.into_iter().map(|site| site.domain).collect::<Vec<_>>());

    AuditLog::user(
        &user,
        "token.create",
        &issued.token.name,
        "succeeded",
        Some(json!({ "scope": input.scope, "expires_at": issued.token.expires_at, "sites": domains })),
    )
    .await?;

    inertia::flash("token", issued.plain_text)?;
    inertia::flash("success", "Copy the token now. It won't be shown again.")?;

    Ok(redirect!(agents::index))
}

async fn chosen_sites(user: &User, chosen: &[Uuid]) -> laravel::Result<Vec<Site>> {
    if chosen.is_empty() {
        invalid!(sites => "Choose at least one site.");
    }
    let sites = Site::query()
        .filter(Site::team_id.eq(user.current_team_id) & Site::public_id.is_in(chosen.to_vec()))
        .order_by(Site::domain)
        .get()
        .await?;
    if chosen.iter().any(|id| !sites.iter().any(|site| site.public_id == *id)) {
        invalid!(sites => "One of these sites no longer exists. Choose again.");
    }
    Ok(sites)
}

pub async fn destroy(Authenticated(user): Authenticated<User>, access_token: AccessToken) -> laravel::Result<Redirect> {
    user.authorize(AccessTokenPolicy::delete, &access_token).await?;

    let name = access_token.name.clone();
    access_token.delete().await?;

    AuditLog::user(&user, "token.revoke", &name, "succeeded", None).await?;

    inertia::flash("success", format!("Revoked {name}."))?;

    Ok(redirect!(agents::index))
}
