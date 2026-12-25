use laravel::cache;
use laravel::container::Inject;
use laravel::queue::{Attempt, Queueable, job};
use laravel::time::ToSpan;

use crate::actions::backups;
use crate::services::{public_http::Resolver, remote::Remote};

/// Asks about a running backup, or removes what an ended one left in storage.
#[derive(Queueable)]
pub struct FollowBackup {
    pub backup_id: u64,
}

impl FollowBackup {
    const TIMEOUT_MINUTES: i64 = 12;
}

/// Small databases are done in seconds, so nobody should wait for the next minute to see it.
/// The same number as `tries`.
pub(super) const LOOKS: u32 = 9;

#[job(
    name = "backups.follow",
    queue = "background",
    tries = 9,
    max_errors = 1,
    timeout = FollowBackup::TIMEOUT_MINUTES.minutes(),
    unique_for = (FollowBackup::TIMEOUT_MINUTES + 1).minutes()
)]
impl FollowBackup {
    fn unique_id(&self) -> u64 {
        self.backup_id
    }

    async fn handle(
        self,
        remote: Inject<dyn Remote>,
        resolver: Inject<Resolver>,
        attempt: &Attempt,
    ) -> laravel::Result<()> {
        // One that waited long for a worker outlives `unique_for`, and meets the one of a later minute.
        let only = cache::lock(
            &format!("backup:{}:follow", self.backup_id),
            (Self::TIMEOUT_MINUTES + 1).minutes(),
        )?;
        only.get(async || self.look(&*remote, &resolver, attempt).await).await?;
        Ok(())
    }
}

impl FollowBackup {
    async fn look(&self, remote: &dyn Remote, resolver: &Resolver, attempt: &Attempt) -> laravel::Result<()> {
        if !Box::pin(backups::follow(remote, resolver, self.backup_id)).await? {
            backups::after_job(self.backup_id).await?;
        } else if attempt.number() < backups::looks(self.backup_id, LOOKS).await?
            && !backups::only_waits_for_storage(self.backup_id).await?
        {
            // The worker is free for others in between.
            attempt.release(4.seconds());
            return Ok(());
        }
        backups::clean_up(resolver, self.backup_id).await
    }
}
