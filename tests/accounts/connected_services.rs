//! The Connections page: what is connected, what is wrong with it, and who sees which rows.

use crate::support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::support::s3::connection;
use app::models::{
    AccessToken, ApiToken, DigitaloceanAccount, Droplet, DropletProblem, DropletState, OAuthClient, OAuthGrant,
    OAuthToken, Server, StorageConnection, Team, TeamRole, TokenScope, User,
};
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

const PAGE: &str = "/connections";
const TOKEN: &str = "dop_v1_example_token_for_tests";

async fn open(app: &Application, user: &User) -> TestResponse {
    let response = app.get(PAGE).acting_as(user).await;
    response.assert_ok();
    response
}

async fn digitalocean(team: &Team) -> laravel::Result<DigitaloceanAccount> {
    create!(DigitaloceanAccount {
        team_id: team.id,
        token: ApiToken(TOKEN.to_owned()),
        token_changed_at: laravel::now().timestamp(),
    })
    .await
}

async fn droplet(team: &Team, problem: Option<DropletProblem>) -> laravel::Result<Droplet> {
    let server = Server::factory().recycle(team).create().await?;
    create!(Droplet {
        team_id: team.id,
        server_id: server.id,
        attempt: laravel::str::uuid(),
        state: if problem.is_some() {
            DropletState::Failed
        } else {
            DropletState::Active
        },
        problem,
        region: "nyc3",
        region_name: "New York 3",
        size: "s-1vcpu-1gb",
        image: "ubuntu-24-04-x64",
        price_monthly: "6",
    })
    .await
}

/// An app `user` allowed: with a key that lasts `key` hours from now, or none yet.
async fn allowed(user: &User, name: &str, key: Option<i64>) -> laravel::Result<OAuthGrant> {
    let client = create!(OAuthClient {
        client_id: laravel::str::random(20),
        kind: "dcr",
        name,
        redirect_uris: json!(["http://localhost:52341/callback"]),
    })
    .await?;
    let grant = create!(OAuthGrant {
        client_id: client.id,
        user_id: user.id,
        team_id: user.current_team_id,
        scope: TokenScope::Read,
        resource: "https://panel.example/mcp",
    })
    .await?;
    if let Some(hours) = key {
        create!(OAuthToken {
            hash: laravel::str::random(64),
            grant_id: grant.id,
            kind: "access",
            expires_at: laravel::now().plus(hours.hours()).timestamp(),
        })
        .await?;
    }
    Ok(grant)
}

#[laravel::test]
async fn guests_sign_in_first(app: Application) {
    app.get(PAGE).await.assert_redirect_to("/login");
}

#[laravel::test]
async fn a_new_team_has_nothing_connected(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    open(&app, &owner)
        .await
        .assert_inertia()
        .component("Connections/Index")
        .equals("github", json!({ "registered": false, "installed": false }))
        .equals("storage", json!({ "buckets": 0, "untested": 0, "failed": [] }))
        .equals(
            "ai",
            json!({ "apps": 0, "tokens": 0, "waiting": null, "expired": null }),
        )
        .equals("digitalocean", json!({ "connected": false, "problem": null }))
        .equals("can_manage", true);
    Ok(())
}

#[laravel::test]
async fn each_role_sees_only_what_it_may_open(app: Application) -> laravel::Result<()> {
    for role in [TeamRole::Viewer, TeamRole::Deployer, TeamRole::Admin, TeamRole::Owner] {
        let (user, _) = support::member(role).await?;
        let response = open(&app, &user).await;
        response.assert_inertia().equals("can_manage", role.can_manage());
        for (row, path) in [("github", "/github"), ("digitalocean", "/servers/create/digitalocean")] {
            assert_eq!(
                response.assert_inertia().prop(row).is_some(),
                role.can_manage(),
                "{row}"
            );
            app.get(path)
                .acting_as(&user)
                .await
                .assert_status(if role.can_manage() { 200 } else { 403 });
        }
    }
    Ok(())
}

