use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::{app_readings, site_protection};
use crate::models::{Release, Site};
use crate::services::github::GitHub;

/// Reads what the app of a deployed release asks for, so the site's page can say what changed.
#[derive(Queueable)]
pub struct ReadRelease {
    #[serde(rename = "site")]
    pub site_id: u64,
    pub release: Release,
}

// One try: a deploy costs one reading at most, and the next deploy reads again.
#[job(name = "github.read_release", queue = "background", tries = 1, timeout = 30.seconds())]
impl ReadRelease {
    async fn handle(self, github: Inject<GitHub>) -> laravel::Result<()> {
        let Some(site) = Site::for_job(self.site_id).await? else {
            return Ok(());
        };
        app_readings::read(&github, &site, &self.release).await
    }

    /// The protection of the site waits for it. Here and not above, because a reading that takes too long
    /// is cut off there.
    pub async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        let Some(site) = Site::for_job(self.site_id).await? else {
            return Ok(());
        };
        site_protection::read_code(&site).await
    }
}

/// Reads what the live release of a protected site has itself, when no deploy does: after a rollback, or
/// when the protection begins.
#[derive(Queueable)]
pub struct ReadLiveCode {
    #[serde(rename = "site")]
    pub site_id: u64,
}

#[job(name = "github.read_live_code", queue = "background", tries = 5, backoff = [30.seconds(), 10.minutes(), 1.hours()], timeout = 30.seconds())]
impl ReadLiveCode {
    async fn handle(self, github: Inject<GitHub>) -> laravel::Result<()> {
        app_readings::read_live(&github, self.site_id).await
    }
}
