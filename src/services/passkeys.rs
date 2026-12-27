use base64ct::{Base64UrlUnpadded, Encoding};
use laravel::cache;
use laravel::prelude::*;
use laravel::str::{Uuid, uuid};
use laravel::validation::invalid;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use url::Url;
use webauthn_rs::prelude::{
    Credential, DiscoverableAuthentication, DiscoverableKey, Passkey, PasskeyRegistration, PublicKeyCredential,
    Webauthn, WebauthnBuilder, WebauthnError,
};

use crate::models::{self, User};

pub const INVALID: &str = "That passkey could not be verified. Try again.";
const NOT_VERIFIED: &str = "This passkey does not confirm that it is you. Use one that asks for a fingerprint, face, PIN \
                            or password, or use an app on your phone.";
const REGISTRATION: &str = "passkey.registration";
pub const AUTHENTICATION: &str = "passkey.authentication";

fn relying_party() -> laravel::Result<Webauthn> {
    let origin = Url::parse(&laravel::config().app.url)?;
    let host = origin.host_str().or_abort(500)?;
    Ok(WebauthnBuilder::new(host, &origin)?.rp_name("Sokmo").build()?)
}

// Keep only a random lookup key in the session, even with a cookie session driver.
async fn remember(session: &Session, purpose: &str, state: impl Serialize) -> laravel::Result<()> {
    let key = format!("{purpose}:{}", uuid());
    cache::put(&key, state, 5.minutes()).await?;
    session.put(purpose, key);
    Ok(())
}

async fn consume<T: DeserializeOwned>(session: &Session, purpose: &str) -> laravel::Result<T> {
    let Some(key) = session.pull::<String>(purpose) else {
        invalid!(passkey => "This request expired. Please try again.");
    };
    // Cache pull alone is a read followed by a delete. Claim it before either request verifies.
    if !cache::add(&format!("{key}:claimed"), true, 5.minutes()).await? {
        invalid!(passkey => INVALID);
    }
    let Some(state) = cache::pull(&key).await? else {
        invalid!(passkey => "This request expired. Please try again.");
    };
    Ok(state)
}

pub async fn registration(session: &Session, user: &User, keys: Vec<models::Passkey>) -> laravel::Result<Value> {
    let handle = user.passkey_handle.unwrap_or_else(uuid);
    let mut exclude = Vec::new();
    for saved in keys {
        let key: Passkey = serde_json::from_value(saved.credential)?;
        exclude.push(key.cred_id().clone());
    }
    let (options, state) =
        relying_party()?.start_passkey_registration(handle, &user.email, &user.name, Some(exclude))?;
    remember(session, REGISTRATION, (user.id, handle, state)).await?;

    // Ordinary passkey registration also permits non-discoverable keys.
    let mut options = serde_json::to_value(options)?;
    let selection = &mut options["publicKey"]["authenticatorSelection"];
    selection["residentKey"] = json!("required");
    selection["requireResidentKey"] = json!(true);
    selection["userVerification"] = json!("required");
    Ok(options)
}

pub async fn register(session: &Session, user_id: u64, response: &str) -> laravel::Result<(Uuid, String, Value)> {
    let (owner, handle, state): (u64, Uuid, PasskeyRegistration) = consume(session, REGISTRATION).await?;
    if user_id != owner {
        invalid!(passkey => INVALID);
    }
    let response = match serde_json::from_str(response) {
        Ok(response) => response,
        Err::<_, serde_json::Error>(error) => {
            // Its own words can repeat what was sent.
            tracing::warn!(kind = ?error.classify(), column = error.column(), "a new passkey could not be read");
            invalid!(passkey => INVALID);
        }
    };
    let key = match relying_party()?.finish_passkey_registration(&response, &state) {
        Ok(key) => key,
        Err(error) => {
            tracing::warn!(%error, "a new passkey was refused");
            match error {
                WebauthnError::UserNotVerified => invalid!(passkey => NOT_VERIFIED),
                _ => invalid!(passkey => INVALID),
            }
        }
    };
    let id = Base64UrlUnpadded::encode_string(key.cred_id());
    Ok((handle, id, serde_json::to_value(key)?))
}

pub async fn authentication(session: &Session, expected: Option<u64>) -> laravel::Result<Value> {
    let (options, state) = relying_party()?.start_discoverable_authentication()?;
    remember(session, AUTHENTICATION, (expected, state)).await?;
    Ok(serde_json::to_value(options)?)
}

pub struct Assertion {
    pub expected: Option<u64>,
    pub handle: Uuid,
    pub id: String,
    response: PublicKeyCredential,
    state: DiscoverableAuthentication,
}

pub async fn identify(session: &Session, response: &str) -> laravel::Result<Assertion> {
    let (expected, state) = consume(session, AUTHENTICATION).await?;
    let Ok(response) = serde_json::from_str(response) else {
        invalid!(passkey => INVALID);
    };
    let Ok((handle, id)) = relying_party()?.identify_discoverable_authentication(&response) else {
        invalid!(passkey => INVALID);
    };
    Ok(Assertion {
        expected,
        handle,
        id: Base64UrlUnpadded::encode_string(id),
        response,
        state,
    })
}

impl Assertion {
    pub fn verify(self, stored: &Value) -> laravel::Result<Value> {
        let mut key: Passkey = serde_json::from_value(stored.clone())?;
        let Ok(result) = relying_party()?.finish_discoverable_authentication_v2(
            &self.response,
            self.state,
            DiscoverableKey::from(&key),
        ) else {
            invalid!(passkey => INVALID);
        };

        // Synced passkeys may always report zero. Once a counter is in use it must advance.
        let previous = Credential::from(key.clone()).counter;
        if !result.user_verified()
            || (previous != 0 && result.counter() <= previous)
            || key.update_credential(&result).is_none()
        {
            invalid!(passkey => INVALID);
        }
        Ok(serde_json::to_value(key)?)
    }
}
