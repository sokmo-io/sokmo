use std::sync::Arc;

use tokio::sync::OnceCell;

use super::tabs::SiteTab;
use crate::actions::horizon::HorizonChoice;
use crate::actions::push_history::{self, SeenPush};
use crate::http::handlers::site_redis::SiteRedisPage;
use crate::models::{Site, TeamRole, User, shown_teams};

/// Inertia resolves requested callbacks concurrently. Share their common queries within this request.
pub(super) struct SitePage {
    pub site: Site,
    pub user: User,
    pub with_server: OnceCell<Site>,
    pub role: OnceCell<Option<TeamRole>>,
}

impl SitePage {
    pub fn callback<F, Fut>(self: &Arc<Self>, load: F) -> impl FnOnce() -> Fut + use<F, Fut>
    where
        F: FnOnce(Arc<Self>) -> Fut,
    {
        let page = self.clone();
        move || load(page)
    }

    pub async fn with_server(&self) -> laravel::Result<&Site> {
        self.with_server
            .get_or_try_init(async || {
                let mut site = self.site.clone();
                site.load(Site::server).await?;
                Ok(site)
            })
            .await
    }

    pub async fn redis(&self, tab: SiteTab) -> laravel::Result<Option<SiteRedisPage>> {
        match tab {
            SiteTab::Redis => SiteRedisPage::load(self.with_server().await?).await.map(Some),
            _ => Ok(None),
        }
    }

    pub async fn pushes(&self, tab: SiteTab) -> laravel::Result<Option<Vec<SeenPush>>> {
        match tab {
            SiteTab::Deployments => push_history::recent(&self.user, &self.site).await.map(Some),
            _ => Ok(None),
        }
    }

    pub async fn horizon(&self, tab: SiteTab) -> laravel::Result<Option<HorizonChoice>> {
        match tab {
            SiteTab::Settings | SiteTab::Queue => HorizonChoice::load(self.with_server().await?).await,
            _ => Ok(None),
        }
    }

    /// Which buttons the page shows comes from one look at the role. Each action asks its policy again.
    pub async fn role(&self) -> laravel::Result<Option<TeamRole>> {
        self.role
            .get_or_try_init(async || {
                let teams = shown_teams(self.user.id).await?;
                Ok(teams
                    .iter()
                    .find(|team| team.team_id == self.site.team_id)
                    .map(|team| team.role))
            })
            .await
            .copied()
    }

    pub async fn can_manage(&self) -> laravel::Result<bool> {
        Ok(self.role().await?.is_some_and(TeamRole::can_manage))
    }

    pub async fn can_deploy(&self) -> laravel::Result<bool> {
        Ok(self.role().await?.is_some_and(TeamRole::can_deploy))
    }
}
