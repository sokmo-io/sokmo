mod afterwards;
mod ending;
mod engine;
mod ready;
mod steps;

use std::time::Duration;
use tokio::time::Instant;

use laravel::config::Section;
use laravel::container::Inject;
use laravel::model::update;
use laravel::prelude::*;
use laravel::queue::{Queueable, job};

use self::ending::Ending;
use self::steps::DeploymentSteps;
use crate::actions::deployments;
use crate::config::sokmo::Sokmo;
use crate::models::{Deployment, DeploymentStatus, DeploymentStep, Release, Server, Site, SiteStatus};
use crate::services::dns;
use crate::services::github::GitHub;
use crate::services::public_http::Resolver;
use crate::services::remote::Remote;
use crate::support::redact::Redactor;
use crate::support::writes::won;

/// Runs a queued deploy or rollback on the site's server with the `sokmo-engine` crate.
///
/// The engine streams each step's progress into `deployment_steps` while it runs. Afterwards the
/// site's current release and status follow from how the deploy ended.
#[derive(Queueable)]
pub struct RunDeployment {
    pub deployment: Deployment,
}

impl RunDeployment {
    /// Keep the previous 95 minutes available before the switch, even on a protected PHP site.
    /// The full plan and the protection command are checked together in tests/deploys/deadline.rs.
    pub const TIMEOUT_MINUTES: i64 = 150;

    /// For reading the server and saving the result after the plan.
    pub const REPORT_MINUTES: i64 = 5;

    const PLAN: Duration = Duration::from_secs((Self::TIMEOUT_MINUTES - Self::REPORT_MINUTES).cast_unsigned() * 60);
}

#[job(name = "deployments.run", queue = "high", tries = 1, timeout = RunDeployment::TIMEOUT_MINUTES.minutes())]
impl RunDeployment {
    async fn handle(
        self,
        remote: Inject<dyn Remote>,
        github: Inject<GitHub>,
        resolver: Inject<Resolver>,
        dns: Inject<dyn dns::Resolver>,
        config: Section<Sokmo>,
    ) -> laravel::Result<()> {
        // A build and the wait in the queue can both predate this attempt.
        let deadline = Instant::now() + Self::PLAN;
        if !self.claim().await? {
            // A server or setup may be known again on the next try.
            if Deployment::query()
                .use_write_connection()
                .filter(Deployment::site_id.is_in(Site::work_ids()))
                .filter(Deployment::id.eq(self.deployment.id) & Deployment::status.eq(DeploymentStatus::Queued))
                .exists()
                .await?
            {
                self.dispatch().delay(5.minutes()).await?;
            }
            return Ok(());
        }
        let services = Services {
            deadline,
            remote: &*remote,
            github: &github,
            resolver: &resolver,
            dns: &*dns,
            config: &config,
        };
        let mut run = Run::begin(self.deployment.id).await?;
        let own = deployments::own_commands(run.site.runtime, run.deployment.build_commands.as_deref());

        let connection = Box::pin(run.make_ready(&services, &own)).await?;
        let options = Box::pin(run.options(&services, own)).await?;
        let outcome = match &connection {
            Ok(connection) => Box::pin(run.on_server(connection, &services, options)).await?,
            Err(reason) => Err(reason.clone()),
        };
        Box::pin(run.read_server(connection.as_ref().ok(), outcome.is_ok())).await;
        drop(connection);

        let (mut ending, stored) = match outcome {
            Ok(done) => done,
            Err(reason) => run.never_began(&reason).await,
        };
        run.save(&mut ending).await?;
        run.tell(&ending).await;
        run.go_on(&ending).await;

        stored
    }
}

impl RunDeployment {
    /// Claims the deployment, so that a duplicate dispatch does nothing. While only a newer panel knows how far the
    /// setup of the site is, the deployment stays queued for that version.
    async fn claim(&self) -> laravel::Result<bool> {
        let claim = laravel::str::uuid7();
        let now = laravel::now().timestamp();
        // One write without a transaction, so that it counts also when its answer gets lost.
        let claimed = update!(Deployment::query()
            .filter(Deployment::site_id.is_in(Server::deploy_site_ids()))
            .filter(Deployment::site_id.is_not_in(Site::unfamiliar_setup().select_column(Site::id)))
            .filter(Deployment::id.eq(self.deployment.id) & Deployment::status.eq(DeploymentStatus::Queued)) {
            status: DeploymentStatus::Running,
            claim_id: Some(claim),
            claimed_at: Some(now),
            // It began with the build when the server made the release.
            started_at: self.deployment.started_at.unwrap_or(now),
        })
        .await?;

        won(
            claimed,
            Deployment::query().filter(Deployment::claim_id.eq(claim) & Deployment::id.eq(self.deployment.id)),
        )
        .await
    }
}

/// What a run reaches outside the panel.
struct Services<'a> {
    deadline: Instant,
    remote: &'a dyn Remote,
    github: &'a GitHub,
    resolver: &'a Resolver,
    dns: &'a dyn dns::Resolver,
    config: &'a Sokmo,
}

/// The commands that somebody wrote for the site: before the release goes live, and after.
type OwnCommands = (Option<String>, Option<String>);

/// One claimed deploy or rollback, from its first step to what follows it.
struct Run {
    deployment: Deployment,
    site: Site,
    server: Server,
    release: Release,
    steps: DeploymentSteps,
    is_rollback: bool,
    /// Whether the panel knew no live release when the run began.
    unknown: bool,
    resting_status: SiteStatus,
}

impl Run {
    async fn begin(deployment_id: u64) -> laravel::Result<Self> {
        let deployment = Deployment::query()
            .with((Deployment::site.with(Site::server), Deployment::release))
            .find_or_fail(deployment_id)
            .await?;
        let mut site = Site::clone(&deployment.site);
        let server = Server::clone(&site.server);
        let release = Release::clone(&deployment.release);
        let resting_status = resting_status(&site);
        let unknown = site.release_unknown();

        update!(site {
            status: resting_status.replaced_by(SiteStatus::Deploying)
        })
        .await?;

        // The steps of a build come before the first one, and are done.
        let steps = deployment
            .steps()
            .filter(DeploymentStep::position.gt(0))
            .order_by(DeploymentStep::position)
            .get()
            .await?;
        Ok(Self {
            is_rollback: deployments::is_rollback(&steps),
            steps: DeploymentSteps {
                deployment_id: deployment.id,
                release_id: release.id,
                failed_command: None,
                steps,
                redactor: Redactor::for_deploy(&site, &deployment),
            },
            deployment,
            site,
            server,
            release,
            unknown,
            resting_status,
        })
    }

    /// Nothing ran on the server, and the first step says why.
    async fn never_began(&mut self, reason: &str) -> (Ending, laravel::Result<()>) {
        let first = self
            .steps
            .steps
            .first()
            .map(|step| step.key.clone())
            .unwrap_or_default();
        (Ending::failed(false, reason, &first), self.steps.fail_all(reason).await)
    }
}

/// The status a site goes back to when a deploy leaves its current release serving...
fn resting_status(site: &Site) -> SiteStatus {
    match (site.status, site.current_release_id) {
        (SiteStatus::Deploying, Some(_)) => SiteStatus::Up,
        (SiteStatus::Deploying, None) => SiteStatus::Waiting,
        (status, _) => status,
    }
}
