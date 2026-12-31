use std::collections::HashMap;

use base64ct::{Base64UrlUnpadded, Encoding};
use laravel::db;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::models::{
    AccessToken, AccessTokenPolicy, ActorType, AuditLog, OAuthClient, OAuthCode, OAuthGrant, OAuthToken, TokenScope,
    User,
};

pub fn issuer() -> String {
    laravel::config().app.url.trim_end_matches('/').to_owned()
}

pub fn resource() -> String {
    format!("{}/mcp", issuer())
}

pub fn scope(raw: &str) -> Option<TokenScope> {
    let mut highest = None;
    for name in raw.split_ascii_whitespace() {
        let scope = match name {
            "read" => TokenScope::Read,
            "deploy" => TokenScope::Deploy,
            "admin" => TokenScope::Admin,
            _ => return None,
        };
        highest = highest.max(Some(scope));
    }
    highest
}

fn secret() -> laravel::Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| laravel::Error::msg("OAuth random source unavailable"))?;
    Ok(Base64UrlUnpadded::encode_string(&bytes))
}

/// How long an allowed app waits for the browser to continue. The code's own minute starts only then.
const CONTINUE_WITHIN_MINUTES: i64 = 5;

/// How long the Agents page keeps an app that was allowed but never got its key.
const UNFINISHED_LISTED_MINUTES: i64 = 60;

/// Records that `user` allowed the app. It gets nothing yet: see [`issue_code`].
pub async fn allow(user: &User, client: &OAuthClient, host: &str, scope: TokenScope) -> laravel::Result<OAuthGrant> {
    let earlier: Vec<u64> = unfinished(user)
        .await?
        .into_iter()
        .filter(|(grant, waiting)| !waiting && grant.client.name == client.name)
        .map(|(grant, _)| grant.id)
        .collect();
    db::transaction(async |_| {
        OAuthGrant::query()
            .filter(OAuthGrant::id.is_in(earlier))
            .update()
            .revoked_at(laravel::now())
            .await?;
        let known = OAuthClient::query()
            .filter(OAuthClient::id.eq(client.id))
            .update()
            .last_used_at(laravel::now())
            .await?;
        if known == 0 {
            // It made room for a newer one while the page was open. The app has to register again.
            return Err(laravel::abort(400));
        }
        let grant = create!(OAuthGrant {
            client_id: client.id,
            user_id: user.id,
            team_id: user.current_team_id,
            scope,
            resource: resource(),
        })
        .await?;
        AuditLog::user(
            user,
            "oauth.grant",
            &client.name,
            "succeeded",
            Some(json!({
                "redirect_host": host,
                "scope": scope,
                "team": grant.team_id,
                "grant": grant.public_id,
            })),
        )
        .await?;
        Ok(grant)
    })
    .await
}

/// The grant `user` allowed, while it may still get its one code.
pub async fn awaiting_code(id: u64, user: &User) -> laravel::Result<Option<OAuthGrant>> {
    let code = OAuthCode::query().filter(OAuthCode::grant_id.eq(OAuthGrant::id));
    OAuthGrant::query()
        .filter(OAuthGrant::id.eq(id) & OAuthGrant::user_id.eq(user.id) & OAuthGrant::revoked_at.is_null())
        .filter(OAuthGrant::created_at.gt(minutes_ago(CONTINUE_WITHIN_MINUTES)))
        .filter(!db::exists(code))
        .with(OAuthGrant::client)
        .first()
        .await
}

pub enum Continued {
    Code(String),
    /// Disconnected in between, or the person may no longer connect apps.
    Denied,
    /// The access is one that only a newer panel knows.
    UnknownScope,
    /// It already had its code, or waited too long.
    Over,
}

/// Creates the grant's only code. The database decides that, not the session: two requests of one
/// session can overlap, and the later one then saves what the earlier one removed.
pub async fn issue_code(id: u64, user: &User, redirect_uri: &str, challenge: &str) -> laravel::Result<Continued> {
    db::transaction(async |_| {
        let Some(grant) = locked(id).await? else {
            return Ok(Continued::Denied);
        };
        if awaiting_code(id, user).await?.is_none() {
            return Ok(Continued::Over);
        }
        if grant.scope == TokenScope::Unknown {
            return Ok(Continued::UnknownScope);
        }
        if !may_connect(user.clone(), grant.team_id).await? {
            return Ok(Continued::Denied);
        }
        let code = secret()?;
        create!(OAuthCode {
            hash: AccessToken::hash(&code),
            grant_id: grant.id,
            redirect_uri,
            code_challenge: challenge,
            expires_at: laravel::now().plus(60.seconds()),
        })
        .await?;
        Ok(Continued::Code(code))
    })
    .await
}

