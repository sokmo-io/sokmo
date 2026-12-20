//! GitHub REST calls against the fake HTTP client.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::json;
use sokmo_github::{API_VERSION, AppAuth, Error, FakeHttpClient, GitHubClient, Method, RepoName, Secret, TokenRequest};

const PRIVATE_KEY: &str = include_str!("fixtures/test-app-key.pem");

fn client() -> GitHubClient<FakeHttpClient> {
    GitHubClient::new(FakeHttpClient::new())
}

fn app() -> AppAuth {
    AppAuth::from_pem("Iv23liExampleClientId", &Secret::new(PRIVATE_KEY)).unwrap()
}

fn artifact(id: u64, name: &str, expired: bool) -> serde_json::Value {
    json!({
        "id": id,
        "node_id": "MDg6QXJ0aWZhY3QxMQ==",
        "name": name,
        "size_in_bytes": 556 + id,
        "url": format!("https://api.github.com/repos/acme/shop/actions/artifacts/{id}"),
        "archive_download_url": format!("https://api.github.com/repos/acme/shop/actions/artifacts/{id}/zip"),
        "expired": expired,
        "created_at": "2026-12-19T02:04:00Z",
        "expires_at": "2027-03-19T02:04:00Z",
        "updated_at": "2026-12-19T02:04:00Z",
        "digest": "sha256:cfc3236bdad15b5898bca8408945c9e19e1917da8704adc20eaa618444290a8c",
        "workflow_run": {
            "id": 30433642,
            "repository_id": 42,
            "head_repository_id": 42,
            "head_branch": "main",
            "head_sha": "a3f9c2d4e5b6a7980123456789abcdef01234567"
        }
    })
}

#[tokio::test]
async fn token_exchange_sends_the_jwt_and_parses_the_token() {
    let client = client();
    client.http().respond(
        201,
        json!({
            "token": "ghs_16C7e42F292c6912E7710c838347Ae178B4a",
            "expires_at": "2026-12-19T03:00:00Z",
            "permissions": { "actions": "read" },
            "repository_selection": "selected"
        })
        .to_string(),
    );
    let repo = RepoName::parse("acme/shop").unwrap();

    let token = client
        .installation_token(&app(), 1_234_567, &TokenRequest::artifacts_for(&repo))
        .await
        .unwrap();

    assert_eq!(token.token.expose(), "ghs_16C7e42F292c6912E7710c838347Ae178B4a");
    assert_eq!(token.expires_at, "2026-12-19T03:00:00Z");
    assert!(!format!("{token:?}").contains("ghs_"));

    let requests = client.http().requests();
    let request = &requests[0];
    assert_eq!(request.method, Method::Post);
    assert_eq!(
        request.url,
        "https://api.github.com/app/installations/1234567/access_tokens"
    );
    assert_eq!(request.header("accept"), Some("application/vnd.github+json"));
    assert_eq!(request.header("x-github-api-version"), Some(API_VERSION));
    assert_eq!(request.header("user-agent"), Some("sokmo"));
    assert!(request.bearer.as_ref().unwrap().expose().starts_with("eyJ"));
    let body: serde_json::Value = serde_json::from_slice(request.body.as_ref().unwrap()).unwrap();
    assert_eq!(
        body,
        json!({ "repositories": ["shop"], "permissions": { "actions": "read" } })
    );
    assert!(!format!("{request:?}").contains("eyJ"));
}

