//! Builds whose deploy has a status that only a newer panel knows. That panel goes on with the deploy, or a person
//! stops the build.

use laravel::model::update;
use laravel::time::Timestamp;
use sokmo_engine::job::JobState;

use super::{next_on, of_a_push};
use crate::actions::php_versions::{self, News};
use crate::models::{BuildState, Deployment, DeploymentStatus, Server, SiteBuild};
use crate::services::jobs::Next;
use crate::services::remote::Remote;

/// Ends only the build, once the server says that it is over, so the next one has its turn there. The deploy stays as
/// it is, and nothing goes live from here.
pub(super) async fn look(remote: &dyn Remote, build: &SiteBuild, server: &Server) -> laravel::Result<Next> {
    let Some(job) = build.job_id else {
        return Ok(Next::Later);
    };
    let sent = build.sent_at.unwrap_or(build.updated_at);
    let (_, news) = Box::pin(php_versions::ask_build(remote, server, job, sent, build.silent_since)).await;
    let state = match news {
        News::Job(status) => match status.state {
            JobState::Succeeded => BuildState::Built,
            JobState::Stopped => BuildState::Stopped,
            JobState::Failed => BuildState::Failed,
            JobState::Unknown if status.finished_at.is_some() => BuildState::Failed,
            JobState::Running | JobState::Unknown => {
                note_silence(build, None).await?;
                return Ok(Next::Later);
            }
        },
        // After this long no build works any more, so the next one gets its turn.
        News::NeverStarted(_) | News::Lost => BuildState::Failed,
        News::Silent(_) => {
            note_silence(build, build.silent_since.or(Some(laravel::now().timestamp()))).await?;
            return Ok(Next::Later);
        }
        News::NotYet | News::Newer(_) => {
            note_silence(build, None).await?;
            return Ok(Next::Later);
        }
    };
    let runs = SiteBuild::query()
        .filter(SiteBuild::id.eq(build.id) & SiteBuild::job_id.eq(job))
        .filter(SiteBuild::state.eq(BuildState::Running));
    update!(runs {
        state,
        finished_at: Some(laravel::now().timestamp()),
        silent_since: None::<Timestamp>,
    })
    .await?;
    next_on(server.id).await;
    Ok(Next::Over)
}

async fn note_silence(build: &SiteBuild, since: Option<Timestamp>) -> laravel::Result<()> {
    if build.silent_since != since {
        update!(SiteBuild::query().filter(SiteBuild::id.eq(build.id)) { silent_since: since }).await?;
    }
    Ok(())
}

/// Whether a push with such a deploy waits for the server. The site is locked.
pub async fn hold_a_push(site_id: u64) -> laravel::Result<bool> {
    let waiting = SiteBuild::query().filter(SiteBuild::site_id.eq(site_id) & SiteBuild::state.eq(BuildState::Waiting));
    let Some(build) = waiting.first().await? else {
        return Ok(false);
    };
    let deployment = Deployment::find_or_fail(build.deployment_id).await?;
    Ok(deployment.status == DeploymentStatus::Unknown && of_a_push(&deployment))
}
