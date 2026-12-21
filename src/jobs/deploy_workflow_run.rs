use laravel::container::Inject;
use laravel::model::{create, update};
use laravel::queue::{Queueable, job};
use serde_json::json;

use crate::actions;
use crate::actions::deployments::Actor;
use crate::models::{ActorType, AuditLog, GitHubApp, Release, Site, Trigger};
use crate::services::github::GitHub;

/// Turns a successful GitHub Actions run into a deploy of the site.
///
/// The run must have uploaded `sokmo-<sha>`: a successful run of another workflow in the
/// repository has no such artifact and is not a build to deploy. While another deploy of the site
/// is running, the job waits and tries again.
#[derive(Queueable)]
pub struct DeployWorkflowRun {
    pub site: Site,
    pub sha: String,
    pub run_id: u64,
    pub installation_id: u64,
    pub message: String,
}

#[job(name = "github.deploy_run", queue = "high", tries = 20, backoff = [30.seconds()], timeout = 2.minutes())]
impl DeployWorkflowRun {
    async fn handle(self, github: Inject<GitHub>) -> laravel::Result<()> {
        let site = self.site;
        let Some(app) = GitHubApp::first_where(GitHubApp::team_id.eq(site.team_id)).await? else {
            return Ok(());
        };
        let name = format!("sokmo-{}", self.sha);

        let artifact = github
            .run_has_artifact(&app, self.installation_id, &site.repository, self.run_id, &name)
            .await
            .map_err(|error| laravel::Error::msg(format!("GitHub: {error}")))?;
        let Some(artifact) = artifact else {
            return Ok(());
        };

        let mut release = Release::first_or_create(
            Release::site_id.eq(site.id) & Release::sha.eq(&self.sha),
            create!(Release {
                site_id: site.id,
                sha: &self.sha,
                message: &self.message,
                path: format!("{}/releases/{}", site.base_dir(), self.sha),
            }),
        )
        .await?;
        let message = if self.message.is_empty() {
            release.message.clone()
        } else {
            self.message
        };
        update!(release {
            message,
            github_installation_id: Some(self.installation_id),
            github_run_id: Some(self.run_id),
            github_artifact_id: Some(artifact.id),
            artifact_digest: crate::models::artifact_digest(&artifact),
            artifact_size_bytes: i64::try_from(artifact.size_in_bytes).ok(),
        })
        .await?;

        match actions::deployments::deploy(&site, &release, Trigger::Push, Actor::GitHub).await {
            Ok(_) => Ok(()),
            Err(error) if error.is::<actions::deployments::SiteBusy>() => {
                create!(AuditLog {
                    team_id: site.team_id,
                    actor_type: ActorType::Github,
                    actor_name: "GitHub",
                    action: "deploy",
                    target: &site.domain,
                    result: "waiting",
                    meta: json!({ "sha": release.short_sha(), "reason": "another deploy is running" }),
                })
                .await?;
                // Fail this attempt so the queue tries again after the backoff.
                Err(error)
            }
            Err(error) => Err(error),
        }
    }
}