/// What `user` allowed in their current team within the last hour and never got a key, newest first,
/// and whether it can still get one. Once it cannot, it never can again.
pub async fn unfinished(user: &User) -> laravel::Result<Vec<(OAuthGrant, bool)>> {
    let grants = OAuthGrant::query()
        .filter(OAuthGrant::user_id.eq(user.id) & OAuthGrant::team_id.eq(user.current_team_id))
        .filter(OAuthGrant::revoked_at.is_null())
        .filter(OAuthGrant::created_at.gt(minutes_ago(UNFINISHED_LISTED_MINUTES)))
        .filter(!has_tokens())
        .with(OAuthGrant::client)
        .order_by(OAuthGrant::id.desc())
        .get()
        .await?;
    let codes: HashMap<u64, Timestamp> = OAuthCode::query()
        .filter(OAuthCode::grant_id.is_in(grants.iter().map(|grant| grant.id).collect::<Vec<_>>()))
        .get()
        .await?
        .into_iter()
        .map(|code| (code.grant_id, code.expires_at))
        .collect();
    let now = laravel::now().timestamp();
    let allowed_since = minutes_ago(CONTINUE_WITHIN_MINUTES);
    Ok(grants
        .into_iter()
        .map(|grant| {
            let waiting = match codes.get(&grant.id) {
                Some(expires_at) => *expires_at > now,
                None => grant.created_at > allowed_since,
            };
            (grant, waiting)
        })
        .collect())
}

fn has_tokens() -> db::Condition {
    db::exists(OAuthToken::query().filter(OAuthToken::grant_id.eq(OAuthGrant::id)))
}

fn minutes_ago(minutes: i64) -> Timestamp {
    laravel::now().minus(minutes.minutes()).timestamp()
}

#[derive(Deserialize)]
pub struct Exchange {
    grant_type: String,
    client_id: String,
    code: Option<String>,
    redirect_uri: Option<String>,
    code_verifier: Option<String>,
    refresh_token: Option<String>,
    resource: Option<String>,
    scope: Option<String>,
    client_secret: Option<String>,
}

#[derive(Serialize)]
pub struct Credentials {
    access_token: String,
    refresh_token: String,
    token_type: &'static str,
    expires_in: u32,
    scope: TokenScope,
}

type Outcome = Result<Credentials, &'static str>;

fn proves_key(verifier: &str, challenge: &str) -> bool {
    if !(43..=128).contains(&verifier.len())
        || !verifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
    {
        return false;
    }
    let computed = Base64UrlUnpadded::encode_string(&Sha256::digest(verifier.as_bytes()));
    bool::from(computed.as_bytes().ct_eq(challenge.as_bytes()))
}

// Lock the family first on every write. A second exchange must see the first
// one's committed rotation, and a replay must commit its revocation even on error.
async fn locked(id: u64) -> laravel::Result<Option<OAuthGrant>> {
    OAuthGrant::query()
        .filter(OAuthGrant::id.eq(id) & OAuthGrant::revoked_at.is_null())
        .lock_for_update()
        .with(OAuthGrant::client)
        .first()
        .await
}

impl Exchange {
    pub async fn redeem(self) -> laravel::Result<Outcome> {
        if self.client_secret.is_some() {
            return Ok(Err("invalid_client"));
        }
        if self.resource.as_ref().is_some_and(|r| r != &resource()) {
            return Ok(Err("invalid_target"));
        }
        db::transaction(async |_| match self.grant_type.as_str() {
            "authorization_code" => self.exchange_code().await,
            "refresh_token" => self.rotate().await,
            _ => Ok(Err("unsupported_grant_type")),
        })
        .await
    }

    fn matches(&self, grant: &OAuthGrant) -> bool {
        grant.client.client_id == self.client_id && grant.resource == resource()
    }

