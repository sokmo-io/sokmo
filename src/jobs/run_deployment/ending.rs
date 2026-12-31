//! How a run ended, and what the panel keeps of it.

use laravel::model::update;
use sokmo_engine::{Cause, DomainProblem, LiveRelease};

use super::Run;
use crate::actions;
use crate::models::{DeploymentStatus, OUT_OF_REACH, SetupStatus, SiteStatus};

/// What a run left live, and how it ended.
pub(super) struct Ending {
    pub(super) status: DeploymentStatus,
    pub(super) live: Live,
    pub(super) failed_step: Option<String>,
    pub(super) reason: Option<String>,
    pub(super) cause: Cause,
    pub(super) restored_healthy: Option<bool>,
    /// The release works and stays live, and visitors do not reach it.
    pub(super) out_of_reach: bool,
}

pub(super) enum Live {
    /// `current` points at this deployment's release.
    New,
    /// The engine left `current` untouched.
    Previous,
    Restored(String),
    /// The rollback itself failed: `current` may point at either release.
    Unknown,
}

impl From<LiveRelease> for Live {
    fn from(live: LiveRelease) -> Self {
        match live {
            LiveRelease::Unchanged => Self::Previous,
            LiveRelease::New => Self::New,
            LiveRelease::Unknown => Self::Unknown,
        }
    }
}

impl Ending {
    pub(super) fn succeeded(is_rollback: bool) -> Self {
        Self {
            status: DeploymentStatus::Succeeded,
            live: Live::New,
            failed_step: None,
            reason: None,
            cause: Cause::Unknown,
            restored_healthy: is_rollback.then_some(true),
            out_of_reach: false,
        }
    }

    pub(super) fn failed(switched: bool, reason: &str, step: &str) -> Self {
        Self {
            status: DeploymentStatus::Failed,
            live: if switched { Live::New } else { Live::Previous },
            failed_step: Some(step.to_owned()),
            reason: Some(reason.to_owned()),
            cause: Cause::Unknown,
            restored_healthy: None,
            out_of_reach: false,
        }
    }

    pub(super) fn out_of_reach(step: &str, reason: &str, problem: DomainProblem) -> Self {
        Self {
            cause: Cause::Domain(problem),
            out_of_reach: true,
            ..Self::failed(true, reason, step)
        }
    }

    /// Whether the new release works, also when visitors do not reach it.
    pub(super) fn works(&self) -> bool {
        self.status == DeploymentStatus::Succeeded || self.out_of_reach
    }

    /// Whose fault it was, as the deployment keeps it.
    fn blamed(&self) -> Option<&'static str> {
        match self.cause {
            Cause::Domain(_) if self.out_of_reach => Some(OUT_OF_REACH),
            Cause::Server(_) => Some("server"),
            Cause::App(_) => Some("app"),
            Cause::Unknown if self.status == DeploymentStatus::RolledBack && self.restored_healthy == Some(true) => {
                Some("app")
            }
            // Not the app and not the server. The finding says it.
            Cause::Domain(_) | Cause::Public(_) | Cause::Unknown => None,
        }
    }
}

impl Run {
    /// Saves what is live now on the site, and how the run ended on the deployment.
    pub(super) async fn save(&mut self, ending: &mut Ending) -> laravel::Result<()> {
        let mut previous_release_id = self.deployment.previous_release_id;
        if let Live::Restored(folder) = &ending.live {
            previous_release_id = actions::releases::id_for_folder(&self.site, folder).await?;
            if previous_release_id.is_none() {
                ending.live = Live::Unknown;
            }
        }
        self.save_site(ending, previous_release_id).await?;

        let cause = ending.blamed();
        let findings = ending.cause.findings();
        let findings = (cause.is_some() || !findings.is_empty()).then(|| findings.to_vec());
        let deployment = &mut self.deployment;
        update!(deployment {
            previous_release_id,
            status: ending.status,
            cause: cause.map(str::to_owned),
            findings,
            restored_healthy: ending.restored_healthy,
            finished_at: laravel::now()
        })
        .await?;
        Ok(())
    }

    async fn save_site(&mut self, ending: &Ending, previous_release_id: Option<u64>) -> laravel::Result<()> {
        let (site, release) = (&mut self.site, &self.release);
        let was = site.status;
        let up_if = |answers| was.replaced_by(if answers { SiteStatus::Up } else { SiteStatus::Down });
        let restored = ending.restored_healthy == Some(true);
        match ending.live {
            Live::New => {
                update!(site {
                    current_release: release,
                    status: up_if(ending.status == DeploymentStatus::Succeeded || restored),
                    running_release: None::<String>,
                })
                .await?;
            }
            Live::Restored(_) => {
                update!(site {
                    current_release_id: previous_release_id,
                    status: up_if(restored),
                    running_release: None::<String>,
                })
                .await?;
            }
            Live::Previous => {
                update!(site {
                    status: self.resting_status
                })
                .await?;
            }
            Live::Unknown => {
                update!(site {
                    current_release_id: None::<u64>,
                    status: up_if(false),
                    running_release: None::<String>,
                })
                .await?;
            }
        }

        // Deploys and rollbacks use the file already on the server. An unfinished setup may never have written it.
        let written =
            !site.database_address_new || (site.setup_status == SetupStatus::Ok && !site.database_login_unsure);
        if written && self.steps.restarted() && ending.works() {
            actions::environments::all_in_use(site, true).await?;
        }
        Ok(())
    }
}
