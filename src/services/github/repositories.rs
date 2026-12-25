//! Which repository a site has. A name can go to somebody else after its owner gives it up, so the number that
//! GitHub gave the repository decides, and the name follows it.

use laravel::time::Timestamp;
use sokmo_github::webhook::InstallationRepository;
use sokmo_github::{AccessibleRepository, AppAuth, Error, RepoName, Secret, TokenRequest};

use super::{GitHub, github_error};
use crate::models::{GitHubApp, Site};

/// The site has a number, and the GitHub App may not read the repository with that number any more.
#[derive(Debug, thiserror::Error)]
#[error(
    "Sokmo can no longer reach {0} on GitHub. The owner deleted it or took it from the GitHub App. Give the app access \
     to it again."
)]
pub struct RepositoryLost(String);

/// A repository that the team's GitHub App may read, as GitHub calls it now.
#[derive(Clone, Debug)]
pub struct Repository {
    /// 0 when GitHub did not say it.
    pub id: u64,
    pub name: RepoName,
}

impl Repository {
    pub(super) fn listed(listed: &AccessibleRepository) -> Option<Self> {
        Some(Self {
            id: listed.id?,
            name: RepoName::parse(&listed.full_name).ok()?,
        })
    }

    fn of_token(listed: &InstallationRepository) -> Option<Self> {
        Some(Self {
            id: listed.id,
            name: RepoName::parse(&listed.full_name).ok()?,
        })
    }

    /// Keeps the number at the first contact, and later the name when the owner changed it. `false`: meanwhile the
    /// site got another number or name, so this answer is too old.
    pub(super) async fn remember(&self, site: &Site) -> laravel::Result<bool> {
        let name = self.name.to_string();
        let renamed = !site.repository.eq_ignore_ascii_case(&name);
        if site.repository_id == Some(self.id) && !renamed && site.repository_lost_at.is_none() {
            return Ok(true);
        }
        if renamed {
            tracing::info!(
                site_id = site.id,
                from = site.repository,
                to = name,
                "the repository has a new name"
            );
        }
        let row = Site::query().filter(Site::id.eq(site.id) & Site::repository.eq(&site.repository));
        let as_read = match site.repository_id {
            Some(id) => row.filter(Site::repository_id.eq(id)),
            None => row.filter(Site::repository_id.is_null()),
        };
        let written = as_read
            .update()
            .repository_id(self.id)
            .repository(if renamed { &name } else { &site.repository })
            .repository_lost_at(None::<Timestamp>)
            .await?;
        if written > 0 {
            return Ok(true);
        }
        let now = Site::find(site.id).await?;
        Ok(now.is_some_and(|now| now.repository_id == Some(self.id) && now.repository.eq_ignore_ascii_case(&name)))
    }
}

/// The site's repository among those that the app may read. The name counts only until the number is known: after
/// that, another repository can have it.
pub(super) fn of_site<'a>(site: &Site, repositories: &'a [Repository]) -> Option<&'a Repository> {
    repositories.iter().find(|one| match site.repository_id {
        Some(id) => one.id == id,
        None => one.name.to_string().eq_ignore_ascii_case(&site.repository),
    })
}

/// The page of the site says it from now on, until [`Repository::remember`] sees the repository again.
pub(super) async fn lose(site: &Site) -> laravel::Result<()> {
    if site.repository_lost_at.is_none() {
        Site::query()
            .filter(Site::id.eq(site.id) & Site::repository_id.eq(site.repository_id))
            .update()
            .repository_lost_at(laravel::now().timestamp())
            .await?;
    }
    Ok(())
}

impl GitHub {
    /// A token for the site's repository and nothing else.
    pub(super) async fn open(
        &self,
        app: &GitHubApp,
        installation_id: u64,
        site: &Site,
        scope: TokenRequest,
    ) -> laravel::Result<(Secret, Repository)> {
        if let Some(opened) = self.open_as_read(app, installation_id, site, scope.clone()).await? {
            return Ok(opened);
        }
        let site = Site::find_or_fail(site.id).await?;
        let opened = self.open_as_read(app, installation_id, &site, scope).await?;
        opened.ok_or_else(|| laravel::Error::msg("The repository of the site changed meanwhile. Try again."))
    }

    /// `None`: the site got another repository since it was read.
    async fn open_as_read(
        &self,
        app: &GitHubApp,
        installation_id: u64,
        site: &Site,
        scope: TokenRequest,
    ) -> laravel::Result<Option<(Secret, Repository)>> {
        let name = RepoName::parse(&site.repository).map_err(github_error)?;
        let auth = AppAuth::from_pem(app.jwt_issuer(), &Secret::new(app.private_key.as_str())).map_err(github_error)?;
        let ask = async |scope: TokenRequest| self.client.installation_token(&auth, installation_id, &scope).await;

        let token = match site.repository_id {
            Some(id) => ask(scope.of_id(id)).await,
            None => ask(scope.of_name(&name)).await,
        };
        let token = match token {
            // GitHub gives the same status for a permission that the app does not have.
            Err(Error::Api { status: 422, message })
                if site.repository_id.is_some() && !message.contains("permissions") =>
            {
                lose(site).await?;
                return Err(RepositoryLost(site.repository.clone()).into());
            }
            token => token.map_err(github_error)?,
        };
        if token.repositories.is_empty() {
            let id = site.repository_id.unwrap_or_default();
            return Ok(Some((token.token, Repository { id, name })));
        }
        let listed: Vec<_> = token.repositories.iter().filter_map(Repository::of_token).collect();
        // A token is narrowed by the short name alone, so the owner can be another one.
        let Some(found) = of_site(site, &listed) else {
            return Err(laravel::Error::msg(format!(
                "The GitHub App is not installed on {}. Install it from the GitHub page.",
                site.repository
            )));
        };
        Ok(found.remember(site).await?.then(|| (token.token, found.clone())))
    }
}