    async fn exchange_code(&self) -> laravel::Result<Outcome> {
        let (Some(raw), Some(redirect), Some(verifier)) = (&self.code, &self.redirect_uri, &self.code_verifier) else {
            return Ok(Err("invalid_request"));
        };
        let hash = AccessToken::hash(raw);
        let Some(id) = OAuthCode::query()
            .filter(OAuthCode::hash.eq(&hash))
            .value(OAuthCode::grant_id)
            .await?
        else {
            return Ok(Err("invalid_grant"));
        };
        let Some(mut grant) = locked(id).await? else {
            return Ok(Err("invalid_grant"));
        };
        let Some(mut code) = OAuthCode::first_where(OAuthCode::hash.eq(&hash)).await? else {
            return Ok(Err("invalid_grant"));
        };
        if !self.matches(&grant) || redirect != &code.redirect_uri || !proves_key(verifier, &code.code_challenge) {
            return Ok(Err("invalid_grant"));
        }
        if code.used_at.is_some() {
            revoke(&mut grant, None, false).await?;
            return Ok(Err("invalid_grant"));
        }
        if code.expires_at <= laravel::now().timestamp() {
            return Ok(Err("invalid_grant"));
        }
        if grant.scope == TokenScope::Unknown {
            return Ok(Err("invalid_scope"));
        }
        update!(code {
            used_at: laravel::now()
        })
        .await?;
        Ok(Ok(issue(&grant, None).await?))
    }

    async fn rotate(&self) -> laravel::Result<Outcome> {
        let Some(raw) = &self.refresh_token else {
            return Ok(Err("invalid_request"));
        };
        let hash = AccessToken::hash(raw);
        let Some(mut grant) = token_grant(&hash).await? else {
            return Ok(Err("invalid_grant"));
        };
        let Some(token) = OAuthToken::first_where(OAuthToken::hash.eq(&hash) & OAuthToken::kind.eq("refresh")).await?
        else {
            return Ok(Err("invalid_grant"));
        };
        if !self.matches(&grant) {
            return Ok(Err("invalid_grant"));
        }
        if token.replaced_by.is_some() {
            revoke(&mut grant, None, true).await?;
            return Ok(Err("invalid_grant"));
        }
        if token.revoked_at.is_some() || token.expires_at <= laravel::now().timestamp() {
            return Ok(Err("invalid_grant"));
        }
        // The refresh token stays good for the version that knows the scope.
        if grant.scope == TokenScope::Unknown {
            return Ok(Err("invalid_scope"));
        }
        if let Some(raw) = &self.scope {
            let Some(reduced) = scope(raw).filter(|s| *s <= grant.scope) else {
                return Ok(Err("invalid_scope"));
            };
            update!(grant { scope: reduced }).await?;
        }
        Ok(Ok(issue(&grant, Some(token)).await?))
    }
}

async fn issue(grant: &OAuthGrant, old: Option<OAuthToken>) -> laravel::Result<Credentials> {
    let access_token = secret()?;
    let refresh_token = secret()?;
    let now = laravel::now();
    create!(OAuthToken {
        hash: AccessToken::hash(&access_token),
        grant_id: grant.id,
        kind: "access",
        expires_at: now.plus(1.hours()),
    })
    .await?;
    let refresh = create!(OAuthToken {
        hash: AccessToken::hash(&refresh_token),
        grant_id: grant.id,
        kind: "refresh",
        expires_at: now.plus(30.days()),
    })
    .await?;
    if let Some(mut previous) = old {
        update!(previous {
            revoked_at: now,
            replaced_by: refresh.id
        })
        .await?;
    }
    Ok(Credentials {
        access_token,
        refresh_token,
        token_type: "Bearer",
        expires_in: 3600,
        scope: grant.scope,
    })
}

async fn token_grant(hash: &str) -> laravel::Result<Option<OAuthGrant>> {
    let Some(id) = OAuthToken::query()
        .filter(OAuthToken::hash.eq(hash))
        .value(OAuthToken::grant_id)
        .await?
    else {
        return Ok(None);
    };
    locked(id).await
}

pub async fn revoke_token(raw: &str) -> laravel::Result<()> {
    db::transaction(async |_| {
        if let Some(mut grant) = token_grant(&AccessToken::hash(raw)).await? {
            revoke(&mut grant, None, false).await?;
        }
        Ok(())
    })
    .await
}

pub async fn disconnect(grant: &OAuthGrant, user: &User) -> laravel::Result<()> {
    db::transaction(async |_| {
        if let Some(mut grant) = locked(grant.id).await? {
            revoke(&mut grant, Some(user), false).await?;
        }
        Ok(())
    })
    .await
}

/// Ends every connection `member` allowed for the team, with its refresh tokens and unused codes.
/// Call it in the transaction that takes the member out.
pub async fn disconnect_member(member: &User, team_id: u64, actor: &User) -> laravel::Result<()> {
    let grants = OAuthGrant::query()
        .filter(OAuthGrant::user_id.eq(member.id) & OAuthGrant::team_id.eq(team_id))
        .filter(OAuthGrant::revoked_at.is_null())
        .order_by(OAuthGrant::id)
        .pluck(OAuthGrant::id)
        .await?;
    for id in grants {
        if let Some(mut grant) = locked(id).await? {
            revoke(&mut grant, Some(actor), false).await?;
        }
    }
    Ok(())
}

