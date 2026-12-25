//! Settings → SSH keys: the public keys a person may be granted on sites.

use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::Serialize;

use crate::actions::site_keys;
use crate::models::{SiteSshKey, SshKey, SshKeyPolicy, User, parse_public_key};

/// The most keys one person may keep.
const MAX_KEYS: u64 = 20;

#[derive(Serialize)]
pub struct KeyRow {
    pub id: String,
    pub name: String,
    pub fingerprint: String,
    /// How many sites this key may log in to.
    pub sites: u64,
    pub created_at: laravel::time::Timestamp,
}

pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let keys = SshKey::query()
        .filter(SshKey::user_id.eq(user.id))
        .order_by(SshKey::id)
        .get()
        .await?;
    let mut rows = Vec::with_capacity(keys.len());
    for key in keys {
        let sites = SiteSshKey::query()
            .filter(SiteSshKey::ssh_key_id.eq(key.id))
            .count()
            .await?;
        rows.push(KeyRow {
            id: key.public_id.to_string(),
            name: key.name,
            fingerprint: key.fingerprint,
            sites,
            created_at: key.created_at,
        });
    }

    head::merge(Head::new().title("SSH keys"));

    Ok(inertia::render("Settings/SshKeys", props! { keys => rows }))
}

#[laravel::input]
#[validate(authenticated)]
pub struct NewSshKey {
    #[validate(required, max_length(100))]
    pub name: String,
    #[validate(required, max_length(16384))]
    pub public_key: String,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<NewSshKey>,
) -> laravel::Result<Redirect> {
    let key = insert(&user, input).await?;
    inertia::flash(
        "success",
        format!("Added {}. An owner or admin can now grant it a site.", key.name),
    )?;

    Ok(redirect!(index))
}

pub(super) async fn insert(user: &User, input: NewSshKey) -> laravel::Result<SshKey> {
    let parsed = match parse_public_key(&input.public_key) {
        Ok(parsed) => parsed,
        Err(reason) => invalid!(public_key => reason),
    };
    if SshKey::query().filter(SshKey::user_id.eq(user.id)).count().await? >= MAX_KEYS {
        invalid!(public_key => format!("You can keep up to {MAX_KEYS} keys. Remove one first."));
    }
    // Per person, not across Sokmo: public keys are public, so a global rule would let anyone
    // register someone else's key first and lock them out. Two grants of the same key line on a
    // site are sent once, and revoking one leaves the other's access, as it should.
    if SshKey::query()
        .filter(SshKey::user_id.eq(user.id) & SshKey::fingerprint.eq(&parsed.fingerprint))
        .exists()
        .await?
    {
        invalid!(public_key => "You already added this key.");
    }

    laravel::db::transaction(async |_| {
        user.lock_for_security().await?;
        create!(SshKey {
            user_id: user.id,
            name: input.name.trim(),
            public_key: parsed.line,
            fingerprint: parsed.fingerprint,
        })
        .await
    })
    .await
}

/// Removes the key, and takes it off every site it could log in to.
pub async fn destroy(Authenticated(user): Authenticated<User>, ssh_key: SshKey) -> laravel::Result<Redirect> {
    user.authorize(SshKeyPolicy::delete, &ssh_key).await?;

    let name = &ssh_key.name;
    let said = match Box::pin(site_keys::delete_key(&user, &ssh_key)).await? {
        0 => format!("Removed {name}. No site used it."),
        1 => format!("Removed {name} from Sokmo, which is taking it off 1 site now."),
        sites => format!("Removed {name} from Sokmo, which is taking it off {sites} sites now."),
    };
    inertia::flash("success", said)?;

    Ok(redirect!(index))
}
