use laravel::model::update;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::{ValidRequest, invalid};
use serde_json::json;

use crate::http::handlers::{servers, ssh_keys};
use crate::models::{AuditLog, ClaimedKey, Server, ServerPolicy, ServerStatus, SshKey, User, parse_public_key};
use crate::services::{commands, remote::Remote, ssh_keys::fingerprint};

#[laravel::input]
#[validate(authorize(ServerPolicy::add_root_key, route))]
pub struct RootKey {
    ssh_key_id: Option<Uuid>,
    name: Option<String>,
    public_key: Option<String>,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    server: Server,
    remote: Inject<dyn Remote>,
    selection: ValidRequest<RootKey>,
) -> laravel::Result<Redirect> {
    let (target, key, command) = Box::pin(laravel::db::transaction(async |_| {
        let mut current = lock_server(&user, &server).await?;
        if current.adding_root_key() {
            return Err(laravel::abort(423));
        }
        let key = selected_key(&user, selection).await?;
        let Ok(parsed) = parse_public_key(&key.public_key) else {
            invalid!(ssh_key_id => "This key is invalid. Check your saved keys.");
        };
        if parsed.fingerprint != key.fingerprint
            || current.ssh_public_key.as_deref().and_then(fingerprint).as_ref() == Some(&key.fingerprint)
        {
            invalid!(ssh_key_id => "Use your own SSH key to confirm access.");
        }

        update!(current {
            root_key_started_at: laravel::now()
        })
        .await?;
        current.refresh().await?;
        Ok((current, key, commands::add_root_key(&parsed)))
    }))
    .await?;

    let installed = match remote.connect(&target).await {
        Ok(connection) => commands::require(&connection, &command)
            .await
            .is_ok_and(|output| output.lines.contains(&key.fingerprint)),
        Err(_) => false,
    };
    let verified = Box::pin(laravel::db::transaction(async |_| {
        let mut current = lock_server(&user, &server).await?;
        if current.root_key_started_at != target.root_key_started_at {
            return Err(laravel::abort(409));
        }
        let verified = installed
            && SshKey::query()
                .filter(SshKey::id.eq(key.id) & SshKey::user_id.eq(user.id))
                .filter(SshKey::fingerprint.eq(&key.fingerprint))
                .shared_lock()
                .first()
                .await?
                .is_some();
        update!(current {
            root_key_started_at: None::<laravel::time::Timestamp>
        })
        .await?;
        if verified {
            mark_verified(&mut current, &key.fingerprint).await?;
        }
        AuditLog::on_server(
            &user,
            &current,
            "server.root_key.add",
            if verified { "succeeded" } else { "failed" },
            Some(json!({ "key": key.name, "fingerprint": key.fingerprint })),
        )
        .await?;
        Ok(verified)
    }))
    .await?;

    if !verified {
        invalid!(ssh_key_id => "The key is saved, but Sokmo couldn’t verify it on root. Check the SSH connection and retry from your saved keys.");
    }
    Ok(redirect!(servers::show, &server))
}

pub mod claims {
    use super::*;
    use crate::actions::connect;
    use crate::models::ConnectToken;

    #[laravel::input]
    #[validate(authorize(ServerPolicy::add_root_key, route))]
    pub struct Claim {
        #[validate(required, max_length(50))]
        fingerprint: String,
    }

    pub async fn store(
        Authenticated(user): Authenticated<User>,
        server: Server,
        Valid(input): Valid<Claim>,
    ) -> laravel::Result<Redirect> {
        laravel::db::transaction(async |_| {
            let mut current = lock_server(&user, &server).await?;
            let token = ConnectToken::for_server(current.id).await?;
            let Some(found) = token.as_ref().and_then(|token| {
                connect::claimable_keys(&current, token)
                    .into_iter()
                    .find(|key| key.fingerprint == input.fingerprint)
            }) else {
                invalid!(fingerprint => "This key isn’t in the latest report. Reload and try again.");
            };
            // The name and the key come from the server. It could name any key, so it stays with this server
            // and does not go to the keys of the person, which later servers and sites get.
            if !current.claimed_by(user.id, &found.fingerprint) {
                let mut claims = current.claimed_root_keys.clone();
                claims.push(ClaimedKey {
                    user_id: user.id,
                    fingerprint: found.fingerprint.clone(),
                });
                update!(current {
                    claimed_root_keys: claims
                })
                .await?;
                mark_verified(&mut current, &found.fingerprint).await?;
                let meta = json!({ "key": found.name(&current), "fingerprint": found.fingerprint });
                AuditLog::on_server(&user, &current, "server.root_key.claim", "succeeded", Some(meta)).await?;
            }
            Ok(())
        })
        .await?;
        Ok(redirect!(servers::show, &server))
    }
}

// Setup, edits and reports check the pending verification under this same lock.
async fn lock_server(user: &User, server: &Server) -> laravel::Result<Server> {
    let current = Server::query()
        .filter(Server::id.eq(server.id) & Server::team_id.eq(user.current_team_id))
        .lock_for_update()
        .first_or_fail()
        .await?;
    if current.known_status() != ServerStatus::Waiting || current.provision_step >= 4 {
        invalid!(ssh_key_id => "You can only add a root key before setup starts.");
    }
    if crate::models::ConnectToken::for_server(current.id)
        .await?
        .is_some_and(|token| token.confirmation().is_some())
    {
        invalid!(server => "Confirm the report address first.");
    }
    if current.ssh_user != "root" || current.ip_address.is_unspecified() {
        invalid!(ssh_key_id => "Connect the server as root first.");
    }
    Ok(current)
}

async fn mark_verified(server: &mut Server, fingerprint: &str) -> laravel::Result<()> {
    if !server.verified_root_keys.iter().any(|key| key == fingerprint) {
        let mut keys = server.verified_root_keys.clone();
        keys.push(fingerprint.to_owned());
        update!(server {
            verified_root_keys: keys
        })
        .await?;
    }
    Ok(())
}

async fn selected_key(user: &User, selection: ValidRequest<RootKey>) -> laravel::Result<SshKey> {
    let (input, request) = selection.into_parts();
    let Some(id) = input.ssh_key_id else {
        return ssh_keys::insert(user, request.validate().await?).await;
    };
    if input.name.is_some() || input.public_key.is_some() {
        invalid!(ssh_key_id => "Choose a saved key or paste a new one.");
    }
    let Some(key) = SshKey::query()
        .filter(SshKey::user_id.eq(user.id) & SshKey::public_id.eq(id))
        .shared_lock()
        .first()
        .await?
    else {
        invalid!(ssh_key_id => "Choose one of your saved keys.");
    };
    Ok(key)
}