async fn revoke(grant: &mut OAuthGrant, user: Option<&User>, reuse: bool) -> laravel::Result<()> {
    let name = grant.client.name.clone();
    update!(grant {
        revoked_at: laravel::now()
    })
    .await?;
    OAuthToken::query()
        .filter(OAuthToken::grant_id.eq(grant.id) & OAuthToken::revoked_at.is_null())
        .update()
        .revoked_at(laravel::now())
        .await?;
    let meta = json!({"grant":grant.public_id,"scope":grant.scope,"security":reuse});
    if reuse {
        create!(AuditLog {
            team_id: grant.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "oauth.refresh_reuse",
            target: &name,
            result: "denied",
            meta: &meta
        })
        .await?;
    }
    create!(AuditLog {
        team_id: grant.team_id,
        actor_type: if user.is_some() {
            ActorType::User
        } else {
            ActorType::Sokmo
        },
        actor_name: user.map_or("Sokmo", |user| user.name.as_str()),
        action: "oauth.revoke",
        target: name,
        result: "succeeded",
        meta
    })
    .await?;
    Ok(())
}

async fn may_connect(mut user: User, team_id: u64) -> laravel::Result<bool> {
    user.current_team_id = team_id;
    user.can(AccessTokenPolicy::create, ()).await
}

pub async fn verify(hash: &str) -> laravel::Result<Option<OAuthGrant>> {
    let now = laravel::now();
    let token = OAuthToken::query()
        .filter(
            OAuthToken::hash.eq(hash)
                & OAuthToken::kind.eq("access")
                & OAuthToken::revoked_at.is_null()
                & OAuthToken::expires_at.gt(now.timestamp())
                & OAuthToken::grant_id.eq(OAuthGrant::id),
        )
        .select_column(OAuthToken::id);
    let Some(grant) = OAuthGrant::query()
        .filter(OAuthGrant::revoked_at.is_null() & OAuthGrant::resource.eq(resource()))
        .filter(db::exists(token))
        .with(OAuthGrant::client)
        .first()
        .await?
    else {
        return Ok(None);
    };
    if grant.scope == TokenScope::Unknown {
        return Ok(None);
    }
    // The person who allowed it must still be allowed to: a grant stops working the moment they
    // leave the workspace or lose the role that may create agent access there.
    let Some(user) = User::find(grant.user_id).await? else {
        return Ok(None);
    };
    if !may_connect(user, grant.team_id).await? {
        return Ok(None);
    }
    let cutoff = now.minus(1.minutes()).timestamp();
    if grant.last_used_at.is_none_or(|last| last <= cutoff) {
        OAuthGrant::query()
            .filter(OAuthGrant::id.eq(grant.id))
            .filter(OAuthGrant::last_used_at.is_null() | OAuthGrant::last_used_at.le(cutoff))
            .update()
            .last_used_at(now)
            .await?;
    }
    Ok(Some(grant))
}

pub async fn prune() -> laravel::Result<()> {
    let now = laravel::now();
    let unlisted = minutes_ago(UNFINISHED_LISTED_MINUTES);
    // Never finished, or its last token expired and an earlier run deleted it.
    OAuthGrant::query()
        .filter(OAuthGrant::revoked_at.is_null() & OAuthGrant::created_at.le(unlisted))
        .filter(!has_tokens())
        .update()
        .revoked_at(now.clone())
        .await?;
    // An expired code stays while its grant is listed: it shows that the grant had one.
    OAuthCode::query()
        .filter(OAuthCode::expires_at.le(unlisted))
        .delete()
        .await?;
    OAuthToken::query()
        .filter(OAuthToken::expires_at.le(now.timestamp()))
        .delete()
        .await?;
    // An app that started on a Friday still has its registration on Monday. A document from the web is
    // only a copy, and is fetched again.
    OAuthClient::query()
        .filter(OAuthClient::last_used_at.is_null())
        .filter(
            (OAuthClient::kind.eq("dcr") & OAuthClient::created_at.le(now.minus(3.days()).timestamp()))
                | (OAuthClient::kind.eq("cimd") & OAuthClient::expires_at.le(now.timestamp())),
        )
        .delete()
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pkce_s256_rfc7636_vector() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert!(proves_key(verifier, challenge));
        assert!(!proves_key(verifier, verifier));
        assert!(!proves_key(&"a".repeat(42), challenge));
    }
}
