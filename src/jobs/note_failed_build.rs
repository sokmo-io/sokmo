use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::failed_builds::{self, FailedRun};
use crate::models::{GitHubApp, Site};
use crate::services::github::GitHub;

/// Notes a failed GitHub Actions run on the site, if it was the site's build.
///
/// A failed run has no artifact to know it by, so its workflow file is read at the commit it ran:
/// only a workflow that uploads `sokmo-<sha>` builds the site. Tests or lints that fail are not news here.
#[derive(Queueable)]
pub struct NoteFailedBuild {
    #[serde(rename = "site")]
    pub site_id: u64,
    pub run: FailedRun,
}

#[job(name = "github.note_failed_build", queue = "background", tries = 5, backoff = [30.seconds(), 2.minutes(), 10.minutes()], timeout = 1.minutes())]
impl NoteFailedBuild {
    async fn handle(self, github: Inject<GitHub>) -> laravel::Result<()> {
        let Some(site) = Site::for_job(self.site_id).await? else {
            return Ok(());
        };
        let Some(app) = GitHubApp::first_where(GitHubApp::team_id.eq(site.team_id)).await? else {
            return Ok(());
        };
        let builds = github.builds_the_site(&app, &self.run).await.map_err(|error| {
            tracing::warn!(site_id = self.site_id, run_id = self.run.run_id, %error, "could not read the workflow of a failed build");
            laravel::Error::msg("Could not read the workflow of the failed build on GitHub.")
        })?;
        if builds {
            failed_builds::note(&site, &self.run).await?;
        }
        Ok(())
    }
}
