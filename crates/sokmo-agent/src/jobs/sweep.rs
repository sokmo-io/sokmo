use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Result, ensure};
use sokmo_engine::agent::DatabaseIdentity;
use sokmo_engine::copies::DatabaseName;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::job::{JobProblem, JobState, JobWork, job_id_time};

use super::finish::{Cleanup, Pending};
use super::{Jobs, KEEP};
use crate::host::Host;

pub(super) enum Admission {
    Ready,
    Busy(String),
    Refused(JobProblem),
}

enum Previous {
    Busy,
    Pending(Pending),
    Ended(Duration),
}

impl Pending {
    fn blocks(self, program: DatabaseKind) -> Option<JobProblem> {
        match self {
            Self::Restore(kind) if kind == program => Some(JobProblem::RestoreCleanup),
            Self::Switch if program == DatabaseKind::Postgresql => Some(JobProblem::SwitchPending),
            _ => None,
        }
    }
}

fn present(host: &impl Host, database: &DatabaseIdentity) -> Result<bool> {
    let name = DatabaseName {
        kind: database.kind,
        name: database.name.clone(),
    };
    crate::database::present(host, name)
}

/// A failed read alone does not prove that the database disappeared after admission.
pub(super) fn read_problem(host: &impl Host, database: &DatabaseIdentity) -> JobProblem {
    match present(host, database) {
        Ok(false) => JobProblem::DatabaseMissing,
        _ => JobProblem::DatabaseUnreadable,
    }
}

impl<H: Host> Jobs<'_, H> {
    pub(super) fn admit(&self, now: Duration, work: &JobWork, cleanup: Cleanup) -> Result<Admission> {
        let admission = self.sweep(now, work, cleanup)?;
        if !matches!(admission, Admission::Ready) {
            return Ok(admission);
        }
        let checked = self.check(work);
        // PostgreSQL checks the database and its owner together. A marked MySQL or MariaDB
        // account can outlive the database. A failed ownership check alone proves neither is gone.
        if let JobWork::RestoreDatabase { database, .. } = work
            && (checked.is_err() || database.kind != DatabaseKind::Postgresql)
        {
            match present(self.host, database) {
                Ok(true) => {}
                Ok(false) => return Ok(Admission::Refused(JobProblem::DatabaseMissing)),
                Err(_) => return Ok(Admission::Refused(JobProblem::DatabaseUnavailable)),
            }
        }
        checked?;
        Ok(Admission::Ready)
    }

    /// Removes old files and what killed writers left. A live or uncertain unit takes precedence over a refusal.
    pub(super) fn sweep(&self, now: Duration, work: &JobWork, cleanup: Cleanup) -> Result<Admission> {
        // Repair keeps its own data, but also changes PostgreSQL's settings when the two share a server.
        let program = match work {
            JobWork::InstallDatabase { .. } if crate::system::role(self.host)?.needs("postgresql") => {
                Some(DatabaseKind::Postgresql)
            }
            _ => work.database().map(|database| database.kind),
        };
        let mut remove = Vec::new();
        let mut stops = HashSet::new();
        let mut admission = Admission::Ready;
        for path in self.files(program)? {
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
                let ended = match self.previous(id, cleanup)? {
                    Previous::Busy => return Ok(Admission::Busy(id.into())),
                    Previous::Pending(pending) => {
                        stops.insert(self.stopping(id));
                        if let Some(problem) = program.and_then(|program| pending.blocks(program)) {
                            admission = Admission::Refused(problem);
                        }
                        continue;
                    }
                    Previous::Ended(at) => at,
                };
                // The end of a switch can come days later, and the panel has not heard of it then.
                if now.saturating_sub(made.max(ended)) <= KEEP {
                    continue;
                }
            }
            remove.push(path);
        }
        for path in remove {
            if !stops.contains(&path) {
                fs::remove_file(path)?;
            }
        }
        Ok(admission)
    }

    /// What the next job needs comes first. Another program that hangs could use up the time.
    fn files(&self, program: Option<DatabaseKind>) -> Result<Vec<PathBuf>> {
        let mut paths = fs::read_dir(&self.dir)?
            .map(|entry| Ok(entry?.path()))
            .collect::<Result<Vec<_>>>()?;
        paths.sort_by_cached_key(|path| {
            let name = path.file_name().and_then(|name| name.to_str());
            let id = name.and_then(|name| name.strip_suffix(".json"));
            let status = id.and_then(|id| self.read(id).ok().flatten());
            let needed = status.is_some_and(|status| Some(status.database) == program);
            (!needed, path.clone())
        });
        Ok(paths)
    }

    fn previous(&self, id: &str, cleanup: Cleanup) -> Result<Previous> {
        let status = match self.read(id) {
            Ok(Some(status)) => status,
            Err(error) if !error.is::<serde_json::Error>() => return Err(error),
            // With damaged JSON only the unit can tell us the job has ended.
            _ if matches!(self.alive(id), Ok(false)) => return Ok(Previous::Ended(Duration::ZERO)),
            _ => return Ok(Previous::Busy),
        };
        ensure!(status.id == id, "Damaged job status");
        let status = if status.state == JobState::Running {
            match self.settle_running(id, cleanup) {
                Ok(status) => status,
                Err(error) => return Ok(Previous::Pending(error.downcast()?)),
            }
        } else {
            status
        };
        match status.state {
            JobState::Running => Ok(Previous::Busy),
            JobState::Unknown if status.finished_at.is_none() && !matches!(self.alive(id), Ok(false)) => {
                Ok(Previous::Busy)
            }
            _ => Ok(Previous::Ended(Duration::from_secs(status.finished_at.unwrap_or(0)))),
        }
    }
}
