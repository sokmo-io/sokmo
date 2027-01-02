//! A site's developer SSH access: which keys may log in as the site's Unix user.

use laravel::db;
use laravel::inertia;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::json;

use crate::actions::{database_logins, databases, site_keys};
use crate::http::handlers::sites;
use crate::models::{AuditLog, Site, SiteSshKey, SshKey, SshKeyPolicy, Team, User};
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
    // Boxed: with the transaction around it, this overflows a worker's stack in debug builds.
    let work = Box::pin(async {
        let mut site = Site::query()
            .filter(Site::id.eq(site.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        crate::actions::site_move::check(&site, "ssh_key").await?;
        // Removing a member holds the team too, so a key cannot slip in behind it.
        Team::lock(site.team_id).await?;
        // Only keys of people in the site's team.
        let owner = User::find_or_fail(key.user_id).await?;
        let member = owner.teams().joined().find(site.team_id).await?;
        if member.is_none_or(|member| !member.join.role.can_view()) {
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
        site_keys::changed(&mut site).await?;
        Ok((grant, site))
    });
    let (grant, mut site) = Box::pin(db::transaction(async move |_| work.await)).await?;
    if let Err(error) = site_keys::sync(&*remote, &site).await {
        // Take the grant back. The server may have the key already (a command that timed out
        // after writing), so the list without it is sent too, now or by the next reconcile.
        Box::pin(db::transaction(async |_| {
            site = Site::query().lock_for_update().find_or_fail(site.id).await?;
            SiteSshKey::query().filter(SiteSshKey::id.eq(grant.id)).delete().await?;
            site_keys::changed(&mut site).await
        }))
        .await?;
        let _ = site_keys::sync_again(&*remote, &site).await;
        AuditLog::for_team(
            &user,
            site.team_id,
            "ssh_access.grant",
            &site.domain,
            "failed",
            Some(json!({ "key": key.name, "reason": error.to_string() })),
        )
        .await?;
        invalid!(ssh_key => format!("Couldn't add it on the server: {error}"));
    }

    AuditLog::for_team(
        &user,
        site.team_id,
        "ssh_access.grant",
        &site.domain,
        "succeeded",
        Some(json!({ "key": key.name, "fingerprint": key.fingerprint })),
    )
    .await?;
    inertia::flash(
        "success",
        format!("{} can now log in as {}.", key.name, site.unix_user()),
    )?;

    Ok(redirect!(sites::show, &site, "settings"))
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    site: Site,
    ssh_key: SshKey,
) -> laravel::Result<Redirect> {
    user.authorize(SshKeyPolicy::grant, &site).await?;

    if Box::pin(site_keys::revoke(&user, &site, &ssh_key)).await? {
        inertia::flash(
            "success",
            format!(
                "Sokmo is taking the grant for {} off {} now.",
                ssh_key.name, site.domain
            ),
        )?;
    }

    Ok(redirect!(sites::show, &site, "settings"))
}

/// The site page's "SSH access" panel.
#[derive(serde::Serialize)]
pub struct SshAccess {
    pub can_connect: bool,
    pub database_tunnel: Option<String>,
    /// No key helps: the app does not use the address of the database that Sokmo made.
    pub database_elsewhere: bool,
    /// This person has a key, and the server does not have the latest list yet.
    pub database_waits: bool,
    pub shared_sites: Vec<String>,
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
    pub direct: bool,
    pub via: Vec<String>,
}

impl SshAccess {
    pub async fn load(site: &Site, user: &User, can_manage: bool) -> laravel::Result<Self> {
        let server = &site.server;
        let (sites, members) = laravel::task::try_join!(
            server
                .sites()
                .filter(Site::team_id.eq(site.team_id))
                .order_by(Site::domain)
                .get(),
            async {
                crate::models::Team::find_or_fail(site.team_id)
                    .await?
                    .users()
                    .get()
                    .await
            },
        )?;
        let peers: Vec<_> = sites
            .into_iter()
            .filter(|other| other.unix_user() == site.unix_user())
            .collect();
        let ids: Vec<_> = peers.iter().map(|other| other.id).collect();
        let member_ids: Vec<u64> = members.iter().map(|member| member.id).collect();
        let (grants, team_keys) = laravel::task::try_join!(
            SiteSshKey::query().filter(SiteSshKey::site_id.is_in(ids)).get(),
            SshKey::query()
                .filter(SshKey::user_id.is_in(member_ids))
                .order_by(SshKey::id)
                .get(),
        )?;
        let fingerprints: std::collections::HashMap<_, _> =
            team_keys.iter().map(|key| (key.id, &key.fingerprint)).collect();
        let option = |key: &SshKey| KeyOption {
            direct: grants
                .iter()
                .any(|grant| grant.site_id == site.id && grant.ssh_key_id == key.id),
            via: peers
                .iter()
                .filter(|peer| {
                    grants.iter().any(|grant| {
                        grant.site_id == peer.id
                            && (peer.id != site.id || grant.ssh_key_id != key.id)
                            && fingerprints.get(&grant.ssh_key_id).copied() == Some(&key.fingerprint)
                    })
                })
                .map(|peer| peer.domain.clone())
                .collect(),
            id: key.public_id.to_string(),
            name: key.name.clone(),
            fingerprint: key.fingerprint.clone(),
            owner: members
                .iter()
                .find(|member| member.id == key.user_id)
                .map_or_else(String::new, |member| member.name.clone()),
        };
        let granted = |peer: &Site| {
            server.ssh_user == sokmo_engine::agent::USER
                && team_keys.iter().any(|key| {
                    key.user_id == user.id
                        && grants
                            .iter()
                            .any(|grant| grant.site_id == peer.id && grant.ssh_key_id == key.id)
                })
        };
        let has_key = |peer: &Site| peer.ssh_keys_synced_version == peer.ssh_keys_version && granted(peer);
        let can_connect = peers.iter().any(has_key);
        let address = databases::tunnel_address(site).await?;
        let database_elsewhere = address.is_none() && site.on_database_server() && site.database_revoking_at.is_none();
        let database_tunnel = if has_key(site) {
            address.map(|address| {
                let kind = site.database_program();
                let destination = std::net::SocketAddr::new(address, kind.port());
                let near = database_logins::tunnel_port(kind);
                // Quote IPv6 brackets so shells such as zsh don't expand them as a glob.
                let forward = if address.is_ipv6() {
                    format!("'{near}:{destination}'")
                } else {
                    format!("{near}:{destination}")
                };
                let port = if server.ssh_port == 22 {
                    String::new()
                } else {
                    format!(" -p {}", server.ssh_port)
                };
                format!("ssh -N -L {forward}{port} {}@{}", site.unix_user(), server.ip_address)
            })
        } else {
            None
        };
        let keys = team_keys
            .iter()
            .filter(|key| grants.iter().any(|grant| grant.ssh_key_id == key.id))
            .map(option)
            .collect();
        let available = if can_manage {
            team_keys
                .iter()
                .filter(|key| {
                    !grants
                        .iter()
                        .any(|grant| grant.site_id == site.id && grant.ssh_key_id == key.id)
                })
                .map(option)
                .collect()
        } else {
            Vec::new()
        };
        Ok(Self {
            can_connect,
            database_tunnel,
            database_elsewhere,
            database_waits: granted(site) && !has_key(site),
            user: site.unix_user(),
            shared_sites: peers
                .iter()
                .filter(|peer| peer.id != site.id)
                .map(|peer| peer.domain.clone())
                .collect(),
            host: server.ip_address.to_string(),
            port: server.ssh_port,
            agent: server.ssh_user == sokmo_engine::agent::USER,
            keys,
            available,
            pending: peers
                .iter()
                .any(|peer| peer.ssh_keys_synced_version < peer.ssh_keys_version),
            error: peers.iter().find_map(|peer| peer.ssh_keys_error.clone()),
        })
    }
}
