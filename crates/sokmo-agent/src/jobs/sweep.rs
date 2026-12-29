use std::fs;
use std::time::Duration;

use anyhow::Result;
use sokmo_engine::job::{JobState, job_id_time};

use super::{Jobs, KEEP};
use crate::host::Host;

impl<H: Host> Jobs<'_, H> {
    /// Removes old files and what killed writers left. Returns a job that may still be running.
    pub(super) fn sweep(&self, now: Duration) -> Result<Option<String>> {
        let mut remove = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            let path = entry?.path();
            let name = path.file_name().and_then(|name| name.to_str());
            // The log of a build. The panel can still be reading it.
            let log = name.and_then(|name| job_id_time(name.strip_suffix(".log")?));
            if log.is_some_and(|made| now.saturating_sub(Duration::from_millis(made)) <= KEEP) {
                continue;
            }
            let id = name
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|id| Some((id, Duration::from_millis(job_id_time(id)?))));
            if let Some((id, made)) = id {
                let status = match self.read(id) {
                    Ok(Some(_)) => self.settled(id)?,
                    // Without a status only the unit can tell us the job has ended.
                    _ if matches!(self.alive(id), Ok(false)) => None,
                    _ => return Ok(Some(id.into())),
                };
                if status.as_ref().is_some_and(|s| s.state == JobState::Running) {
                    return Ok(Some(id.into()));
                }
                // The end of a switch can come days later, and the panel has not heard of it then.
                let ended = Duration::from_secs(status.and_then(|s| s.finished_at).unwrap_or(0));
                if now.saturating_sub(made.max(ended)) <= KEEP {
                    continue;
                }
            }
            remove.push(path);
        }
        for path in remove {
            fs::remove_file(path)?;
        }
        Ok(None)
    }
}
