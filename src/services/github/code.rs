use sokmo_github::{RepoName, Secret, TokenRequest};

use super::{GitHub, GitHubApp, github_error};
use crate::models::{NextPush, Site};

impl GitHub {
    /// The signed address of the code of one commit. It ends after five minutes, so ask for it right before
    /// the download, and never save or log it.
    ///
    /// The error is written for the deploy log.
    pub async fn archive_url(&self, site: &Site, sha: &str) -> laravel::Result<Secret> {
        let (repo, token) = self.code_of(site).await?;
        self.client.archive_url(&token, &repo, sha).await.map_err(github_error)
    }

    /// The newest commit of the site's branch. `None` when GitHub has no such branch.
    ///
    /// The error is written for a person.
    pub async fn branch_head(&self, site: &Site) -> laravel::Result<Option<NextPush>> {
        let (repo, token) = self.code_of(site).await?;
        let head = self.client.branch_head(&token, &repo, &site.branch).await;
        Ok(head.map_err(github_error)?.map(|head| NextPush {
            sha: head.sha,
            message: head.message,
            unsure_since: None,
        }))
    }

    /// A token that reads the code of the site's repository, and nothing else.
    pub(super) async fn code_of(&self, site: &Site) -> laravel::Result<(RepoName, Secret)> {
        let Some(app) = GitHubApp::first_where(GitHubApp::team_id.eq(site.team_id)).await? else {
            return Err(laravel::Error::msg(
                "This team has no GitHub App yet. Register one on the GitHub page first.",
            ));
        };
        let Some(installation) = app.installation_id else {
            return Err(laravel::Error::msg(format!(
                "The GitHub App is not installed on {}. Install it from the GitHub page.",
                site.repository
            )));
        };
        let scope = TokenRequest {
            permissions: [("contents".into(), "read".into())].into(),
            ..TokenRequest::default()
        };
        let (token, repository) = self.open(&app, installation, site, scope).await?;
        Ok((repository.name, token))
    }
}