#[tokio::test]
async fn an_unscoped_token_request_sends_an_empty_object() {
    let client = client();
    client
        .http()
        .respond(201, r#"{"token":"ghs_x","expires_at":"2026-12-19T03:00:00Z"}"#);

    client
        .installation_token(&app(), 1, &TokenRequest::default())
        .await
        .unwrap();

    assert_eq!(client.http().requests()[0].body.as_deref(), Some(&b"{}"[..]));
}

#[tokio::test]
async fn token_exchange_errors_carry_githubs_message() {
    let client = client();
    client.http().respond(
        404,
        r#"{"message":"Not Found","documentation_url":"https://docs.github.com"}"#,
    );

    let error = client
        .installation_token(&app(), 9, &TokenRequest::default())
        .await
        .unwrap_err();

    assert!(matches!(error, Error::Api { status: 404, ref message } if message == "Not Found"));
}

#[tokio::test]
async fn transport_failures_surface() {
    let client = client();
    client.http().fail("connection refused");

    let error = client
        .installation_token(&app(), 9, &TokenRequest::default())
        .await
        .unwrap_err();

    assert!(matches!(error, Error::Transport(_)));
}

#[tokio::test]
async fn manifest_code_exchange_returns_redacted_credentials() {
    let client = client();
    client.http().respond(
        201,
        json!({
            "id": 99,
            "slug": "sokmo-acme",
            "node_id": "MDM6QXBwNTk=",
            "owner": { "login": "acme", "id": 7 },
            "name": "Sokmo Acme",
            "client_id": "Iv23liExampleClientId",
            "client_secret": "1234567890abcdef1234567890abcdef12345678",
            "webhook_secret": "e340154128314309424b7c8e90325147d99fdafa",
            "pem": PRIVATE_KEY,
            "html_url": "https://github.com/apps/sokmo-acme",
            "permissions": { "actions": "read", "contents": "read", "metadata": "read" },
            "events": ["push", "workflow_run"]
        })
        .to_string(),
    );

    let credentials = client
        .exchange_manifest_code("a180b1a3d263c81bc6441d7b990bae27d4c10679")
        .await
        .unwrap();

    assert_eq!(credentials.id, 99);
    assert_eq!(credentials.jwt_issuer(), "Iv23liExampleClientId");
    assert_eq!(
        credentials.install_url().as_deref(),
        Some("https://github.com/apps/sokmo-acme/installations/new")
    );
    assert_eq!(
        credentials.webhook_secret.as_ref().unwrap().expose(),
        "e340154128314309424b7c8e90325147d99fdafa"
    );
    AppAuth::from_pem(credentials.jwt_issuer(), &credentials.pem).unwrap();

    let debug = format!("{credentials:?}");
    for secret in ["1234567890abcdef", "e340154128", "BEGIN RSA"] {
        assert!(!debug.contains(secret), "{secret} leaked into Debug");
    }

    let request = &client.http().requests()[0];
    assert_eq!(request.method, Method::Post);
    assert_eq!(
        request.url,
        "https://api.github.com/app-manifests/a180b1a3d263c81bc6441d7b990bae27d4c10679/conversions"
    );
    assert!(request.bearer.is_none());
    assert!(!format!("{request:?}").contains("a180b1a3"));
}

#[tokio::test]
async fn artifact_lookup_picks_the_artifact_named_for_the_site() {
    let client = client();
    client.http().respond(
        200,
        json!({
            "total_count": 3,
            "artifacts": [
                artifact(11, "shop.example.com", false),
                artifact(12, "coverage", false),
                artifact(13, "shop.example.com-debug", false)
            ]
        })
        .to_string(),
    );
    let repo = RepoName::parse("acme/shop").unwrap();
    let token = Secret::new("ghs_token");

    let found = client
        .find_run_artifact(&token, &repo, 30_433_642, "shop.example.com")
        .await
        .unwrap();

    assert_eq!(found.id, 11);
    assert_eq!(found.size_in_bytes, 567);
    assert_eq!(
        found.workflow_run.unwrap().head_sha.as_deref(),
        Some("a3f9c2d4e5b6a7980123456789abcdef01234567")
    );

    let request = &client.http().requests()[0];
    assert_eq!(request.method, Method::Get);
    assert_eq!(
        request.url,
        "https://api.github.com/repos/acme/shop/actions/runs/30433642/artifacts?per_page=100&page=1&name=shop.example.com"
    );
    assert_eq!(request.bearer.as_ref().unwrap().expose(), "ghs_token");
}

#[tokio::test]
async fn artifact_lookup_prefers_the_newest_unexpired_match() {
    let client = client();
    client.http().respond(
        200,
        json!({
            "total_count": 3,
            "artifacts": [
                artifact(20, "shop.example.com", false),
                artifact(22, "shop.example.com", true),
                artifact(21, "shop.example.com", false)
            ]
        })
        .to_string(),
    );
    let repo = RepoName::parse("acme/shop").unwrap();

    let found = client
        .find_run_artifact(&Secret::new("t"), &repo, 1, "shop.example.com")
        .await
        .unwrap();

    assert_eq!(found.id, 21);
}

#[tokio::test]
async fn artifact_lookup_reports_missing_and_expired() {
    let client = client();
    let repo = RepoName::parse("acme/shop").unwrap();
    client
        .http()
        .respond(200, json!({ "total_count": 0, "artifacts": [] }).to_string());
    client.http().respond(
        200,
        json!({ "total_count": 1, "artifacts": [artifact(30, "shop.example.com", true)] }).to_string(),
    );

    let missing = client
        .find_run_artifact(&Secret::new("t"), &repo, 1, "shop.example.com")
        .await
        .unwrap_err();
    let expired = client
        .find_run_artifact(&Secret::new("t"), &repo, 1, "shop.example.com")
        .await
        .unwrap_err();

    assert!(matches!(missing, Error::ArtifactNotFound(ref name) if name == "shop.example.com"));
    assert!(matches!(expired, Error::ArtifactExpired(ref name) if name == "shop.example.com"));
}

#[tokio::test]
async fn artifact_listing_follows_pages() {
    let client = client();
    let first: Vec<_> = (1..=100).map(|id| artifact(id, "other", false)).collect();
    client
        .http()
        .respond(200, json!({ "total_count": 101, "artifacts": first }).to_string());
    client.http().respond(
        200,
        json!({ "total_count": 101, "artifacts": [artifact(101, "shop.example.com", false)] }).to_string(),
    );
    let repo = RepoName::parse("acme/shop").unwrap();

    let all = client
        .list_run_artifacts(&Secret::new("t"), &repo, 1, None)
        .await
        .unwrap();

    assert_eq!(all.len(), 101);
    let requests = client.http().requests();
    assert_eq!(requests.len(), 2);
    assert!(requests[1].url.ends_with("?per_page=100&page=2"));
}

#[tokio::test]
async fn download_url_comes_from_the_redirect() {
    let client = client();
    let signed = "https://pipelines.actions.githubusercontent.com/abc/zip?sig=secret";
    client.http().redirect(302, signed);
    client.http().respond(410, r#"{"message":"Artifact has expired"}"#);
    client.http().respond(302, "");
    let repo = RepoName::parse("acme/shop").unwrap();
    let token = Secret::new("ghs_token");

    let url = client.artifact_download_url(&token, &repo, 11).await.unwrap();
    let gone = client.artifact_download_url(&token, &repo, 12).await.unwrap_err();
    let no_location = client.artifact_download_url(&token, &repo, 13).await.unwrap_err();

    assert_eq!(url.expose(), signed);
    assert!(!format!("{url:?}").contains("sig="));
    assert!(matches!(gone, Error::ArtifactExpired(_)));
    assert!(matches!(no_location, Error::MissingLocation));
    assert_eq!(
        client.http().requests()[0].url,
        "https://api.github.com/repos/acme/shop/actions/artifacts/11/zip"
    );
}

#[test]
fn repository_names_are_validated() {
    let repo = RepoName::parse("acme/shop.rs").unwrap();
    assert_eq!((repo.owner(), repo.name()), ("acme", "shop.rs"));
    assert_eq!(repo.to_string(), "acme/shop.rs");

    for bad in [
        "shop",
        "acme/../admin",
        "acme/..",
        "/shop",
        "acme/",
        "acme/sh op",
        "acme/shop?x=1",
        "a/b/c",
    ] {
        assert!(RepoName::parse(bad).is_err(), "{bad} should be rejected");
    }
}

#[tokio::test]
async fn a_custom_api_base_is_used() {
    let client = client()
        .with_api_base("https://ghe.example.com/api/v3/")
        .with_user_agent("sokmo-test");
    client
        .http()
        .respond(201, r#"{"token":"ghs_x","expires_at":"2026-12-19T03:00:00Z"}"#);

    client
        .installation_token(&app(), 5, &TokenRequest::default())
        .await
        .unwrap();

    let request = &client.http().requests()[0];
    assert_eq!(
        request.url,
        "https://ghe.example.com/api/v3/app/installations/5/access_tokens"
    );
    assert_eq!(request.header("user-agent"), Some("sokmo-test"));
}

/// The manifest code arrives in the redirect's query string, so it is attacker-controlled text. It must stay inside
/// `/app-manifests/{code}/conversions` and never reach GitHub as another path.
#[tokio::test]
async fn a_manifest_code_cannot_leave_its_path() {
    for code in [
        "..",
        "../../app/installations",
        "a/b",
        "a?b=1",
        "a#b",
        "",
        "x".repeat(200).as_str(),
    ] {
        let client = client();
        client.http().respond(201, "{}");

        let error = client.exchange_manifest_code(code).await.unwrap_err();

        assert!(matches!(error, Error::InvalidManifestCode), "{code:?} gave {error:?}");
        assert!(client.http().requests().is_empty(), "{code:?} was sent");
    }
}

/// The zip URL is handed to the downloader as is. Only an `https` redirect from GitHub is a download location; a
/// plain-HTTP URL would let anyone on the path swap the release.
#[tokio::test]
async fn a_download_location_must_be_an_https_redirect() {
    let client = client();
    client
        .http()
        .redirect(302, "http://pipelines.actions.githubusercontent.com/abc/zip");
    client.http().redirect(302, "/relative/zip");
    client.http().redirect(302, "file:///etc/passwd");
    client
        .http()
        .redirect(304, "https://pipelines.actions.githubusercontent.com/abc/zip");
    let repo = RepoName::parse("acme/shop").unwrap();
    let token = Secret::new("ghs_token");

    for _ in 0..3 {
        let error = client.artifact_download_url(&token, &repo, 11).await.unwrap_err();
        assert!(matches!(error, Error::InvalidLocation), "{error:?}");
        assert!(
            !error.to_string().contains("githubusercontent"),
            "the signed URL leaked: {error}"
        );
    }
    let not_a_redirect = client.artifact_download_url(&token, &repo, 11).await.unwrap_err();
    assert!(
        matches!(not_a_redirect, Error::Api { status: 304, .. }),
        "{not_a_redirect:?}"
    );
}

fn built(id: u64, sha: &str, branch: &str, expired: bool) -> serde_json::Value {
    let mut value = artifact(id, &format!("sokmo-{sha}"), expired);
    value["workflow_run"]["head_branch"] = json!(branch);
    value["workflow_run"]["head_sha"] = json!(sha);
    value
}

const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SHA_C: &str = "cccccccccccccccccccccccccccccccccccccccc";

#[tokio::test]
async fn the_latest_build_is_the_newest_unexpired_sokmo_artifact_on_the_branch() {
    let client = client();
    client.http().respond(
        200,
        json!({
            "total_count": 5,
            "artifacts": [
                built(50, SHA_C, "main", true),
                built(49, SHA_B, "feature", false),
                artifact(48, "coverage", false),
                built(47, SHA_A, "main", false),
                built(46, SHA_B, "main", false)
            ]
        })
        .to_string(),
    );
    let repo = RepoName::parse("acme/shop").unwrap();
    let token = Secret::new("ghs_token");

    let found = client
        .latest_branch_artifact(&token, &repo, "sokmo-", "main")
        .await
        .unwrap()
        .unwrap();

    assert_eq!(found.id, 47);
    assert_eq!(found.workflow_run.unwrap().head_sha.as_deref(), Some(SHA_A));
    assert_eq!(
        client.http().requests()[0].url,
        "https://api.github.com/repos/acme/shop/actions/artifacts?per_page=100"
    );
}

#[tokio::test]
async fn a_branch_without_builds_has_no_latest_build() {
    let client = client();
    client.http().respond(
        200,
        json!({ "total_count": 1, "artifacts": [built(49, SHA_B, "feature", false)] }).to_string(),
    );
    let repo = RepoName::parse("acme/shop").unwrap();

    let found = client
        .latest_branch_artifact(&Secret::new("ghs_token"), &repo, "sokmo-", "main")
        .await
        .unwrap();

    assert!(found.is_none());
}

#[tokio::test]
async fn an_artifact_is_found_by_name_across_the_repository() {
    let client = client();
    let name = format!("sokmo-{SHA_A}");
    client.http().respond(
        200,
        json!({ "total_count": 1, "artifacts": [built(47, SHA_A, "main", false)] }).to_string(),
    );
    let repo = RepoName::parse("acme/shop").unwrap();

    let found = client
        .find_repo_artifact(&Secret::new("ghs_token"), &repo, &name)
        .await
        .unwrap();

    assert_eq!(found.id, 47);
    assert_eq!(
        client.http().requests()[0].url,
        format!("https://api.github.com/repos/acme/shop/actions/artifacts?per_page=100&name={name}")
    );
}
