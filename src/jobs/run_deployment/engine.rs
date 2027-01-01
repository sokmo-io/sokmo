//! Runs the plan of a deploy or a rollback on the server.

use std::sync::Arc;
use tokio::time::Instant;

use sokmo_engine::agent::SITE_ANSWER_AGENT;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::php::cache::KEEPS_PHP_AGENT;
use sokmo_engine::{
    Cause, DeployOptions, DeployOutcome, DeployPlan, DomainProblem, HealthChecker, HealthError, HealthResponse,
    Release as EngineRelease, RollbackOutcome, RollbackPlan,
};

use super::ending::{Ending, Live};
use super::steps::DeploymentSteps;
use super::{OwnCommands, Run, Services};
use crate::actions;
use crate::actions::domain_way::Way;
use crate::config::sokmo::Sokmo;
use crate::models::{DeploymentStatus, Release, Server, Site};
use crate::services::commands::{self, Captured};
use crate::services::dns;
use crate::services::github::GitHub;
use crate::services::remote::Connection;
use crate::services::step_log;

/// How the run ended and whether its steps could be saved, or why it did not begin.
pub(super) type Outcome = Result<(Ending, laravel::Result<()>), String>;

impl Run {
    /// Everything that would stand in the way steps aside first.
    pub(super) async fn on_server(
        &mut self,
        connection: &Connection,
        services: &Services<'_>,
        options: DeployOptions,
    ) -> laravel::Result<Outcome> {
        let Self {
            site,
            server,
            release,
            steps,
            ..
        } = self;
        if !self.is_rollback
            && let Some(server) = Box::pin(actions::backups::give_way(services.remote, services.resolver, site)).await?
        {
            return Ok(Err(format!(
                "Sokmo could not stop the backup on {server}. The migrations would wait for it and hold up the site. Try again."
            )));
        }
        Box::pin(actions::restore_tests::make_way_for(services.remote, site)).await;

        let health = SiteHealth {
            deadline: services.deadline,
            health: services.remote.health(),
            dns: services.dns,
            server,
            site,
        };
        Ok(if self.is_rollback {
            Box::pin(rollback(connection, &health, options, site, release, steps)).await
        } else {
            Box::pin(deploy(
                connection,
                &health,
                services.github,
                options,
                site,
                release,
                steps,
            ))
            .await
        })
    }

    pub(super) async fn options(&self, services: &Services<'_>, own: OwnCommands) -> laravel::Result<DeployOptions> {
        let mut options = options(services.config, &self.server, &self.site, own, services.dns).await;
        options.never_worked = actions::releases::never_worked(&self.site).await?;
        options.built_here = actions::server_builds::packed(self.deployment.id).await?;
        Ok(options)
    }
}

async fn deploy(
    connection: &Connection,
    health: &SiteHealth<'_>,
    github: &GitHub,
    options: DeployOptions,
    site: &Site,
    release: &mut Release,
    sink: &mut DeploymentSteps,
) -> Outcome {
    let target = site.target().map_err(|error| error.to_string())?;
    let cached = if release.kept_position.is_some() || release.build_id.is_none() {
        let output = look_for(connection, site, release).await?;
        if !output.succeeded {
            return Err("Could not check the release on the server.".to_owned());
        }
        output.lines == ["cached"]
    } else {
        false
    };
    let artifact_url = if cached || options.built_here.is_some() {
        None
    } else if release.built_here {
        return Err("This build is no longer on the server. Deploy again to build it once more.".to_owned());
    } else {
        let url = github
            .artifact_url(site, release)
            .await
            .map_err(|error| error.to_string())?;
        Some(url.expose().to_owned())
    };
    let engine_release = EngineRelease {
        sha: release.sha.clone(),
        build_id: release.build_id,
        artifact_url,
        artifact_sha256: release.artifact_digest.clone(),
    };
    let plan =
        DeployPlan::new(&connection.target, target, engine_release, options).map_err(|error| error.to_string())?;
    sink.plan(plan.steps()).await?;

    let (observer, events) = step_log::channel();
    let engine = async {
        let mut observer = observer;
        plan.run_until(
            &*connection.runner,
            health,
            &mut observer,
            health.deadline,
            async |latest| health.let_through(connection, release, latest).await,
        )
        .await
    };
    let (outcome, stored) = tokio::join!(engine, step_log::record(events, sink));

    let ending = match outcome {
        DeployOutcome::Succeeded { .. } => Ending::succeeded(false),
        DeployOutcome::RolledBack {
            step,
            reason,
            cause,
            restored_healthy,
            restored,
        } => Ending {
            status: DeploymentStatus::RolledBack,
            live: Live::Restored(restored),
            failed_step: Some(step.to_owned()),
            reason: Some(reason),
            cause,
            restored_healthy: Some(restored_healthy),
            out_of_reach: false,
        },
        DeployOutcome::OutOfReach { step, reason, problem } => Ending::out_of_reach(step, &reason, problem),
        DeployOutcome::ServerProblem {
            step,
            reason,
            findings,
            live,
        } => Ending {
            live: live.into(),
            cause: Cause::Server(findings),
            ..Ending::failed(false, &reason, step)
        },
        DeployOutcome::Failed {
            step,
            reason,
            live,
            cause,
        } => Ending {
            cause,
            live: live.into(),
            ..Ending::failed(false, &reason, step)
        },
    };

    Ok((ending, stored))
}

