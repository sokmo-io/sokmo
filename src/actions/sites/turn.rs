use std::time::{Duration, Instant};

use laravel::cache;
use laravel::time::ToSpan;
use sokmo_engine::{RemoteCommand, Runner};

use crate::actions::environments::{self, KeyLines, NotSaved};
use crate::models::Site;
use crate::services::commands::{self, Captured};
use crate::services::remote::Connection;

/// Another restart holds the turn of this site, or one whose end nobody saw.
#[derive(Debug, thiserror::Error)]
#[error("another restart of this site may still run. Try again in a few minutes.")]
pub(crate) struct RestartBusy;

/// The connection ended first, and the server goes on with what it was told.
#[derive(Debug, thiserror::Error)]
#[error("the connection to the server ended before it answered. The restart may still run.")]
struct NoAnswer;

/// The turn to restart a site. While one restart runs, no other is sent into it.
pub(crate) struct Turn {
    lock: cache::Lock,
    lost: bool,
    lost_write: bool,
}

impl Turn {
    /// Longer than the longest command, and the time a worker then still has to stop.
    const MINUTES: i64 = 8;
    /// What a job waits for the restart of somebody else.
    const WAIT: Duration = Duration::from_secs(4 * 60);
    /// A write of `.env` without an answer waits up to 50 seconds for another one, and is done a moment later. Shorter
    /// than `WAIT`, so that the next job gets its turn.
    const AFTER_LOST_WRITE: i64 = 90;

    // Not `Lock::get`: it gives the lock back when the request ends early, and the server is still busy then.
    pub(super) async fn take(site: &Site) -> laravel::Result<Self> {
        let lock = cache::lock(&format!("site:restart:{}", site.id), Self::MINUTES.minutes())?;
        if !lock.acquire().await? {
            return Err(RestartBusy.into());
        }
        Ok(Self {
            lock,
            lost: false,
            lost_write: false,
        })
    }

    /// For a job, which has the time to wait.
    pub(crate) async fn wait(site: &Site) -> laravel::Result<Self> {
        let started = Instant::now();
        loop {
            match Self::take(site).await {
                Err(error) if error.is::<RestartBusy>() && started.elapsed() < Self::WAIT => {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                taken => return taken,
            }
        }
    }

    /// Before each further restart in the same turn. `false`: it is over, and may be with somebody else.
    pub(super) async fn keep(&self) -> laravel::Result<bool> {
        self.lock.refresh().await
    }

    /// A job can outlast its turn. Renew it before the next command, or wait for another.
    pub(crate) async fn keep_or_wait(&mut self, site: &Site) -> laravel::Result<()> {
        if self.is_over().await {
            *self = Self::wait(site).await?;
        }
        Ok(())
    }

    /// Surely over. A cache that does not answer says nothing, and this turn lasts for minutes.
    async fn is_over(&self) -> bool {
        matches!(self.keep().await, Ok(false))
    }

    pub(crate) async fn run(&mut self, runner: &dyn Runner, command: &RemoteCommand) -> laravel::Result<Captured> {
        let answer = commands::capture(runner, command).await;
        self.ended(answer)
    }

    /// For a restart that answers with a state. The other one also takes long lines of an app, which nobody reads.
    pub(super) async fn run_for_state(
        &mut self,
        runner: &dyn Runner,
        command: &RemoteCommand,
    ) -> laravel::Result<Captured> {
        let answer = commands::capture_data(runner, command).await;
        self.ended(answer)
    }

    fn ended(&mut self, answer: laravel::Result<Captured>) -> laravel::Result<Captured> {
        match answer {
            Ok(answer) if !answer.disconnected && !answer.timed_out => Ok(answer),
            Err(error) if commands::never_ran(&error) => Err(error),
            _ => {
                self.lost = true;
                Err(NoAnswer.into())
            }
        }
    }

    pub(crate) async fn put(
        &mut self,
        connection: &Connection,
        site: &mut Site,
        seen: Option<KeyLines>,
        text: impl Fn(&Site) -> String,
    ) -> Result<(), NotSaved> {
        self.wrote(environments::put(connection, site, seen, text).await)
    }

    /// Creating the directories also writes the first `.env` if it is missing.
    pub(crate) async fn directories(
        &mut self,
        connection: &Connection,
        command: &RemoteCommand,
    ) -> laravel::Result<()> {
        environments::send(connection, command).await.map_err(|failure| {
            // It may run for longer than a write of `.env`, so the whole turn stays.
            self.lost |= matches!(failure, NotSaved::Lost(_));
            failure.into_error()
        })
    }

    fn wrote(&mut self, result: Result<(), NotSaved>) -> Result<(), NotSaved> {
        if matches!(result, Err(NotSaved::Lost(_))) {
            self.lost_write = true;
        }
        result
    }

    pub(crate) async fn require(&mut self, connection: &Connection, command: &RemoteCommand) -> laravel::Result<()> {
        self.run(&*connection.runner, command).await?.require(command).map(drop)
    }

    /// The last restart ended without an answer, or an earlier one of this turn did.
    pub(crate) fn lost(&self) -> bool {
        self.lost
    }

    /// Without an answer, the turn ends by itself. What was done counts, also when the lock stays.
    pub(crate) async fn give_back(self) {
        if self.lost {
            return;
        }
        if self.lost_write {
            let _ = self.lock.refresh_for(Self::AFTER_LOST_WRITE.seconds()).await;
            return;
        }
        if let Err(error) = self.lock.release().await {
            tracing::warn!(lock = self.lock.name(), %error, "could not give back the turn to restart a site");
        }
    }
}
