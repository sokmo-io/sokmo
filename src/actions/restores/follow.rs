use super::*;
use sokmo_engine::job::SWITCH_NOT_KNOWN;

/// How the note begins while the restore itself is over.
const CLEANUP: &str = "Sokmo could not clean up the unfinished restore on";

/// Whether the server waits only for the clean-up. After one lost look the restore can still be running.
pub(crate) fn cleaning_up(restore: &BackupRestore) -> bool {
    restore.status == RestoreStatus::Restoring && restore.error.as_ref().is_some_and(|error| error.starts_with(CLEANUP))
}

/// Only the agent's known messages can name a program. Never display the command output.
fn pending_note(error: &str, server: &str) -> Option<String> {
    if error.contains(SWITCH_NOT_KNOWN) {
        return Some(format!(
            "PostgreSQL on {server} has not said yet whether the switch happened, so Sokmo does not know yet which \
             database the site uses. Sokmo keeps asking."
        ));
    }
    let program = DatabaseKind::ALL
        .into_iter()
        .find(|kind| error.contains(JobProblem::RestoreCleanup.message_for(*kind)))?;
    Some(format!(
        "{CLEANUP} {server}. Check that {} is running. Sokmo keeps asking.",
        program.name()
    ))
}

/// What a step looks like in the output.
fn words(job: &JobStatus) -> Option<(&'static str, RestoreStep)> {
    Some(match job.step {
        JobStep::ReadingBackup => ("Opening the backup and looking for free disk space", RestoreStep::Check),
        JobStep::RestoringData => ("Reading the data into a new database", RestoreStep::Read),
        JobStep::BuildingIndexes => ("All data is in. Building indexes and checking keys", RestoreStep::Index),
        JobStep::CountingRows => ("Counting the rows of every table", RestoreStep::Count),
        JobStep::SwitchingDatabase => (
            "Closing the site's connections and changing the names",
            RestoreStep::Switch,
        ),
        JobStep::RemovingDatabase => ("Removing the copy", RestoreStep::Remove),
        _ => return None,
    })
}

pub(super) async fn follow(remote: &dyn Remote, mut restore: BackupRestore) -> laravel::Result<bool> {
    restore.load(BackupRestore::server).await?;
    let (Some(server), Some(job)) = (Option::<Server>::clone(&restore.server), restore.job_id) else {
        return Ok(false);
    };
    let sent = restore.sent_at.unwrap_or(restore.updated_at);
    let known = match remote.connect_for_poll(&server).await {
        Ok(ssh) => match jobs::status(&ssh, &job.to_string()).await {
            Ok(JobAnswer::Job(status)) => Ok(status),
            Ok(_) if sent > ago(jobs::ARRIVAL_MINUTES.minutes()) => return Ok(true),
            Ok(_) => {
                let came = sent <= ago(RECORDED_DAYS.days()) || told(&restore, sent);
                return Box::pin(without_record(&ssh, &server, &restore, came)).await;
            }
            Err(error) if jobs::lost(&ssh, &job.to_string(), &error).await => {
                return Box::pin(without_record(&ssh, &server, &restore, true)).await;
            }
            Err(error) => Err(error),
        },
        Err(error) => Err(error),
    };
    let status = match known {
        Ok(status) => status,
        Err(error) => {
            let pending = pending_note(&error.to_string(), &server.name);
            if pending.is_none() && restore.purpose.is_test() && sent <= ago(GIVE_UP_HOURS.hours()) {
                restore_leftovers::note(&restore).await?;
                let reason = if jobs::newer(&error) {
                    jobs::newer_note(&server.name)
                } else {
                    format!("Sokmo could not reach {} for a day.", server.name)
                };
                Box::pin(settle(&restore, End::Failed(reason.into()))).await?;
                return Ok(false);
            }
            let note = pending.unwrap_or_else(|| {
                if jobs::newer(&error) {
                    jobs::newer_note(&server.name)
                } else {
                    format!(
                        "Sokmo cannot reach {} right now. The work goes on there, and Sokmo keeps asking.",
                        server.name
                    )
                }
            });
            // Of a job that is over, the last thing that the server said stays.
            if restore.unsure_since.is_none() && restore.error.as_ref() != Some(&note) {
                update!(still(&restore) { error: Some(note) }).await?;
            }
            return Ok(true);
        }
    };
    let end = match (status.state, status.problem) {
        (JobState::Running, _) => None,
        // A word from a newer agent. Only the end time tells whether it still works.
        (JobState::Unknown, _) if status.finished_at.is_none() => None,
        (JobState::Succeeded, _) => Some(End::Done(Some(Box::new(status.clone())))),
        (JobState::Stopped, _) => Some(End::Stopped(
            "It was stopped on the server. Nothing was changed.".to_owned(),
        )),
        (JobState::Failed | JobState::Unknown, problem) => Some(End::Failed(explain(problem, &status))),
    };
    if let Some(end) = end {
        Box::pin(settle(&restore, end)).await?;
        return Ok(false);
    }
    let log = match words(&status) {
        Some((words, part)) => with(&restore, step(words, Some(part))),
        None => restore.log.0.clone(),
    };
    let bytes = if restore.status == RestoreStatus::Restoring {
        i64::try_from(status.bytes).ok()
    } else {
        restore.bytes
    };
    update!(still(&restore) {
        bytes,
        log: Json(log),
        unsure_since: None::<Timestamp>,
        error: None::<String>,
    })
    .await?;
    Ok(true)
}

/// Whether the server said anything about the job that was sent at this time.
fn told(restore: &BackupRestore, sent: Timestamp) -> bool {
    let progress = |line: &RestoreLine| line.step.is_some() && line.at >= sent;
    restore.log.0.iter().any(progress) || (restore.status == RestoreStatus::Restoring && restore.bytes.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_names_only_the_program_and_server() {
        for kind in DatabaseKind::ALL {
            let reply = format!("private detail: {}", JobProblem::RestoreCleanup.message_for(kind));
            let note = pending_note(&reply, "web-1").unwrap();
            assert!(note.contains(kind.name()) && note.contains("web-1") && note.contains("keeps asking"));
            assert!(!note.contains("private"));
        }
        assert!(pending_note("Connection timed out", "web-1").is_none());
    }
}
