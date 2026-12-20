//! A site's developer SSH access: which keys may log in as the site's Unix user.

use laravel::inertia;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::json;

use crate::actions::site_keys;
use crate::http::handlers::sites;
use crate::models::{AuditLog, Site, SiteSshKey, SshKey, SshKeyPolicy, User};
use crate::services::remote::Remote;

#[laravel::input]
#[validate(authenticated)]
pub struct GrantKey {
    /// The key's public ID.
    #[validate(required, max_length(64))]
    pub ssh_key: String,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    remote: Inject<dyn Remote>,
    site: Site,
    Valid(input): Valid<GrantKey>,
) -> laravel::Result<Redirect> {
    user.authorize(SshKeyPolicy::grant, &site).await?;

    let Ok(public_id) = input.ssh_key.parse::<laravel::str::Uuid>() else {
        invalid!(ssh_key => "Choose one of the team's keys.");
    };
    let Some(key) = SshKey::query().filter(SshKey::public_id.eq(public_id)).first().await? else {
        invalid!(ssh_key => "Choose one of the team's keys.");
    };
    // Only keys of people in the site's team.
    let owner = User::find_or_fail(key.user_id).await?;
    if owner.teams().joined().find(site.team_id).await?.is_none() {
        invalid!(ssh_key => "Choose one of the team's keys.");
    }
    if SiteSshKey::query()
        .filter(SiteSshKey::site_id.eq(site.id) & SiteSshKey::ssh_key_id.eq(key.id))
        .exists()
        .await?
    {
        invalid!(ssh_key => "That key can already log in to this site.");
    }

    let grant = create!(SiteSshKey {
        site_id: site.id,
        ssh_key_id: key.id,
        granted_by_id: Some(user.id),
    })
    .await?;
    let mut site = site;
    site_keys::changed(&mut site).await?;
    if let Err(error) = site_keys::sync(&*remote, &site).await {
        // Take the grant back. The server may have the key already (a command that timed out
        // after writing), so the list without it is sent too, now or by the next reconcile.
        grant.delete().await?;
        site_keys::changed(&mut site).await?;
        let _ = site_keys::sync(&*remote, &site).await;
        AuditLog::user(
            &user,
            "ssh_access.grant",
            &site.domain,
            "failed",
            Some(json!({ "key": key.name, "reason": error.to_string() })),
        )
        .await?;
        invalid!(ssh_key => format!("Couldn't add it on the server: {error}"));
    }

    AuditLog::user(
        &user,
        "ssh_access.grant",
        &site.domain,
        "succeeded",
        Some(json!({ "key": key.name, "fingerprint": key.fingerprint })),
    )
    .await?;
    inertia::flash("success", format!("{} can now log in as site_{}.", key.name, site.id))?;

    Ok(redirect!(sites::show, &site))
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    remote: Inject<dyn Remote>,
    site: Site,
    ssh_key: SshKey,
) -> laravel::Result<Redirect> {
    user.authorize(SshKeyPolicy::grant, &site).await?;

    let Some(grant) = SiteSshKey::query()
        .filter(SiteSshKey::site_id.eq(site.id) & SiteSshKey::ssh_key_id.eq(ssh_key.id))
        .first()
        .await?
    else {
        return Ok(redirect!(sites::show, &site));
    };
    grant.delete().await?;
    let mut site = site;
    site_keys::changed(&mut site).await?;
    let result = site_keys::sync(&*remote, &site).await;

    AuditLog::user(
        &user,
        "ssh_access.revoke",
        &site.domain,
        if result.is_ok() { "succeeded" } else { "failed" },
        Some(json!({ "key": ssh_key.name, "fingerprint": ssh_key.fingerprint })),
    )
    .await?;
    match result {
        Ok(_) => inertia::flash(
            "success",
            format!("{} can no longer log in to this site.", ssh_key.name),
        )?,
        // The grant stays removed; Sokmo retries every five minutes until the server has it.
        Err(error) => inertia::flash(
            "error",
            format!(
                "Removed {} here, but the server could not be updated yet: {error}. Sokmo retries every five minutes until it is.",
                ssh_key.name
            ),
        )?,
    }

    Ok(redirect!(sites::show, &site))
}

/// The site page's "SSH access" panel.
#[derive(serde::Serialize)]
pub struct SshAccess {
    /// The Unix user developers log in as, `site_<id>`.
    pub user: String,
    pub host: String,
    pub port: i32,
    /// Whether the server runs through the Sokmo agent, which developer keys need.
    pub agent: bool,
    pub keys: Vec<KeyOption>,
    /// Team members' keys that are not granted yet (only for owners and admins).
    pub available: Vec<KeyOption>,
    /// The server does not have the latest grants yet; Sokmo retries every five minutes.
    pub pending: bool,
    /// Why the last attempt failed.
    pub error: Option<String>,
}

#[derive(serde::Serialize)]
pub struct KeyOption {
    pub id: String,
    pub name: String,
    pub fingerprint: String,
    pub owner: String,
}

impl SshAccess {
    pub async fn load(site: &Site, can_manage: bool) -> laravel::Result<Self> {
        let server = crate::models::Server::find_or_fail(site.server_id).await?;
        let granted: Vec<u64> = SiteSshKey::query()
            .filter(SiteSshKey::site_id.eq(site.id))
            .get()
            .await?
            .iter()
            .map(|grant| grant.ssh_key_id)
            .collect();
        let members = crate::models::Team::find_or_fail(site.team_id)
            .await?
            .users()
            .get()
            .await?;
        let member_ids: Vec<u64> = members.iter().map(|member| member.id).collect();
        let team_keys = SshKey::query()
            .filter(SshKey::user_id.is_in(member_ids))
            .order_by(SshKey::id)
            .get()
            .await?;
        let option = |key: &SshKey| KeyOption {
            id: key.public_id.to_string(),
            name: key.name.clone(),
            fingerprint: key.fingerprint.clone(),
            owner: members
                .iter()
                .find(|member| member.id == key.user_id)
                .map_or_else(String::new, |member| member.name.clone()),
        };
        let keys = team_keys
            .iter()
            .filter(|key| granted.contains(&key.id))
            .map(option)
            .collect();
        let available = if can_manage {
            team_keys
                .iter()
                .filter(|key| !granted.contains(&key.id))
                .map(option)
                .collect()
        } else {
            Vec::new()
        };
        Ok(Self {
            user: format!("site_{}", site.id),
            host: server.ip_address.to_string(),
            port: server.ssh_port,
            agent: server.ssh_user == sokmo_engine::agent::USER,
            keys,
            available,
            pending: site.ssh_keys_synced_version < site.ssh_keys_version,
            error: site.ssh_keys_error.clone(),
        })
    }
}
