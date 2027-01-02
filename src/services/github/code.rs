use sokmo_github::{RepoName, Secret, TokenRequest};

use super::{GitHub, GitHubApp, clock, github_error, too_slow};
use crate::models::{FoundFrontend, NextPush, Site};
use crate::services::recognise::TIME;

/// The code of one commit, for a build.
pub struct CodeToBuild {
    /// The signed address of it. It ends after five minutes, so ask for it right before the download, and never save
    /// or log it.
    pub link: Secret,
    /// What builds its frontend. `None` when GitHub did not say it.
    pub frontend: Option<FoundFrontend>,
}

impl CodeToBuild {
    pub fn builds_a_frontend(&self) -> bool {
        self.frontend.as_ref().is_some_and(|found| found.builds)
    }
}

impl GitHub {
    /// The error is written for the deploy log.
    pub async fn code_to_build(&self, site: &Site, sha: &str) -> laravel::Result<CodeToBuild> {
        let (repo, token) = self.code_of(site).await?;
        let link = self.client.archive_url(&token, &repo, sha).await;
        let link = link.map_err(github_error)?;
        let mut frontend = self.frontend_at(&token, &repo, sha).await;
        if frontend.is_err() {
            // Without it, a build of an app with a frontend ends early.
            frontend = self.frontend_at(&token, &repo, sha).await;
        }
        if let Err(error) = &frontend {
            tracing::warn!(site_id = site.id, %error, "could not read how the frontend is built");
        }
        Ok(CodeToBuild {
            link,
            frontend: frontend.ok(),
        })
    }

    /// Only the address of the code, once more.
    pub async fn link_to(&self, site: &Site, sha: &str) -> laravel::Result<Secret> {
        let (repo, token) = self.code_of(site).await?;
        let link = self.client.archive_url(&token, &repo, sha).await;
        link.map_err(github_error)
    }

    /// What builds the frontend on the branch of the site.
    pub async fn frontend_of(&self, site: &Site) -> laravel::Result<FoundFrontend> {
        let read = async {
            let (repo, token) = self.code_of(site).await?;
            self.frontend_at(&token, &repo, &site.branch).await
        };
        tokio::time::timeout(TIME, read)
            .await
            .unwrap_or_else(|_| Err(too_slow()))
    }

    /// The newest commit of the site's branch. `None` when GitHub has no such branch.
    ///
    /// The error is written for a person.
    pub async fn branch_head(&self, site: &Site) -> laravel::Result<Option<NextPush>> {
        let head = self.branch_head_and_clock(site).await?;
        Ok(head.map(|(head, _)| head))
    }

    /// The same, and how many seconds GitHub's clock is at most ahead of ours. See [`clock::most_ahead`].
    pub async fn branch_head_and_clock(&self, site: &Site) -> laravel::Result<Option<(NextPush, i64)>> {
        let (repo, token) = self.code_of(site).await?;
        let asked = laravel::now().timestamp();
        let head = self.client.branch_head(&token, &repo, &site.branch).await;
        Ok(head.map_err(github_error)?.map(|head| {
            let most_ahead = clock::most_ahead(asked, head.said_at.as_deref());
            let commit = NextPush {
                sha: head.sha,
                message: head.message,
                unsure_since: None,
            };
            (commit, most_ahead)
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
