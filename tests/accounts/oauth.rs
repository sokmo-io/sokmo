use crate::support;

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::support::SignsIn as _;
use app::actions::oauth;
use app::models::{AccessToken, OAuthClient, OAuthCode, OAuthGrant, OAuthToken, Team, TeamRole, User};
use app::services::{dns::Resolver, oauth_clients::MetadataFetcher, two_factor};
use async_trait::async_trait;
use laravel::model::update;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use url::Url;

const CALLBACK: &str = "http://localhost:52341/callback";
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

async fn register(app: &Application) -> String {
    let response = app
        .post("/oauth/register")
        .json(json!({
            "client_name":"Claude\n Code","redirect_uris":["http://localhost:4000/callback"],
            "token_endpoint_auth_method":"none"
        }))
        .await;
    response
        .assert_created()
        .assert_header("cache-control", "no-store")
        .assert_json_path("client_name", "Claude Code")
        .assert_json_path("token_endpoint_auth_method", "none");
    let id = response.json()["client_id"].as_str().unwrap().to_owned();
    assert!(id.starts_with("dcr_"));
    id
}

fn authorize(client: &str) -> String {
    authorize_redirect(client, CALLBACK)
}

fn authorize_redirect(client: &str, redirect: &str) -> String {
    let query = serde_urlencoded::to_string([
        ("response_type", "code"),
        ("client_id", client),
        ("redirect_uri", redirect),
        ("code_challenge", CHALLENGE),
        ("code_challenge_method", "S256"),
        ("state", "a&b"),
    ])
    .unwrap();
    format!("/oauth/authorize?{query}")
}

async fn decide(app: &Application, user: &User, team: &Team, url: &str, scope: &str, decision: &str) -> TestResponse {
    let page = app.get(url).acting_as(user).await;
    let consent = page.assert_ok().assert_inertia();
    consent
        .component("OAuth/Authorize")
        .equals("redirect_host", "localhost:52341")
        .equals("loopback", true);
    let nonce = consent.page().props["nonce"].as_str().unwrap().to_owned();
    app.post("/oauth/authorize")
        .signed_in_as(user)
        .with_cookies_from(&page)
        .form([
            ("nonce", nonce.as_str()),
            ("decision", decision),
            ("team_id", &team.public_id.to_string()),
            ("scope", scope),
        ])
        .await
}

/// Presses Allow, and answers with the redirect to the page that says so.
async fn allow(app: &Application, user: &User, team: &Team, id: &str, scope: &str) -> TestResponse {
    let response = decide(
        app,
        user,
        team,
        &format!("{}&scope={scope}", authorize(id)),
        scope,
        "allow",
    )
    .await;
    response.assert_redirect_to("/oauth/allowed");
    response
}

/// The page after Allow, in the session of `from`.
async fn allowed_page(app: &Application, user: &User, from: &TestResponse) -> TestResponse {
    let page = app.get("/oauth/allowed").acting_as(user).with_cookies_from(from).await;
    page.assert_ok()
        .assert_header("cache-control", "no-store")
        .assert_header("x-frame-options", "DENY")
        .assert_header("referrer-policy", "no-referrer")
        .assert_inertia()
        .component("OAuth/Allowed");
    page
}

fn page_nonce(page: &TestResponse) -> String {
    page.assert_inertia().page().props["app"]["nonce"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn go_on(app: &Application, user: &User, from: &TestResponse, nonce: &str) -> TestResponse {
    app.post("/oauth/allowed")
        .acting_as(user)
        .with_cookies_from(from)
        .form([("nonce", nonce)])
        .await
}

async fn code(app: &Application, user: &User, team: &Team, id: &str, scope: &str) -> String {
    let page = allowed_page(app, user, &allow(app, user, team, id, scope).await).await;
    let response = go_on(app, user, &page, &page_nonce(&page)).await;
    response
        .assert_redirect_contains(CALLBACK)
        .assert_redirect_contains("state=a%26b");
    let url = Url::parse(response.header("location").unwrap()).unwrap();
    url.query_pairs().find(|(k, _)| k == "code").unwrap().1.into_owned()
}

fn exchange(client: &str, code: &str) -> Value {
    json!({"grant_type":"authorization_code","client_id":client,"code":code,"redirect_uri":CALLBACK,
        "code_verifier":VERIFIER,"resource":oauth::resource()})
}

async fn token(app: &Application, data: Value) -> TestResponse {
    let response = app.post("/oauth/token").form(data).await;
    response
        .assert_header("cache-control", "no-store")
        .assert_header("access-control-allow-origin", "*");
    response
}

async fn credentials(app: &Application, user: &User, team: &Team, client: &str, scope: &str) -> Value {
    let code = code(app, user, team, client, scope).await;
    token(app, exchange(client, &code))
        .await
        .assert_ok()
        .assert_json_path("token_type", "Bearer")
        .assert_json_path("expires_in", 3600)
        .assert_json_path("scope", scope)
        .json()
}

async fn tool(app: &Application, access: &Value, name: &str, args: Value) -> TestResponse {
    app.post("/mcp")
        .token(access.as_str().unwrap())
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .body(json!({"id":1,"jsonrpc":"2.0","method":"tools/call","params":{"name":name,"arguments":args}}).to_string())
        .await
}

async fn check(app: &Application, credentials: &Value) -> TestResponse {
    tool(app, &credentials["access_token"], "list_sites", json!({})).await
}

// Discovery and rejection of malformed requests work without a database.
fn public_endpoints() -> Application {
    app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("CACHE_STORE", "memory"),
            ("SESSION_DRIVER", "memory"),
            ("APP_URL", "https://panel.example"),
            ("OTEL_SDK_DISABLED", "true"),
        ])
        .create()
}

