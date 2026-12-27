//! What GitHub says about the team's app now. The panel only hears of an uninstalled app by a webhook, and of a
//! deleted one never.

use std::collections::BTreeMap;
use std::time::Duration;

use laravel::db;
use serde::Serialize;
use sokmo_github::{AccessibleRepository, Error};

use super::GitHub;
use super::discovery::app_auth;
use crate::models::GitHubApp;

const TIME: Duration = Duration::from_secs(12);

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Connection {
    /// Its owner deleted the app on GitHub.
    Deleted,
    /// The app is there and may not read any repository.
    NotInstalled,
    Installed {
        /// The person or organization that has the repositories.
        account: String,
        repositories: Vec<Repository>,
        /// Where GitHub lets a person choose the repositories.
        settings_url: String,
        /// What the account allowed the app. The owner of an app can change that on GitHub.
        permissions: BTreeMap<String, String>,
    },
    /// GitHub gave no answer that says something about the app.
    Unknown,
}

#[derive(Serialize)]
pub struct Repository {
    full_name: String,
    sites: i64,
}

#[derive(laravel::db::FromRow)]
struct Deployed {
    repository_id: Option<i64>,
    name: String,
    sites: i64,
}

impl GitHub {
    pub async fn connection(&self, app: &GitHubApp) -> Connection {
        match tokio::time::timeout(TIME.min(self.answers_within), self.ask_connection(app)).await {
            Ok(Ok(connection)) => connection,
            Ok(Err(error)) => {
                tracing::info!(team_id = app.team_id, %error, "GitHub did not say how the app is connected");
                Connection::Unknown
            }
            Err(_) => Connection::Unknown,
        }
    }

    async fn ask_connection(&self, app: &GitHubApp) -> laravel::Result<Connection> {
        let auth = app_auth(app)?;
        if let Some(id) = app.installation_id {
            match self.client.installation(&auth, id).await {
                Ok(installation) => {
                    let account = installation.account.login.clone();
                    let catalog = self.catalog(app, true, Some(installation.account)).await?;
                    return Ok(Connection::Installed {
                        account,
                        repositories: with_sites(app.team_id, catalog.repositories).await?,
                        settings_url: catalog.settings_url,
                        permissions: installation.permissions,
                    });
                }
                Err(Error::Api { status: 404, .. }) => {}
                Err(error) => return Err(super::github_error(error)),
            }
        }
        Ok(if self.client.knows(&auth).await.map_err(super::github_error)? {
            Connection::NotInstalled
        } else {
            Connection::Deleted
        })
    }
}

/// A repository keeps its id when it is renamed, and another one can take its name. The name counts only for a site
/// whose id was never seen.
async fn with_sites(team_id: u64, repositories: Vec<AccessibleRepository>) -> laravel::Result<Vec<Repository>> {
    let team_id = i64::try_from(team_id)?;
    let deployed: Vec<Deployed> = db::query!(
        "SELECT repository_id, lower(repository) AS name, count(*) AS sites FROM sites
         WHERE team_id = {team_id} GROUP BY repository_id, lower(repository)"
    )
    .select_as()
    .await?;
    Ok(repositories
        .into_iter()
        .map(|repository| {
            let id = repository.id.and_then(|id| i64::try_from(id).ok());
            let name = repository.full_name.to_lowercase();
            let sites = deployed.iter().filter(|row| match (row.repository_id, id) {
                (Some(row), Some(id)) => row == id,
                _ => row.name == name,
            });
            Repository {
                sites: sites.map(|row| row.sites).sum(),
                full_name: repository.full_name,
            }
        })
        .collect())
}
