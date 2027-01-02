use laravel::container::Inject;
use laravel::db;
use laravel::model::create;
use laravel::queue::{Attempt, Queueable, job};
use laravel::time::{Timestamp, ToSpan};
use serde_json::json;

use crate::actions;
use crate::actions::deployments::{Build, FoundBuild, NotForThisSite, SiteBusy};
use crate::models::{ActorType, AuditLog, GitHubApp, GitHubDelivery, Site, SiteMove, short_sha};
use crate::notifications;
use crate::services::github::{GitHub, GitHubError, RepositoryLost, RunBuild};

/// Turns a successful GitHub Actions run into a deploy of the site.
///
/// The run must have uploaded `sokmo-<sha>`: a successful run of another workflow in the
/// repository has no such artifact and is not a build to deploy. The site's branch must have the
/// commit: a run names its branch, but a tag can have the same name. While another deploy of the
/// site is running, or GitHub does not answer, the job waits and tries again. However often it
/// runs, a build is deployed once.
#[derive(Queueable)]
pub struct DeployWorkflowRun {
    #[serde(rename = "site")]
    pub site_id: u64,
    pub sha: String,
    pub run_id: u64,
    /// `None` in a job queued before this field existed.
    #[serde(default)]
    pub run_attempt: Option<u64>,
    /// When this attempt began, if GitHub said it.
    #[serde(default)]
    pub started_at: Option<Timestamp>,
    /// When GitHub's message arrived. `None` in a job queued before this field existed.
    #[serde(default)]
    pub received_at: Option<Timestamp>,
    pub installation_id: u64,
    pub message: String,
    /// The branch that was built. `None` in a job queued before this field existed.
    #[serde(default)]
    pub branch: Option<String>,
    /// The panel found it by asking, without a message. See [`actions::missed_builds`].
    #[serde(default)]
    pub found: Option<FoundBuild>,
}

#[job(name = "github.deploy_run", queue = "high", tries = 480, max_errors = 3, backoff = [30.seconds()], timeout = 2.minutes())]
impl DeployWorkflowRun {
    async fn handle(self, github: Inject<GitHub>, attempt: &Attempt) -> laravel::Result<()> {
        let Some(ref site) = Site::for_job(self.site_id).await? else {
            return Ok(());
        };
        if SiteMove::open().filter(SiteMove::site_id.eq(site.id)).exists().await? {
            return self.wait_for_move(attempt).await;
        }
        let build = self.build().await?;
        if actions::deployments::resume_build(site, build).await?.is_some() {
            return Ok(());
        }
        if let Some(reason) = self.skipped(site) {
            self.record_once(site, build, "skipped", reason).await?;
            return Ok(());
        }
        let Some(app) = GitHubApp::first_where(GitHubApp::team_id.eq(site.team_id)).await? else {
            return Ok(());
        };

        let artifact = match github
            .build_of_run(
                &app,
                self.installation_id,
                site,
                (build.run_id, build.run_attempt),
                &self.sha,
            )
            .await
        {
            Ok(RunBuild::Ready(artifact)) => artifact,
            Ok(RunBuild::None) => return actions::missed_builds::forget(site, build.run_id, build.run_attempt).await,
            Ok(RunBuild::NotYet) => {
                self.record_once(site, build, "waiting", "GitHub does not show this build yet.")
                    .await?;
                attempt.release(1.minutes());
                return Ok(());
            }
            Ok(RunBuild::NotOnBranch) => {
                let reason = format!("The branch {} on GitHub does not have this commit.", site.branch);
                self.record_once(site, build, "skipped", &reason).await?;
                return Ok(());
            }
            Ok(RunBuild::StartedAgain) => {
                self.record_once(site, build, "skipped", "Somebody started this build again on GitHub.")
                    .await?;
                return Ok(());
            }
            Err(error) if error.is::<RepositoryLost>() => {
                self.record_once(site, build, "skipped", &error.to_string()).await?;
                return Ok(());
            }
            Err(error) => {
                tracing::warn!(site_id = site.id, run_id = self.run_id, %error, "could not check the build on GitHub");
                if !GitHubError::is_temporary(&error) {
                    return Err(laravel::Error::msg("Could not check the build on GitHub."));
                }
                self.record_once(site, build, "waiting", "GitHub does not answer at the moment.")
                    .await?;
                attempt.release(1.minutes());
                return Ok(());
            }
        };
        if self.found.is_some_and(|found| found.artifact_id != artifact.id) {
            return actions::missed_builds::forget(site, build.run_id, build.run_attempt).await;
        }

        self.deploy(site, build, &artifact, attempt).await
    }