#[laravel::test(app = public_endpoints)]
async fn public_metadata_and_bearer_challenges(app: Application) {
    let issuer = oauth::issuer();
    for path in [
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-protected-resource/mcp",
    ] {
        app.get(path)
            .await
            .assert_ok()
            .assert_header("cache-control", "no-store")
            .assert_header("access-control-allow-origin", "*")
            .assert_json_path("resource", oauth::resource())
            .assert_json_path("authorization_servers", json!([issuer]))
            .assert_json_path("bearer_methods_supported", json!(["header"]))
            .assert_json_path("scopes_supported", json!(["read", "deploy", "admin"]));
    }
    app.get("/.well-known/oauth-authorization-server")
        .await
        .assert_ok()
        .assert_header("access-control-allow-origin", "*")
        .assert_header("cache-control", "no-store")
        .assert_json_path("issuer", &issuer)
        .assert_json_path("authorization_endpoint", format!("{issuer}/oauth/authorize"))
        .assert_json_path("token_endpoint", format!("{issuer}/oauth/token"))
        .assert_json_path("registration_endpoint", format!("{issuer}/oauth/register"))
        .assert_json_path("revocation_endpoint", format!("{issuer}/oauth/revoke"))
        .assert_json_path("code_challenge_methods_supported", json!(["S256"]))
        .assert_json_path("token_endpoint_auth_methods_supported", json!(["none"]))
        .assert_json_path("client_id_metadata_document_supported", true);
    let challenge = format!(r#"Bearer resource_metadata="{issuer}/.well-known/oauth-protected-resource/mcp""#);
    app.get("/mcp")
        .await
        .assert_status(401)
        .assert_header("www-authenticate", &challenge);
    app.post("/mcp")
        .header("authorization", "Bearer")
        .await
        .assert_status(401)
        .assert_header("www-authenticate", &format!(r#"{challenge}, error="invalid_token""#));
}

#[laravel::test]
async fn unknown_bearer_challenges(app: Application) {
    let issuer = oauth::issuer();
    let challenge = format!(r#"Bearer resource_metadata="{issuer}/.well-known/oauth-protected-resource/mcp""#);
    app.post("/mcp")
        .token("bad")
        .await
        .assert_status(401)
        .assert_header("www-authenticate", &format!(r#"{challenge}, error="invalid_token""#));
}

#[laravel::test(app = public_endpoints)]
async fn public_registration_rejects_unsafe_redirects_and_confidential_clients(app: Application) {
    // A slow machine must not get an attempt back.
    app.freeze_time();
    for uris in [
        vec!["file:///tmp/cb"],
        vec!["http://example.org"],
        vec!["https://example.org/#abc"],
        vec!["https://me@example.org"],
        vec!["http://127.0.0.2/cb"],
        vec!["https://example.org"; 11],
        vec![],
    ] {
        app.post("/oauth/register")
            .json(json!({"redirect_uris":uris}))
            .await
            .assert_status(400)
            .assert_json_path("error", "invalid_redirect_uri");
    }
    for data in [
        json!({"token_endpoint_auth_method":"client_secret_basic","redirect_uris":[CALLBACK]}),
        json!({"client_name":"x".repeat(101),"redirect_uris":[CALLBACK]}),
    ] {
        app.post("/oauth/register")
            .json(data)
            .await
            .assert_status(400)
            .assert_json_path("error", "invalid_client_metadata");
    }
    app.post("/oauth/register").json(json!({})).await.assert_status(400);
    app.post("/oauth/register").json(json!({})).await.assert_status(429);
}

#[laravel::test(app = public_endpoints)]
async fn public_token_endpoint_rejects_bad_input_and_throttles_per_ip(app: Application) {
    // A slow machine must not get an attempt back.
    app.freeze_time();
    for _ in 0..30 {
        app.post("/oauth/token")
            .form([("client_id", "client")])
            .await
            .assert_status(400)
            .assert_json_path("error", "invalid_request")
            .assert_header("access-control-allow-origin", "*");
    }
    app.post("/oauth/token")
        .await
        .assert_status(429)
        .assert_header("cache-control", "no-store");
    app.post("/oauth/token")
        .with_ip([203, 0, 113, 5])
        .await
        .assert_status(400);
    app.post("/oauth/revoke").await.assert_ok();
}

#[laravel::test]
async fn registration_allows_loopback_and_https(app: Application) {
    app.post("/oauth/register")
        .json(json!({"redirect_uris":["http://[::1]:123/a","http://127.0.0.1/a","https://chatgpt.com/cb"]}))
        .await
        .assert_created();
}

#[laravel::test]
async fn https_callbacks_must_match_the_registered_uri_exactly(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let callback = "https://client.example/callback";
    let registered = app
        .post("/oauth/register")
        .json(json!({"redirect_uris":[callback]}))
        .await;
    registered.assert_created();
    let body = registered.json();
    let client = body["client_id"].as_str().unwrap();
    app.get(authorize_redirect(client, callback))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("OAuth/Authorize")
        .equals("loopback", false);
    for changed in [
        "https://client.example/callback/",
        "https://client.example/callback?extra=1",
        "https://CLIENT.EXAMPLE/callback",
        "https://client.example:443/callback",
    ] {
        app.get(authorize_redirect(client, changed))
            .acting_as(&user)
            .await
            .assert_status(400)
            .assert_header_missing("location");
    }
    Ok(())
}

#[laravel::test]
async fn trusted_callback_required_before_returning_errors(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let url = authorize(&register(&app).await);
    app.get(url.replace("localhost", "evil.example"))
        .acting_as(&user)
        .await
        .assert_status(400)
        .assert_header_missing("location");
    app.get(url.replace("callback", "other"))
        .acting_as(&user)
        .await
        .assert_status(400)
        .assert_header_missing("location");
    for invalid in [
        url.replace("S256", "plain"),
        url.replace("code_challenge_method", "other"),
        url.replace(CHALLENGE, ""),
    ] {
        app.get(invalid)
            .acting_as(&user)
            .await
            .assert_redirect_contains("error=invalid_request")
            .assert_redirect_contains("state=a%26b");
    }
    app.get(format!("{url}&resource=https://elsewhere.test/mcp"))
        .acting_as(&user)
        .await
        .assert_redirect_contains("error=invalid_target");
    app.get(format!("{url}&scope=unknown"))
        .acting_as(&user)
        .await
        .assert_redirect_contains("error=invalid_scope");
    Ok(())
}

#[laravel::test]
async fn login_returns_to_the_original_authorization_including_after_two_factor(
    app: Application,
) -> laravel::Result<()> {
    let url = authorize(&register(&app).await);
    for second_factor in [false, true] {
        let (mut user, _) = support::owner().await?;
        if second_factor {
            update!(user {
                two_factor_secret: Some(two_factor::new_secret()),
                two_factor_confirmed_at: laravel::now(),
                two_factor_recovery_codes: Some(vec![two_factor::hash_code("aaaaa-bbbbb")]),
            })
            .await?;
        }
        let guest = app.get(&url).await;
        guest.assert_redirect_to("/login");
        let mut login = app
            .post("/login")
            .with_cookies_from(&guest)
            .form([("email", user.email.as_str()), ("password", "password")])
            .await;
        if second_factor {
            login.assert_redirect_to("/two-factor-challenge");
            login = app
                .post("/two-factor-challenge")
                .with_cookies_from(&login)
                .form([("recovery_code", "aaaaa-bbbbb")])
                .await;
        }
        login.assert_redirect_to(&url);
        app.get(&url)
            .with_cookies_from(&login)
            .await
            .assert_ok()
            .assert_inertia()
            .component("OAuth/Authorize");
    }
    Ok(())
}

#[laravel::test]
async fn consent_enforces_workspace_role_requested_scope_and_denial(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (member, other) = support::member(TeamRole::Deployer).await?;
    let url = authorize(&register(&app).await);
    app.get(&url)
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("max_scope", "read")
        .etc();
    decide(&app, &owner, &team, &url, "admin", "allow")
        .await
        .assert_redirect_contains("error=invalid_scope");
    decide(&app, &member, &other, &format!("{url}&scope=admin"), "admin", "allow")
        .await
        .assert_redirect_contains("error=access_denied");
    for (user, workspace, scope, decision) in [
        (&member, &other, "read", "allow"),
        (&owner, &other, "read", "allow"),
        (&owner, &team, "read", "deny"),
    ] {
        decide(&app, user, workspace, &url, scope, decision)
            .await
            .assert_redirect_contains("error=access_denied");
    }
    decide(&app, &owner, &team, &format!("{url}&scope=read"), "deploy", "allow")
        .await
        .assert_redirect_contains("error=invalid_scope");
    app.assert_database_empty("oauth_grants").await;
    Ok(())
}

struct Dns;
#[async_trait]
impl Resolver for Dns {
    async fn addresses(&self, name: &str) -> laravel::Result<Vec<IpAddr>> {
        let mut ips = vec![IpAddr::from([1, 1, 1, 1])];
        if name == "private.example" {
            ips.push(IpAddr::from([10, 0, 0, 1]));
        }
        Ok(ips)
    }
}
struct Fetcher(AtomicUsize);
#[async_trait]
impl MetadataFetcher for Fetcher {
    async fn fetch(&self, url: Url, address: SocketAddr) -> Option<(Vec<u8>, String)> {
        self.0.fetch_add(1, Ordering::SeqCst);
        assert_eq!(address, SocketAddr::from(([1, 1, 1, 1], 443)));
        assert_eq!(url.host_str(), Some("claude.ai"));
        let body =
            json!({"client_id":"https://claude.ai/client.json","client_name":"Claude","redirect_uris":[CALLBACK]});
        Some((body.to_string().into_bytes(), "public, max-age=1".into()))
    }
}

#[laravel::test]
async fn metadata_is_pinned_exactly_matched_and_cached(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let fetcher = Arc::new(Fetcher(AtomicUsize::new(0)));
    app.swap_as(Arc::new(Dns) as Arc<dyn Resolver>);
    app.swap_as(fetcher.clone() as Arc<dyn MetadataFetcher>);
    for id in [
        "https://127.0.0.1/client.json",
        "https://private.example/client.json",
        "https://claude.ai",
        "https://claude.ai/../client.json",
    ] {
        app.get(authorize(id))
            .acting_as(&user)
            .await
            .assert_status(400)
            .assert_header_missing("location");
    }
    assert_eq!(fetcher.0.load(Ordering::SeqCst), 0);
    app.get(authorize("https://claude.ai/other.json"))
        .acting_as(&user)
        .await
        .assert_status(400);
    app.assert_database_empty("oauth_clients").await;
    let url = authorize("https://claude.ai/client.json");
    for _ in 0..2 {
        app.get(&url)
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("verified", true);
        app.travel(2.minutes());
    }
    assert_eq!(fetcher.0.load(Ordering::SeqCst), 2);
    app.travel(6.minutes());
    app.get(url).acting_as(&user).await.assert_ok();
    assert_eq!(fetcher.0.load(Ordering::SeqCst), 3);
    Ok(())
}

#[laravel::test]
async fn code_binding_and_replay_revokes_every_issued_token(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let client = register(&app).await;
    let raw = code(&app, &user, &team, &client, "read").await;
    app.assert_database_has("oauth_codes", json!({"hash":AccessToken::hash(&raw)}))
        .await;
    let data = exchange(&client, &raw);
    for (field, value, error) in [
        ("code_verifier", &"a".repeat(43)[..], "invalid_grant"),
        ("client_id", "other", "invalid_grant"),
        ("redirect_uri", "http://localhost:1/callback", "invalid_grant"),
        ("resource", "https://other.test/mcp", "invalid_target"),
    ] {
        let mut bad = data.clone();
        bad[field] = json!(value);
        token(&app, bad)
            .await
            .assert_status(400)
            .assert_json_path("error", error);
    }
    let pair = token(&app, data.clone()).await.assert_ok().json();
    for kind in ["access", "refresh"] {
        let hash = AccessToken::hash(pair[format!("{kind}_token")].as_str().unwrap());
        app.assert_database_has("oauth_tokens", json!({"kind":kind,"hash":hash}))
            .await;
    }
    check(&app, &pair).await.assert_ok();
    token(&app, data)
        .await
        .assert_status(400)
        .assert_json_path("error", "invalid_grant");
    check(&app, &pair).await.assert_status(401);
    assert_eq!(
        OAuthToken::query()
            .filter(OAuthToken::revoked_at.is_null())
            .count()
            .await?,
        0
    );
    Ok(())
}

fn refresh(client: &str, pair: &Value) -> Value {
    json!({"grant_type":"refresh_token","client_id":client,"refresh_token":pair["refresh_token"]})
}

#[laravel::test]
async fn refresh_rotates_narrows_and_revokes_family_on_reuse(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let client = register(&app).await;
    let pair = credentials(&app, &user, &team, &client, "deploy").await;
    let mut request = refresh(&client, &pair);
    request["scope"] = json!("admin");
    token(&app, request.clone())
        .await
        .assert_status(400)
        .assert_json_path("error", "invalid_scope");
    request["scope"] = json!("read");
    let next = token(&app, request)
        .await
        .assert_ok()
        .assert_json_path("scope", "read")
        .json();
    assert_ne!(next["refresh_token"], pair["refresh_token"]);
    assert_ne!(next["access_token"], pair["access_token"]);
    check(&app, &next).await.assert_ok();
    token(&app, refresh(&client, &pair))
        .await
        .assert_status(400)
        .assert_json_path("error", "invalid_grant");
    check(&app, &next).await.assert_status(401);
    check(&app, &pair).await.assert_status(401);
    token(&app, refresh(&client, &next)).await.assert_status(400);
    app.assert_database_has(
        "audit_logs",
        json!({"action":"oauth.refresh_reuse","result":"denied","target":"Claude Code"}),
    )
    .await;
    Ok(())
}

#[laravel::test]
async fn access_expires_and_refresh_has_a_sliding_lifetime(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let client = register(&app).await;
    let pair = credentials(&app, &user, &team, &client, "read").await;
    app.travel(61.minutes());
    check(&app, &pair).await.assert_status(401);
    app.travel(28.days());
    let next = token(&app, refresh(&client, &pair)).await.assert_ok().json();
    app.travel(4.days());
    let last = token(&app, refresh(&client, &next)).await.assert_ok().json();
    app.travel(31.days());
    token(&app, refresh(&client, &last))
        .await
        .assert_status(400)
        .assert_json_path("error", "invalid_grant");
    Ok(())
}

#[laravel::test]
async fn expired_codes_cannot_be_exchanged_and_pruning_preserves_used_clients(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let client = register(&app).await;
    register(&app).await;
    let raw = code(&app, &user, &team, &client, "read").await;
    app.travel(61.seconds());
    token(&app, exchange(&client, &raw))
        .await
        .assert_status(400)
        .assert_json_path("error", "invalid_grant");
    credentials(&app, &user, &team, &client, "read").await;
    app.travel(31.days());
    oauth::prune().await?;
    assert_eq!(OAuthClient::query().count().await?, 1);
    app.assert_database_has("oauth_clients", json!({"client_id":client}))
        .await;
    assert_eq!(OAuthCode::query().count().await?, 0);
    app.assert_database_empty("oauth_tokens").await;
    Ok(())
}

#[laravel::test]
async fn mcp_checks_audience_and_token_kind_and_revoke_is_idempotent(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let client = register(&app).await;
    let pair = credentials(&app, &user, &team, &client, "read").await;
    tool(&app, &pair["refresh_token"], "list_sites", json!({}))
        .await
        .assert_status(401);
    let mut grant = OAuthGrant::query().first_or_fail().await?;
    update!(grant {
        resource: "https://different.test/mcp"
    })
    .await?;
    check(&app, &pair).await.assert_status(401);
    token(&app, refresh(&client, &pair)).await.assert_status(400);
    update!(grant {
        resource: oauth::resource()
    })
    .await?;
    check(&app, &pair).await.assert_ok();
    for value in [&pair["access_token"], &pair["refresh_token"], &json!("unknown")] {
        app.post("/oauth/revoke")
            .form(json!({"token":value}))
            .await
            .assert_ok()
            .assert_header("cache-control", "no-store");
    }
    check(&app, &pair).await.assert_status(401);
    token(&app, refresh(&client, &pair)).await.assert_status(400);
    Ok(())
}

#[laravel::test]
async fn oauth_tools_respect_scope_record_the_client_and_stop_on_disconnect(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let client = register(&app).await;
    let pair = credentials(&app, &user, &team, &client, "read").await;
    let grant = OAuthGrant::query().first_or_fail().await?;
    assert!(grant.last_used_at.is_none());
    let result = check(&app, &pair).await.assert_ok().json();
    assert_eq!(result["result"]["structuredContent"]["sites"][0]["domain"], site.domain);
    let used = OAuthGrant::find_or_fail(grant.id).await?.last_used_at;
    assert!(used.is_some());
    app.travel(15.seconds());
    let denied = tool(&app, &pair["access_token"], "deploy_site", json!({"site_id":site.id}))
        .await
        .json();
    assert_eq!(denied["error"]["code"], -32003);
    assert_eq!(OAuthGrant::find_or_fail(grant.id).await?.last_used_at, used);
    app.assert_database_has(
        "audit_logs",
        json!({"action":"list_sites","actor_name":"Claude Code","result":"succeeded"}),
    )
    .await;
    app.assert_database_has(
        "audit_logs",
        json!({"action":"deploy_site","actor_name":"Claude Code","result":"denied"}),
    )
    .await;
    app.assert_database_has(
        "audit_logs",
        json!({"action":"oauth.grant","team_id":team.id,"target":"Claude Code"}),
    )
    .await;
    app.get("/agents")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("grants", 1)
        .equals("grants.0.name", "Claude Code")
        .equals("grants.0.scope", "read")
        .equals("grants.0.workspace", &team.name)
        .equals("grants.0.signed_in_by", &user.name);
    let path = format!("/agents/grants/{}", grant.public_id);
    let (other, _) = support::owner().await?;
    app.delete(&path).acting_as(&other).await.assert_status(404);
    assert!(OAuthGrant::find_or_fail(grant.id).await?.revoked_at.is_none());
    check(&app, &pair).await.assert_ok();
    app.delete(path).acting_as(&user).await.assert_redirect_to("/agents");
    check(&app, &pair).await.assert_status(401);
    token(&app, refresh(&client, &pair)).await.assert_status(400);
    app.get("/agents")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("grants", 0);
    app.assert_database_has("audit_logs", json!({"action":"oauth.revoke","team_id":team.id}))
        .await;
    Ok(())
}

#[laravel::test]
async fn overview_says_what_an_app_may_do_and_shows_no_ids(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let client = register(&app).await;
    credentials(&app, &user, &team, &client, "read").await;
    app.get("/")
        .acting_as(&user)
        .await
        .assert_inertia()
        .first("diary", |entry| {
            entry
                .equals("text", "allowed Claude Code with read access via localhost:52341.")
                .missing("meta")
                .etc()
        });
    Ok(())
}

#[laravel::test(app = public_endpoints)]
async fn public_guest_must_sign_in_before_consent(app: Application) {
    let url = authorize("dcr_example");
    app.get(&url)
        .await
        .assert_redirect_to("/login")
        .assert_session_has("url.intended", format!("https://panel.example{url}"));
}

#[laravel::test]
async fn admin_grant_uses_the_selected_workspace_without_switching_the_panel(app: Application) -> laravel::Result<()> {
    use app::models::{Membership, Site};
    use laravel::model::joined;
    let (user, current) = support::owner().await?;
    let team = Team::factory().create().await?;
    user.teams()
        .attach((team.id, joined!(Membership { role: TeamRole::Admin })))
        .await?;
    let site = Site::factory().recycle(&team).create().await?;
    let client = register(&app).await;
    let pair = credentials(&app, &user, &team, &client, "admin").await;
    assert_eq!(User::find_or_fail(user.id).await?.current_team_id, current.id);
    let result = tool(
        &app,
        &pair["access_token"],
        "set_env",
        json!({"site_id":site.id,"key":"APP_ENV","value":"staging"}),
    )
    .await;
    assert_eq!(result.json()["result"]["structuredContent"]["key"], "APP_ENV");
    app.get("/agents")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("grants", 0);
    Ok(())
}

#[laravel::test]
async fn a_grant_stops_working_when_its_owner_leaves_the_workspace(app: Application) -> laravel::Result<()> {
    use app::models::Membership;
    use laravel::model::joined;
    let (user, _) = support::owner().await?;
    let team = Team::factory().create().await?;
    user.teams()
        .attach((team.id, joined!(Membership { role: TeamRole::Admin })))
        .await?;
    let client = register(&app).await;
    let pair = credentials(&app, &user, &team, &client, "read").await;
    check(&app, &pair).await.assert_ok();
    user.teams().detach(team.id).await?;
    check(&app, &pair).await.assert_status(401);
    Ok(())
}

#[laravel::test]
async fn removing_a_member_ends_their_connections_and_unused_codes(app: Application) -> laravel::Result<()> {
    use app::actions::team_members;
    use app::models::Membership;
    use laravel::model::joined;
    let (owner, team) = support::owner().await?;
    let (user, own) = support::owner().await?;
    user.teams()
        .attach((team.id, joined!(Membership { role: TeamRole::Admin })))
        .await?;
    let client = register(&app).await;
    let pair = credentials(&app, &user, &team, &client, "read").await;
    let other_team = credentials(&app, &user, &own, &client, "read").await;
    let unused = code(&app, &user, &team, &client, "read").await;
    let member = user.teams().joined().find(team.id).await?.unwrap().join.public_id;

    // A lower role is enough to stop them.
    team_members::change_role(&owner, team.id, member, TeamRole::Deployer).await?;
    check(&app, &pair).await.assert_status(401);

    team_members::remove(&owner, team.id, member).await?;
    check(&app, &pair).await.assert_status(401);
    token(
        &app,
        json!({"grant_type":"refresh_token","client_id":client,"refresh_token":pair["refresh_token"]}),
    )
    .await
    .assert_status(400)
    .assert_json_path("error", "invalid_grant");
    token(&app, exchange(&client, &unused))
        .await
        .assert_status(400)
        .assert_json_path("error", "invalid_grant");
    let live = OAuthGrant::query()
        .filter(OAuthGrant::revoked_at.is_null())
        .pluck(OAuthGrant::team_id)
        .await?;
    assert_eq!(live, [own.id]);
    check(&app, &other_team).await.assert_ok();
    // Joining again does not bring them back.
    user.teams()
        .attach((team.id, joined!(Membership { role: TeamRole::Admin })))
        .await?;
    check(&app, &pair).await.assert_status(401);
    Ok(())
}

#[laravel::test]
async fn allowing_an_app_asks_to_confirm_and_the_answer_can_be_sent_again(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let client = register(&app).await;
    let page = app.get(authorize(&client)).acting_as(&user).await;
    let nonce = page.assert_inertia().page().props["nonce"].as_str().unwrap().to_owned();
    let team_id = team.public_id.to_string();
    let form = |decision| {
        [
            ("nonce", nonce.clone()),
            ("decision", String::from(decision)),
            ("team_id", team_id.clone()),
            ("scope", "read".to_owned()),
        ]
    };
    app.post("/oauth/authorize")
        .acting_as(&user)
        .with_cookies_from(&page)
        .form(form("allow"))
        .await
        .assert_status(423)
        .assert_header("x-sokmo-confirm", "password");
    app.assert_database_empty("oauth_grants").await;
    app.post("/oauth/authorize")
        .signed_in_as(&user)
        .with_cookies_from(&page)
        .form(form("allow"))
        .await
        .assert_redirect_to("/oauth/allowed");

    // Saying no gives nothing away, so it does not ask.
    let page = app.get(authorize(&client)).acting_as(&user).await;
    let nonce = page.assert_inertia().page().props["nonce"].as_str().unwrap().to_owned();
    app.post("/oauth/authorize")
        .acting_as(&user)
        .with_cookies_from(&page)
        .form([("nonce", nonce.as_str()), ("decision", "deny")])
        .await
        .assert_redirect_contains("error=access_denied");
    Ok(())
}

async fn apps(app: &Application, user: &User) -> Value {
    app.get("/agents").acting_as(user).await.assert_inertia().page().props["grants"].clone()
}

#[laravel::test]
async fn the_page_after_allow_names_the_app_and_only_leaving_it_makes_the_code(
    app: Application,
) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let client = register(&app).await;
    let response = allow(&app, &user, &team, &client, "deploy").await;
    app.assert_database_has("audit_logs", json!({"action":"oauth.grant","target":"Claude Code"}))
        .await;

    let page = allowed_page(&app, &user, &response).await;
    page.assert_inertia()
        .equals("app.client_name", "Claude Code")
        .equals("app.redirect_host", "localhost:52341")
        .equals("app.workspace", &team.name)
        .equals("app.scope", "deploy");
    let props = serde_json::to_string(&page.assert_inertia().page().props)?;
    assert!(!props.contains(CHALLENGE) && !props.contains("a&b") && !props.contains("/callback"));
    app.assert_database_empty("oauth_codes").await;

    // The code's minute starts when the browser leaves, not at Allow.
    app.travel(4.minutes());
    let gone = go_on(&app, &user, &page, &page_nonce(&page)).await;
    gone.assert_redirect_contains(CALLBACK)
        .assert_redirect_contains("code=")
        .assert_header("cache-control", "no-store")
        .assert_header("x-frame-options", "DENY")
        .assert_header("referrer-policy", "no-referrer")
        .assert_session_missing("oauth.allowed");
    let location = Url::parse(gone.header("location").unwrap())?;
    let raw = location
        .query_pairs()
        .find(|(key, _)| key == "code")
        .unwrap()
        .1
        .into_owned();
    app.travel(50.seconds());
    token(&app, exchange(&client, &raw)).await.assert_ok();
    let after = allowed_page(&app, &user, &gone).await;
    after.assert_inertia().equals("app", Value::Null);
    let shown = serde_json::to_string(&after.assert_inertia().page().props)? + &apps(&app, &user).await.to_string();
    assert!(!shown.contains(&raw));
    Ok(())
}

#[laravel::test]
async fn continuing_works_once_even_when_the_session_brings_the_answer_back(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let client = register(&app).await;
    let response = allow(&app, &user, &team, &client, "read").await;
    let page = allowed_page(&app, &user, &response).await;
    let nonce = page_nonce(&page);
    let mut kept = Value::Null;
    page.assert_session_where("oauth.allowed", |value: Value| {
        kept = value;
        true
    });

    go_on(&app, &user, &page, "another")
        .await
        .assert_redirect_to("/oauth/allowed");
    go_on(&app, &user, &page, &nonce)
        .await
        .assert_redirect_contains("code=");
    go_on(&app, &user, &page, &nonce)
        .await
        .assert_redirect_to("/oauth/allowed");
    // An overlapping request can save the session as it was before.
    let restored = app
        .post("/oauth/allowed")
        .acting_as(&user)
        .with_session(json!({"oauth":{"allowed":kept}}))
        .form([("nonce", nonce.as_str())])
        .await;
    restored.assert_redirect_to("/oauth/allowed");
    allowed_page(&app, &user, &restored)
        .await
        .assert_inertia()
        .equals("app", Value::Null);
    assert_eq!(OAuthCode::query().count().await?, 1);
    Ok(())
}

#[laravel::test]
async fn only_the_session_and_person_that_allowed_can_continue(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (other, _) = support::owner().await?;
    let client = register(&app).await;
    let page = allowed_page(&app, &user, &allow(&app, &user, &team, &client, "read").await).await;
    let nonce = page_nonce(&page);
    app.post("/oauth/allowed")
        .acting_as(&user)
        .form([("nonce", nonce.as_str())])
        .await
        .assert_redirect_to("/oauth/allowed");
    go_on(&app, &other, &page, &nonce)
        .await
        .assert_redirect_to("/oauth/allowed");
    app.post("/oauth/allowed")
        .form([("nonce", nonce.as_str())])
        .await
        .assert_redirect_to("/login");
    app.assert_database_empty("oauth_codes").await;
    go_on(&app, &user, &page, &nonce)
        .await
        .assert_redirect_contains("code=");
    Ok(())
}

#[laravel::test]
async fn an_app_that_never_comes_back_expires_and_cannot_be_used_later(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let client = register(&app).await;

    // The browser never left the page.
    let page = allowed_page(&app, &user, &allow(&app, &user, &team, &client, "read").await).await;
    let nonce = page_nonce(&page);
    assert_eq!(apps(&app, &user).await[0]["state"], "waiting");
    app.travel(5.minutes());
    assert_eq!(apps(&app, &user).await[0]["state"], "expired");
    go_on(&app, &user, &page, &nonce)
        .await
        .assert_redirect_to("/oauth/allowed");
    app.assert_database_empty("oauth_codes").await;

    // Allowing it again replaces the one that is over. This time the app does not use its code.
    let raw = code(&app, &user, &team, &client, "read").await;
    let listed = apps(&app, &user).await;
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["state"], "waiting");
    app.travel(61.seconds());
    assert_eq!(apps(&app, &user).await[0]["state"], "expired");
    oauth::prune().await?;
    assert_eq!(apps(&app, &user).await[0]["state"], "expired");
    token(&app, exchange(&client, &raw)).await.assert_status(400);

    app.travel(1.hours());
    assert_eq!(apps(&app, &user).await, json!([]));
    oauth::prune().await?;
    assert_eq!(
        OAuthGrant::query()
            .filter(OAuthGrant::revoked_at.is_null())
            .count()
            .await?,
        0
    );
    app.assert_database_empty("oauth_codes").await;
    Ok(())
}

#[laravel::test]
async fn a_grant_removed_or_a_role_lost_before_continuing_gives_no_code(app: Application) -> laravel::Result<()> {
    use app::models::Membership;
    use laravel::model::joined;
    let (user, _) = support::owner().await?;
    let team = Team::factory().create().await?;
    user.teams()
        .attach((team.id, joined!(Membership { role: TeamRole::Admin })))
        .await?;
    let client = register(&app).await;
    for removed in [true, false] {
        let page = allowed_page(&app, &user, &allow(&app, &user, &team, &client, "read").await).await;
        if removed {
            let grant = OAuthGrant::query().first_or_fail().await?;
            oauth::disconnect(&grant, &user).await?;
        } else {
            user.teams().detach(team.id).await?;
        }
        go_on(&app, &user, &page, &page_nonce(&page))
            .await
            .assert_redirect_contains(CALLBACK)
            .assert_redirect_contains("error=access_denied")
            .assert_redirect_contains("state=a%26b");
    }
    app.assert_database_empty("oauth_codes").await;
    Ok(())
}

#[laravel::test]
async fn the_agents_page_follows_an_app_from_allow_to_its_first_call(app: Application) -> laravel::Result<()> {
    use app::models::Membership;
    use laravel::model::joined;
    let (user, team) = support::owner().await?;
    let colleague = User::factory().create().await?;
    colleague
        .teams()
        .attach((team.id, joined!(Membership { role: TeamRole::Admin })))
        .await?;
    let mut colleague = User::find_or_fail(colleague.id).await?;
    update!(colleague {
        current_team_id: team.id
    })
    .await?;
    let (stranger, _) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let client = register(&app).await;

    let raw = code(&app, &user, &team, &client, "read").await;
    let waiting = apps(&app, &user).await;
    assert_eq!(waiting[0]["state"], "waiting");
    assert_eq!(waiting[0]["examples"], json!([]));
    assert_eq!(apps(&app, &colleague).await, json!([]));

    let pair = token(&app, exchange(&client, &raw)).await.assert_ok().json();
    // Clients list the tools as soon as they connect. That is not a call yet.
    app.post("/mcp")
        .token(pair["access_token"].as_str().unwrap())
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .body(json!({"id":1,"jsonrpc":"2.0","method":"tools/list"}).to_string())
        .await
        .assert_ok();
    let ready = apps(&app, &user).await;
    assert_eq!(ready[0]["state"], "connected");
    assert!(ready[0]["last_used_at"].is_string());
    assert_eq!(
        ready[0]["examples"],
        json!([
            "Which of my sites are down?",
            format!("What happened in the last deploy of {}?", site.domain),
            "How busy are my servers?"
        ])
    );
    let seen = apps(&app, &colleague).await;
    assert_eq!(seen[0]["state"], "connected");
    assert_eq!((&seen[0]["mine"], &seen[0]["examples"]), (&json!(false), &json!([])));
    assert_eq!(apps(&app, &stranger).await, json!([]));

    check(&app, &pair).await.assert_ok();
    assert_eq!(apps(&app, &user).await[0]["examples"], json!([]));
    Ok(())
}

fn requiring_two_factor() -> Application {
    app::testing::configure()
        .with_env("SOKMO_REQUIRE_TWO_FACTOR", "true")
        .create()
}

#[laravel::test(app = requiring_two_factor)]
async fn a_panel_that_requires_two_factor_requires_it_to_allow_and_to_continue(
    app: Application,
) -> laravel::Result<()> {
    use app::models::Membership;
    use laravel::model::joined;
    let client = register(&app).await;
    // Their own team does not ask a deployer for it, so consent itself has to.
    let (deployer, _) = support::member(TeamRole::Deployer).await?;
    let team = Team::factory().create().await?;
    deployer
        .teams()
        .attach((team.id, joined!(Membership { role: TeamRole::Admin })))
        .await?;
    decide(&app, &deployer, &team, &authorize(&client), "read", "allow")
        .await
        .assert_redirect_contains("error=access_denied");
    app.assert_database_empty("oauth_grants").await;

    let (owner, _) = support::owner().await?;
    app.get("/oauth/allowed")
        .acting_as(&owner)
        .await
        .assert_redirect_to("/settings/security");
    app.post("/oauth/allowed")
        .acting_as(&owner)
        .form([("nonce", "any")])
        .await
        .assert_redirect_to("/settings/security");
    Ok(())
}
