//! The Connections page: what the team connected Sokmo to, and how each one is doing.
//!
//! The first view uses only local facts. GitHub's webhook address is checked after the page opens.

use laravel::db;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Serialize;

use crate::actions::oauth;
use crate::models::{
    AccessToken, DigitaloceanAccount, DigitaloceanAccountPolicy, Droplet, GitHubApp, GitHubAppPolicy, OAuthGrant,
    StorageConnectionPolicy, User,
};
use crate::services::github::GitHub;

#[derive(Serialize)]
struct GitHubState {
    registered: bool,
    installed: bool,
}

#[derive(Serialize)]
struct StorageState {
    buckets: usize,
    untested: usize,
    failed: Vec<FailedBucket>,
}

#[derive(db::FromRow)]
struct Bucket {
    name: String,
    tested: bool,
    test_error: Option<String>,
}

#[derive(Serialize)]
struct FailedBucket {
    name: String,
    error: String,
}

#[derive(Serialize)]
struct AiState {
    apps: u64,
    tokens: u64,
    /// An app this person allowed that has not collected its key yet, or never did.
    waiting: Option<String>,
    expired: Option<String>,
}

#[derive(Serialize)]
struct DigitalOceanState {
    connected: bool,
    problem: Option<&'static str>,
}

pub async fn index(Authenticated(user): Authenticated<User>, client: Inject<GitHub>) -> laravel::Result<Page> {
    user.authorize(StorageConnectionPolicy::view_any, ()).await?;
    let team_id = user.current_team_id;
    let opens_github = user.can(GitHubAppPolicy::manage, ()).await?;
    let opens_digitalocean = user.can(DigitaloceanAccountPolicy::manage, ()).await?;
    let can_manage = user.can(StorageConnectionPolicy::create, ()).await?;

    let github = if opens_github {
        Some(github(team_id).await?)
    } else {
        None
    };
    head::merge(Head::new().title("Connections"));

    Ok(inertia::render(
        "Connections/Index",
        props! {
            if let Some(github) = github {
                if github.installed {
                    pushes => inertia::defer(async move || client.push_status(team_id).await),
                }
                github,
            }
            storage => storage(team_id).await?,
            ai => ai(&user, team_id).await?,
            if opens_digitalocean {
                digitalocean => digitalocean(team_id).await?,
            }
            can_manage,
        },
    ))
}

async fn github(team_id: u64) -> laravel::Result<GitHubState> {
    let installations = GitHubApp::query()
        .filter(GitHubApp::team_id.eq(team_id))
        .pluck(GitHubApp::installation_id)
        .await?;
    Ok(GitHubState {
        registered: !installations.is_empty(),
        installed: installations.iter().any(Option::is_some),
    })
}

async fn storage(team_id: u64) -> laravel::Result<StorageState> {
    let team_id = i64::try_from(team_id)?;
    let buckets: Vec<Bucket> = db::query!(
        "SELECT name, tested_at IS NOT NULL AS tested, test_error
        FROM storage_connections WHERE team_id = {team_id} ORDER BY id"
    )
    .select_as()
    .await?;
    Ok(StorageState {
        buckets: buckets.len(),
        untested: buckets.iter().filter(|bucket| !bucket.tested).count(),
        failed: buckets
            .into_iter()
            .filter_map(|bucket| {
                Some(FailedBucket {
                    error: bucket.test_error?,
                    name: bucket.name,
                })
            })
            .collect(),
    })
}

async fn ai(user: &User, team_id: u64) -> laravel::Result<AiState> {
    let (mut waiting, mut expired) = (None, None);
    for (grant, can_finish) in oauth::unfinished(user).await? {
        let newest = if can_finish { &mut waiting } else { &mut expired };
        newest.get_or_insert_with(|| grant.client.name.clone());
    }
    Ok(AiState {
        apps: OAuthGrant::connected(team_id).count().await?,
        tokens: AccessToken::usable(team_id).count().await?,
        waiting,
        expired,
    })
}

async fn digitalocean(team_id: u64) -> laravel::Result<DigitalOceanState> {
    let token_changed_at = DigitaloceanAccount::query()
        .filter(DigitaloceanAccount::team_id.eq(team_id))
        .value(DigitaloceanAccount::token_changed_at)
        .await?;
    Ok(DigitalOceanState {
        connected: token_changed_at.is_some(),
        problem: match token_changed_at {
            Some(since) => Droplet::token_problem(team_id, since).await?,
            None => None,
        },
    })
}
