pub mod allowed;
pub mod authorizations;

use laravel::http::{Next, middleware};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::actions::oauth::{self, Exchange, issuer, resource};
use crate::http::handlers::agents;
use crate::models::{AccessTokenPolicy, OAuthGrant, User};
use crate::services::oauth_clients::{MOST_UNUSED, Metadata};

const SCOPES: [&str; 3] = ["read", "deploy", "admin"];

#[middleware]
pub async fn no_store(request: Request, next: Next) -> Response {
    next.run(request).await.with_header("cache-control", "no-store")
}

/// For the pages where a person decides: no other site may frame them or learn their address.
#[middleware]
pub async fn no_framing(request: Request, next: Next) -> Response {
    next.run(request)
        .await
        .with_header("x-frame-options", "DENY")
        .with_header("referrer-policy", "no-referrer")
}

#[middleware]
pub async fn cors(request: Request, next: Next) -> Response {
    next.run(request).await.with_header("access-control-allow-origin", "*")
}

pub async fn protected_resource() -> Json<Value> {
    Json(json!({
        "resource": resource(),
        "authorization_servers": [issuer()],
        "scopes_supported": SCOPES,
        "bearer_methods_supported": ["header"],
    }))
}

pub async fn mcp_resource() -> Json<Value> {
    protected_resource().await
}

pub async fn authorization_server() -> Json<Value> {
    let base = issuer();
    Json(json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/oauth/authorize"),
        "token_endpoint": format!("{base}/oauth/token"),
        "registration_endpoint": format!("{base}/oauth/register"),
        "revocation_endpoint": format!("{base}/oauth/revoke"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "scopes_supported": SCOPES,
        "client_id_metadata_document_supported": true,
    }))
}

pub async fn preflight() -> Response {
    StatusCode::NO_CONTENT
        .with_header("access-control-allow-methods", "POST")
        .with_header("access-control-allow-headers", "Content-Type")
}

fn error(code: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"error":code}))).into_response()
}

async fn throttle(request: &Request, bucket: &str, limit: Limit) -> laravel::Result<Option<Response>> {
    let key = format!("oauth:{bucket}:{}", request.ip_network());
    Ok(rate_limit::attempt(&key, limit).await?.err().map(|limited| {
        let seconds = std::time::Duration::from(limited.retry_after()).as_secs().max(1);
        (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({"error":"temporarily_unavailable"})),
        )
            .with_header("retry-after", seconds.to_string())
    }))
}

pub mod registrations {
    use super::*;

    pub async fn store(request: Request) -> laravel::Result<Response> {
        // An app registers once, so an office of 200 people has room for one new app each a day.
        for (bucket, limit) in [
            ("register", Limit::per_minute(10)),
            ("register-day", Limit::per_day(200)),
        ] {
            if let Some(response) = throttle(&request, bucket, limit).await? {
                return Ok(response);
            }
        }
        let Some(metadata) =
            body(&request, "application/json").and_then(|data| serde_json::from_slice::<Metadata>(data).ok())
        else {
            return Ok(error("invalid_client_metadata"));
        };
        let client = match metadata.register(MOST_UNUSED).await? {
            Ok(client) => client,
            Err(code @ "temporarily_unavailable") => {
                return Ok((StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error": code}))).into_response());
            }
            Err(code) => return Ok(error(code)),
        };
        let response = json!({
            "client_id": client.client_id,
            "client_name": client.name,
            "redirect_uris": client.redirect_uris,
            "token_endpoint_auth_method": "none",
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
        });
        Ok((StatusCode::CREATED, Json(response)).into_response())
    }
}

// OAuth requires exact string comparisons and JSON errors even for malformed forms.
fn body<'a>(request: &'a Request, expected: &str) -> Option<&'a [u8]> {
    let mime = request.header("content-type")?.split(';').next()?.trim();
    if !mime.eq_ignore_ascii_case(expected) {
        return None;
    }
    Some(request.content()?)
}

fn form<T: serde::de::DeserializeOwned>(request: &Request) -> Option<T> {
    serde_urlencoded::from_bytes(body(request, "application/x-www-form-urlencoded")?).ok()
}

pub mod tokens {
    use super::*;

    pub async fn store(request: Request) -> laravel::Result<Response> {
        if let Some(response) = throttle(&request, "token", Limit::per_minute(30)).await? {
            return Ok(response);
        }
        if request.header("authorization").is_some() {
            return Ok(error("invalid_client"));
        }
        let Some(exchange) = form::<Exchange>(&request) else {
            return Ok(error("invalid_request"));
        };
        match exchange.redeem().await? {
            Ok(credentials) => Ok(Json(credentials).into_response()),
            Err(code) => Ok(error(code)),
        }
    }
}

pub mod revocations {
    use super::*;

    #[derive(Deserialize)]
    struct Revocation {
        token: String,
    }

    pub async fn store(request: Request) -> laravel::Result<Response> {
        if let Some(response) = throttle(&request, "revoke", Limit::per_minute(30)).await? {
            return Ok(response);
        }
        if let Some(input) = form::<Revocation>(&request) {
            oauth::revoke_token(&input.token).await?;
        }
        Ok(StatusCode::OK.into_response())
    }
}

pub mod grants {
    use super::*;

    pub async fn destroy(Authenticated(user): Authenticated<User>, grant: OAuthGrant) -> laravel::Result<Redirect> {
        if grant.team_id != user.current_team_id {
            return Err(laravel::abort(404));
        }
        user.authorize(AccessTokenPolicy::create, ()).await?;
        oauth::disconnect(&grant, &user).await?;
        Ok(redirect!(agents::index))
    }
}
