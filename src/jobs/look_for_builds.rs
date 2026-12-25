use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::missed_builds;
use crate::models::GitHubApp;
use crate::services::github::GitHub;

/// Asks GitHub for builds whose message never reached the panel, for the sites of one team.
#[derive(Queueable)]
pub struct LookForBuilds {
    pub app: GitHubApp,
}

#[job(name = "github.look-for-builds", queue = "background", tries = 1, timeout = 4.minutes(), unique_for = 5.minutes())]
impl LookForBuilds {
    fn unique_id(&self) -> u64 {
        self.app.id
    }

    async fn handle(self, github: Inject<GitHub>) -> laravel::Result<()> {
        Box::pin(missed_builds::look(&github, &self.app)).await
    }
}