/// Asks the server whether it has the whole release.
async fn look_for(connection: &Connection, site: &Site, release: &Release) -> Result<Captured, String> {
    let target = site.target().map_err(|error| error.to_string())?;
    let check = sokmo_engine::deploy::check_release(&connection.target, target, &release.folder())
        .map_err(|error| error.to_string())?;
    commands::capture_data(&*connection.runner, &check)
        .await
        .map_err(|error| error.to_string())
}

async fn rollback(
    connection: &Connection,
    health: &SiteHealth<'_>,
    options: DeployOptions,
    site: &Site,
    release: &Release,
    sink: &mut DeploymentSteps,
) -> Outcome {
    // A server that does not answer must not count against the release: no step has begun yet. Anything
    // else that is wrong shows in the first step, with its output.
    let output = look_for(connection, site, release).await?;
    if output.disconnected {
        return Err(format!(
            "The server did not answer, so nothing was changed. {}",
            output.last_line()
        ));
    }
    let target = site.target().map_err(|error| error.to_string())?;
    let plan =
        RollbackPlan::new(&connection.target, target, &release.folder(), options).map_err(|error| error.to_string())?;
    sink.plan(plan.steps()).await?;

    let (observer, events) = step_log::channel();
    let engine = async {
        let mut observer = observer;
        plan.run_until(
            &*connection.runner,
            health,
            &mut observer,
            health.deadline,
            async |latest| health.let_through(connection, release, latest).await,
        )
        .await
    };
    let (outcome, stored) = tokio::join!(engine, step_log::record(events, sink));

    let ending = match outcome {
        RollbackOutcome::Succeeded { .. } => Ending::succeeded(true),
        RollbackOutcome::OutOfReach { step, reason, problem } => Ending::out_of_reach(step, &reason, problem),
        RollbackOutcome::Failed {
            step,
            reason,
            switched,
            interrupted,
            cause,
            restored_healthy,
        } => {
            let mut ending = Ending::failed(switched, &reason, step);
            if interrupted {
                ending.live = Live::Unknown;
            }
            Ending {
                cause,
                restored_healthy,
                ..ending
            }
        }
    };

    Ok((ending, stored))
}

/// The health check of a deploy. It looks at the domain only after a check failed, because its record can have changed
/// since the deploy began.
struct SiteHealth<'a> {
    deadline: Instant,
    health: Arc<dyn HealthChecker>,
    dns: &'a dyn dns::Resolver,
    server: &'a Server,
    site: &'a Site,
}

impl SiteHealth<'_> {
    async fn let_through(&self, connection: &Connection, release: &Release, latest: Instant) -> bool {
        Box::pin(actions::site_protection::let_through(
            connection,
            self.server,
            self.site,
            release,
            latest,
        ))
        .await
    }
}

#[async_trait::async_trait]
impl HealthChecker for SiteHealth<'_> {
    async fn check(&self, url: &str) -> Result<HealthResponse, HealthError> {
        self.health.check(url).await
    }

    async fn domain_problem(&self) -> Option<DomainProblem> {
        let way = Way::look(self.site, &self.server.public_addresses(), self.dns).await;
        Some(way.ok()??.problem())
    }
}

/// The domain surely leads to another server. Behind Cloudflare or a proxy of the team nobody can say.
async fn leads_elsewhere(server: &Server, site: &Site, dns: &dyn dns::Resolver) -> bool {
    let Ok(found) = dns::status(dns, &site.domain, &server.public_addresses()).await else {
        return false;
    };
    let away = actions::site_domains::leads_away(site, found).await;
    matches!(away, Ok(Some(found)) if found.status == "elsewhere")
}

/// Lets the engine ask the app itself, so that another server cannot answer for it. An older agent cannot.
async fn options(
    config: &Sokmo,
    server: &Server,
    site: &Site,
    (before_live, after_live): OwnCommands,
    dns: &dyn dns::Resolver,
) -> DeployOptions {
    let ask_app = actions::log_sources::has_agent(server, SITE_ANSWER_AGENT);
    let domain_elsewhere = ask_app && leads_elsewhere(server, site, dns).await;
    DeployOptions {
        ask_app,
        try_release: actions::deployments::tries_first(server, site),
        keeps_php: actions::log_sources::has_agent(server, KEEPS_PHP_AGENT),
        domain_elsewhere,
        postgres_here: site.database == "local" && site.database_program() == DatabaseKind::Postgresql,
        before_live,
        after_live,
        ..config.deploy_options()
    }
}
