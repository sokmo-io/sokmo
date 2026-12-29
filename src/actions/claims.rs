//! How a worker keeps the backup or the restore that it works on.
//!
//! It takes one with the time of now, and moves that time on while it works. A worker that is gone stops doing
//! that, so the next one takes over soon, however long a start may take.

use std::pin::pin;
use std::time::Duration;

use laravel::cache::{self, Lock};
use laravel::prelude::*;
use laravel::time::Timestamp;
use tokio::time::{Instant, sleep_until, timeout};

/// How often a worker says that it is still there.
const ALIVE_EVERY: Duration = Duration::from_secs(20);

/// The work stands still while a sign is written, so that may not take long.
const SIGN_TAKES_AT_MOST: Duration = Duration::from_secs(5);

/// Without a sign for so long, a worker is gone. It may miss some of them while the database is slow.
const LOST_AFTER_SECONDS: i64 = 90;
const LOST_AFTER: Duration = Duration::from_secs(LOST_AFTER_SECONDS.unsigned_abs());

/// Before this, a worker that took something is gone.
pub(super) fn lost() -> Timestamp {
    laravel::now().minus(LOST_AFTER_SECONDS.seconds()).timestamp()
}

/// The time of now, as exact as the database keeps it. So a worker finds its own claim again.
pub(super) fn time() -> Timestamp {
    let now = laravel::now().timestamp();
    Timestamp::from_microsecond(now.as_microsecond()).unwrap_or(now)
}

/// The times that a worker wrote into its claim.
pub(super) struct Times {
    /// The last one that is known to be there.
    pub at: Option<Timestamp>,
    /// The last one that was sent. It can be there although nobody heard the answer.
    pub sent: Option<Timestamp>,
}

impl Times {
    pub fn new(at: Option<Timestamp>) -> Self {
        Self { at, sent: at }
    }

    /// Whether another worker may have taken over since, this backup or something else on its server.
    pub fn too_old(&self) -> bool {
        self.at.is_none_or(|at| at < lost())
    }
}

/// What a worker took.
pub(super) trait Claim {
    /// Moves its time on. Returns whether this worker may go on. After the server has the job, no claim is there to
    /// renew, and the worker has the rest of the time to end.
    fn renew(&mut self) -> impl Future<Output = laravel::Result<bool>> + Send;
}

/// Does `work` and renews `claim` meanwhile. Returns nothing when another worker took over, or could do so before the
/// next sign because the database does not answer.
pub(super) async fn hold<T>(claim: &mut impl Claim, work: impl Future<Output = T>) -> Option<T> {
    let mut work = pin!(work);
    let mut known = Instant::now();
    let mut next = known + ALIVE_EVERY;
    loop {
        tokio::select! {
            // A worker that was held up asks first whether it may go on.
            biased;
            () = sleep_until(next) => {
                let asked = Instant::now();
                match timeout(SIGN_TAKES_AT_MOST, claim.renew()).await {
                    Ok(Ok(true)) => known = asked,
                    Ok(Ok(false)) => return None,
                    Ok(Err(error)) => tracing::warn!(%error, "could not say that a worker is still there"),
                    Err(_) => tracing::warn!("could not say in time that a worker is still there"),
                }
                next = Instant::now() + ALIVE_EVERY;
                if next >= known + LOST_AFTER {
                    return None;
                }
            }
            done = &mut work => return Some(done),
        }
    }
}

impl Claim for &Lock {
    async fn renew(&mut self) -> laravel::Result<bool> {
        self.refresh().await
    }
}

pub(super) fn lock(name: &str) -> laravel::Result<Lock> {
    cache::lock(name, LOST_AFTER_SECONDS.seconds())
}

/// Does `work`, unless another worker does what has this name.
pub async fn alone(name: &str, work: impl Future<Output = laravel::Result<()>>) -> laravel::Result<()> {
    let lock = lock(name)?;
    lock.get(|| async {
        if let Some(done) = hold(&mut &lock, work).await {
            return done;
        }
        tracing::warn!(name, "another worker took over");
        Ok(())
    })
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers each sign with what the closure says.
    struct Fake<F>(u32, F);

    /// Never answers.
    struct Silent;

    impl Claim for Silent {
        async fn renew(&mut self) -> laravel::Result<bool> {
            std::future::pending().await
        }
    }

    impl<F: Fn() -> laravel::Result<bool> + Send> Claim for Fake<F> {
        async fn renew(&mut self) -> laravel::Result<bool> {
            self.0 += 1;
            (self.1)()
        }
    }

    async fn work(seconds: u64) -> &'static str {
        tokio::time::sleep(Duration::from_secs(seconds)).await;
        "done"
    }

    #[tokio::test(start_paused = true)]
    async fn long_work_says_that_it_is_still_there() {
        let mut claim = Fake(0, || Ok(true));
        assert_eq!(hold(&mut claim, work(110)).await, Some("done"));
        assert_eq!(claim.0, 5);
    }

    #[tokio::test(start_paused = true)]
    async fn work_that_another_worker_took_over_stops() {
        assert_eq!(hold(&mut Fake(0, || Ok(false)), work(110)).await, None);
        assert_eq!(hold(&mut Fake(0, || Ok(false)), work(10)).await, Some("done"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_database_that_is_away_stops_work_only_before_another_worker_can_take_over() {
        let mut away = Fake(0, || Err(laravel::Error::msg("away")));
        assert_eq!(hold(&mut away, work(70)).await, Some("done"));
        assert_eq!(hold(&mut away, work(90)).await, None);
        assert_eq!(hold(&mut Silent, work(60)).await, Some("done"));
        assert_eq!(hold(&mut Silent, work(90)).await, None);
    }
}
