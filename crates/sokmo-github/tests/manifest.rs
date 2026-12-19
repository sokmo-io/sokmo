//! The App manifest and registration URL.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::json;
use sokmo_github::{AppManifest, registration_url};

#[test]
fn manifest_has_the_shape_github_expects() {
    let manifest = AppManifest::new(
        "Sokmo (panel.example.com)",
        "https://panel.example.com",
        "https://panel.example.com/github/webhook",
        "https://panel.example.com/github/manifest/callback",
    );
    let value: serde_json::Value = serde_json::from_str(&manifest.to_json().unwrap()).unwrap();

    assert_eq!(
        value,
        json!({
            "name": "Sokmo (panel.example.com)",
            "url": "https://panel.example.com",
            "hook_attributes": { "url": "https://panel.example.com/github/webhook", "active": true },
            "redirect_url": "https://panel.example.com/github/manifest/callback",
            "public": false,
            "default_events": ["push", "workflow_run"],
            "default_permissions": { "actions": "read", "contents": "read", "metadata": "read" }
        })
    );
}

#[test]
fn optional_fields_appear_when_set() {
    let manifest = AppManifest::new(
        "Sokmo",
        "https://p.example",
        "https://p.example/h",
        "https://p.example/r",
    )
    .setup_url("https://p.example/github/installed", true)
    .description("Deploys from GitHub Actions.");
    let value: serde_json::Value = serde_json::from_str(&manifest.to_json().unwrap()).unwrap();

    assert_eq!(value["setup_url"], "https://p.example/github/installed");
    assert_eq!(value["setup_on_update"], true);
    assert_eq!(value["description"], "Deploys from GitHub Actions.");
}

#[test]
fn registration_urls_for_users_and_organizations() {
    assert_eq!(
        registration_url(None, "abc 123").unwrap(),
        "https://github.com/settings/apps/new?state=abc+123"
    );
    assert_eq!(
        registration_url(Some("oyen-labs"), "s").unwrap(),
        "https://github.com/organizations/oyen-labs/settings/apps/new?state=s"
    );
    assert!(registration_url(Some("../evil"), "s").is_err());
    assert!(registration_url(Some("-bad"), "s").is_err());
}
