use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::app_readings;
use crate::models::{Release, Site};
use crate::services::github::GitHub;

/// Reads what the app of a deployed release asks for, so the site's page can say what changed.
#[derive(Queueable)]
pub struct ReadRelease {
    pub site: Site,
    pub release: Release,
}

// One try: a deploy costs one reading at most, and the next deploy reads again.
#[job(name = "github.read_release", queue = "background", tries = 1, timeout = 30.seconds())]
impl ReadRelease {
    async fn handle(self, github: Inject<GitHub>) -> laravel::Result<()> {
        app_readings::read(&github, &self.site, &self.release).await
    }
}
