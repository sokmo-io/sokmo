use laravel::queue::{Attempt, Queueable, job};

use crate::actions::droplets;

/// Asks DigitalOcean for a droplet and follows it until its server can report. It carries only the
/// record's ID: the token and the user data are never in a job.
#[derive(Queueable)]
pub struct CreateDroplet {
    pub droplet_id: u64,
}

#[job(name = "servers.create-droplet", queue = "high", retry_for = 20.minutes(), max_errors = 3, timeout = 3.minutes())]
impl CreateDroplet {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        if let Some(delay) = Box::pin(droplets::advance(self.droplet_id)).await? {
            attempt.release(delay);
        }
        Ok(())
    }
}
