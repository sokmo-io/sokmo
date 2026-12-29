use laravel::container::Inject;
use laravel::queue::{Attempt, Queueable, job};
use laravel::time::ToSpan;

use crate::actions::{claims, restore_tests, restores};
use crate::services::{public_http::Resolver, remote::Remote};

/// Sends the next job of a restore to its server, and asks how it is going. Every minute it gets
/// another chance.
#[derive(Queueable)]
pub struct MoveRestore {
    pub restore_id: u64,
}

impl MoveRestore {
    /// Updating an old agent takes most of it.
    pub const TIMEOUT_MINUTES: i64 = 30;
}

/// Someone watches a restore, so it looks often, up to the next minute. The same number as `tries`.
pub(super) const LOOKS: u32 = 19;

#[job(
    name = "restores.move",
    queue = "background",
    tries = 19,
    max_errors = 1,
    timeout = MoveRestore::TIMEOUT_MINUTES.minutes(),
    unique_for = super::BACKUP_UNIQUE_MINUTES.minutes()
)]
impl MoveRestore {
    fn unique_id(&self) -> u64 {
        self.restore_id
    }

    async fn handle(
        self,
        remote: Inject<dyn Remote>,
        resolver: Inject<Resolver>,
        attempt: &Attempt,
    ) -> laravel::Result<()> {
        // One that waited long for a worker outlives `unique_for`, and meets the one of a later minute.
        let name = format!("restore:{}:move", self.restore_id);
        claims::alone(&name, self.look(&*remote, &resolver, attempt)).await
    }
}

impl MoveRestore {
    async fn look(&self, remote: &dyn Remote, resolver: &Resolver, attempt: &Attempt) -> laravel::Result<()> {
        let goes_on = Box::pin(restores::advance(remote, resolver, self.restore_id)).await?;
        if goes_on && attempt.number() < LOOKS {
            // The worker is free for others in between.
            attempt.release(2.seconds());
            return Ok(());
        }
        restore_tests::after_job(self.restore_id).await
    }
}
