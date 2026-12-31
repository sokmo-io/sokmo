//! A full disk as the reason of a step that failed before the switch.
use super::*;
use crate::diagnosis::Room;
use crate::step::StepRun;

/// The deploy has failed already, so nobody waits long for this.
const LOOK_TIME: Duration = Duration::from_secs(15);

const FULL: (&str, &str) = ("The disk of the server is full", "Free some space, then deploy again.");
const NO_FILES: (&str, &str) = (
    "The disk of the server has no room for more files",
    "Delete files that you no longer need, then deploy again.",
);

impl Scripts {
    /// Only for a step that said itself that it could not write. `None` leaves its reason as it is.
    ///
    /// `database`: it can repeat what the database said, and only PostgreSQL on this server is known to mean a disk
    /// of this server. The look ends at `until`.
    pub(super) async fn full_disk(
        &self,
        runner: &(impl Runner + ?Sized),
        step: &PlannedStep,
        run: &StepRun,
        database: bool,
        until: Option<Instant>,
    ) -> Option<Finding> {
        if run.result.is_ok() || run.lost || !run.no_space || database && !self.postgres_here {
            return None;
        }
        // These steps write only into the folder of the site. What did not fit is removed at once, so there can be
        // room again by now, and their word is enough.
        let site_only = matches!(step.key, keys::DOWNLOAD | keys::LINK_SHARED);
        let room = self.room(runner, database, site_only, until).await;
        let (message, action) = match room {
            Some(Room::NoFiles) => NO_FILES,
            Some(Room::NoSpace | Room::Little) => FULL,
            _ if site_only => FULL,
            _ => return None,
        };
        Some(Finding {
            message: message.into(),
            action: action.into(),
        })
    }

    async fn room(
        &self,
        runner: &(impl Runner + ?Sized),
        database: bool,
        site_only: bool,
        until: Option<Instant>,
    ) -> Option<Room> {
        let left = until.map_or(LOOK_TIME, |until| until.saturating_duration_since(Instant::now()));
        if left.is_zero() {
            return None;
        }
        let look = diagnosis::look(
            runner,
            &self.site,
            self.agent,
            self.root,
            self.postgres_here,
            run::switch_time(),
            false,
        );
        let server = tokio::time::timeout(left.min(LOOK_TIME), look).await.ok()??;
        Some(server.room(database, site_only))
    }
}
