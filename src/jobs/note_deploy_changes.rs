use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::deploy_changes;
use crate::services::github::GitHub;

/// Keeps what was new in a deploy that went live, so its page never asks GitHub.
#[derive(Queueable)]
pub struct NoteDeployChanges {
    pub deployment_id: u64,
}

// One try: GitHub is asked once, and without its answer the page says that the list is missing.
#[job(name = "deployment.note_changes", queue = "background", tries = 1, timeout = 30.seconds())]
impl NoteDeployChanges {
    async fn handle(self, github: Inject<GitHub>) -> laravel::Result<()> {
        deploy_changes::note(&github, self.deployment_id).await
    }
}