    pub async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        let Some(ref site) = Site::for_job(self.site_id).await? else {
            return Ok(());
        };
        let build = self.build().await?;
        // The deployment reports its own result, also when this job stopped right after starting it.
        if actions::deployments::resume_build(site, build).await?.is_some() {
            return Ok(());
        }
        // Laravel reports exhausted attempts after a release as a message.
        let reason = if !error.to_string().contains("`tries`") {
            "Sokmo couldn’t start the deploy after repeated errors. Check the GitHub build and try again."
        } else {
            match actions::restores::held_by_switch(site).await? {
                Some(SiteBusy::Switch | SiteBusy::SwitchUnknown) => {
                    "The databases of the site changed places for too long, so this push was not deployed. When the \
                     Backups tab says that it is done, press Deploy now."
                }
                Some(reason) => &reason.to_string(),
                None => {
                    "The site stayed busy for too long, or GitHub did not answer, so this push was not deployed. \
                     Press Deploy now to try again."
                }
            }
        };
        if self.record_once(site, build, "failed", reason).await? {
            notifications::deploy_start_failed(site, short_sha(&self.sha), reason).await;
        }
        Ok(())
    }
}

impl DeployWorkflowRun {
    async fn deploy(
        self,
        site: &Site,
        build: Build,
        artifact: &sokmo_github::Artifact,
        attempt: &Attempt,
    ) -> laravel::Result<()> {
        let (message, installation) = (&self.message, self.installation_id);
        let begun = async {
            let release = actions::deployments::release_of(site, &self.sha, message, installation, build, artifact);
            actions::deployments::deploy_build(site, &Box::pin(release).await?, build).await
        };
        match Box::pin(begun).await {
            Ok(_) => Ok(()),
            Err(error) if matches!(error.downcast_ref(), Some(SiteBusy::Moving(_))) => {
                self.wait_for_move(attempt).await
            }
            Err(error) if error.is::<SiteBusy>() => {
                self.record_once(site, build, "waiting", "The site is busy.").await?;
                attempt.release(30.seconds());
                Ok(())
            }
            // The first push often comes before the setup is done. Its build goes live after that.
            Err(error) if error.is::<actions::deployments::NotSetUp>() => {
                self.record_once(site, build, "waiting", &error.to_string()).await?;
                attempt.release(30.seconds());
                Ok(())
            }
            Err(error)
                if error.is::<actions::deployments::NewerBuildLive>()
                    || error.is::<actions::deployments::AgeUnknown>()
                    || error.is::<NotForThisSite>()
                    || error.is::<actions::deployments::NoLongerWanted>() =>
            {
                self.record_once(site, build, "skipped", &error.to_string()).await?;
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    // Try a short move once. For a longer one, queue the whole delivery before acknowledging this job.
    async fn wait_for_move(self, attempt: &Attempt) -> laravel::Result<()> {
        if attempt.number() == 1 {
            attempt.release(30.seconds());
        } else {
            self.dispatch().delay(1.minutes()).await?;
        }
        Ok(())
    }

    fn skipped(&self, site: &Site) -> Option<&'static str> {
        if self.branch.as_ref().is_some_and(|branch| *branch != site.branch) {
            return Some(NotForThisSite::OTHER_BRANCH);
        }
        actions::server_builds::builds_here(site).then_some(NotForThisSite::SERVER_BUILDS)
    }

    async fn build(&self) -> laravel::Result<Build> {
        let run_attempt = match self.run_attempt {
            Some(run_attempt) => run_attempt,
            // The version that queued this job recorded the build as `workflow_run:<run>:<attempt>`.
            None => {
                let prefix = format!("workflow_run:{}:", self.run_id);
                GitHubDelivery::query()
                    .filter(GitHubDelivery::delivery_id.starts_with(&prefix))
                    .order_by(GitHubDelivery::id.desc())
                    .first()
                    .await?
                    .and_then(|recorded| recorded.delivery_id.strip_prefix(&prefix)?.parse().ok())
                    .unwrap_or(1)
            }
        };
        Ok(Build {
            run_id: self.run_id,
            run_attempt,
            started_at: self.started_at,
            received_at: self.received_at,
            found: self.found,
        })
    }

    async fn record_once(&self, site: &Site, build: Build, result: &str, reason: &str) -> laravel::Result<bool> {
        db::transaction(async |_| {
            Site::for_work()
                .filter(Site::id.eq(site.id))
                .lock_for_update()
                .first_or_fail()
                .await?;
            if AuditLog::query()
                .filter(AuditLog::team_id.eq(site.team_id) & AuditLog::actor_type.eq(ActorType::Github))
                .filter(AuditLog::action.eq("deploy") & AuditLog::result.eq(result))
                .filter(db::col("meta->site_id").eq(site.id) & db::col("meta->run_id").eq(build.run_id))
                .filter(db::col("meta->run_attempt").eq(build.run_attempt))
                .exists()
                .await?
            {
                return Ok(false);
            }

            create!(AuditLog {
                team_id: site.team_id,
                actor_type: ActorType::Github,
                actor_name: "GitHub",
                action: "deploy",
                target: &site.domain,
                result,
                meta: json!({
                    "site_id": site.id, "run_id": build.run_id, "run_attempt": build.run_attempt,
                    "sha": short_sha(&self.sha), "reason": reason,
                }),
            })
            .await?;
            Ok(true)
        })
        .await
    }
}