#[laravel::test]
async fn it_says_what_is_connected_and_what_is_wrong(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (other_owner, other) = support::owner().await?;
    support::github_app(&team).await?;
    connection(&team, "https://s3.example.com").await?;
    let mut broken = connection(&team, "https://s3.example.com").await?;
    update!(broken {
        name: "Uploads",
        tested_at: Some(laravel::now().timestamp()),
        test_error: Some("The bucket does not exist.".to_owned()),
    })
    .await?;
    AccessToken::issue(&owner, "CI", TokenScope::Read).await?;
    let past = laravel::now().minus(1.hours()).timestamp();
    AccessToken::issue_until(&owner, "Old", TokenScope::Read, Some(past)).await?;
    AccessToken::issue_until(&owner, "Forever", TokenScope::Read, None).await?;
    allowed(&owner, "Claude Code", Some(1)).await?;
    allowed(&owner, "Gone", Some(-1)).await?;
    allowed(&owner, "Editor", None).await?;
    digitalocean(&team).await?;

    support::assert_page_hides(&app, &owner, PAGE, &[TOKEN, support::s3::ACCESS_KEY, support::s3::SECRET_KEY])
        .await
        .assert_inertia()
        .equals("github.registered", true)
        .equals(
            "storage",
            json!({ "buckets": 2, "untested": 1, "failed": [{ "name": "Uploads", "error": "The bucket does not exist." }] }),
        )
        .equals("ai", json!({ "apps": 1, "tokens": 2, "waiting": "Editor", "expired": null }))
        .equals("digitalocean", json!({ "connected": true, "problem": null }));

    app.travel(10.minutes());
    open(&app, &owner)
        .await
        .assert_inertia()
        .equals("ai.waiting", json!(null))
        .equals("ai.expired", "Editor");

    // Nothing of it reaches another team.
    assert_ne!(team.id, other.id);
    open(&app, &other_owner)
        .await
        .assert_inertia()
        .equals("github.registered", false)
        .equals("storage.buckets", 0)
        .equals("ai.apps", 0)
        .equals("ai.tokens", 0)
        .equals("digitalocean.connected", false);
    Ok(())
}

#[laravel::test]
async fn a_refused_token_shows_until_it_is_replaced_or_works_again(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let mut account = digitalocean(&team).await?;
    let problem = async || {
        let response = open(&app, &owner).await;
        response.assert_inertia().prop("digitalocean.problem").cloned().unwrap()
    };

    app.travel(1.minutes());
    droplet(&team, Some(DropletProblem::Limit)).await?;
    assert_eq!(problem().await, json!(null), "the token is fine, the account is full");

    app.travel(1.minutes());
    droplet(&team, Some(DropletProblem::Token)).await?;
    assert_eq!(problem().await, json!(DropletProblem::Token.message()));

    app.travel(1.minutes());
    droplet(&team, None).await?;
    assert_eq!(problem().await, json!(null), "a newer droplet was made with it");

    app.travel(1.minutes());
    droplet(&team, Some(DropletProblem::Scopes)).await?;
    assert_eq!(problem().await, json!(DropletProblem::Scopes.message()));

    app.travel(1.minutes());
    update!(account {
        token_changed_at: laravel::now().timestamp()
    })
    .await?;
    assert_eq!(problem().await, json!(null), "nobody used the new token yet");
    Ok(())
}

#[laravel::test]
async fn it_runs_as_many_queries_for_30_of_each_as_for_one(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    support::github_app(&team).await?;
    digitalocean(&team).await?;
    let add = async || -> laravel::Result<()> {
        connection(&team, "https://s3.example.com").await?;
        AccessToken::issue(&owner, "CI", TokenScope::Read).await?;
        allowed(&owner, "Claude Code", Some(1)).await?;
        allowed(&owner, "Editor", None).await?;
        droplet(&team, None).await?;
        Ok(())
    };
    add().await?;
    let queries = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&queries);
    db::listen(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    let count = async || {
        let before = queries.load(Ordering::SeqCst);
        open(&app, &owner).await;
        queries.load(Ordering::SeqCst) - before
    };

    // The first visit also notes when they were last active.
    count().await;
    let few = count().await;
    for _ in 1..30 {
        add().await?;
    }
    let many = count().await;
    assert_eq!(StorageConnection::query().count().await?, 30);
    assert!(few > 0 && many <= few, "{few} queries with one of each, {many} with 30");
    assert!(many <= 30, "{many} queries");
    Ok(())
}
