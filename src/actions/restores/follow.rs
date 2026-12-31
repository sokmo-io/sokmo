use super::*;
use crate::actions::{database_answers, kept_databases};
use sokmo_engine::job::SWITCH_NOT_KNOWN;
use sokmo_engine::look::UnitState;

/// How the note begins while the restore itself is over.
const CLEANUP: &str = "Sokmo could not clean up the unfinished restore on";

/// Whether the server waits only for the clean-up. After one lost look the restore can still be running.
pub(crate) fn cleaning_up(restore: &BackupRestore) -> bool {
    restore.status.phase() == RestoreStatus::Restoring
        && restore.error.as_ref().is_some_and(|error| error.starts_with(CLEANUP))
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

/// A test can stop before the job, and older agents can refuse it without a record.
/// A refusal alone can also mean that the owner mark is wrong.
pub(super) async fn database_problem(
    ssh: &Connection,
    server: &Server,
    site: &Site,
    restore: &BackupRestore,
) -> Option<Why> {
    let kind = site.database_program();
    if kept_databases::can_ask(server)
        && let Some(present) = kept_databases::exists(&*ssh.runner, kind, &site.database_name()).await
    {
        return (!present).then(|| missing_for(kind, server, restore));
    }
    let answers = database_answers::read(ssh).await.ok()?;
    let program = answers.programs.iter().find(|answer| answer.kind == kind)?;
    (!program.answers).then(|| unavailable(kind, program.state, &server.name, server.public_id))
}

fn unavailable(kind: DatabaseKind, state: Option<UnitState>, server: &str, id: Uuid) -> Why {
    let program = kind.name();
    let text = match state {
        Some(UnitState::Stopped | UnitState::Failed) => {
            format!("{program} is not running on {server}. An owner or admin can start it on the server page.")
        }
        Some(UnitState::Running) => {
            format!("{program} is running but is not accepting connections on {server}. Check its log, then try again.")
        }
        Some(UnitState::Restarting) => format!("{program} is restarting on {server}. Try again in a moment."),
        None => format!("{program} did not answer on {server}. Check the server page, then try again."),
    };
    Why {
        text,
        help: Some(RestoreHelp::Server(id)),
        fault: Fault::Other,
    }
}

pub(super) fn update_agent(server: &Server) -> Why {
    let (major, minor, patch) = RECOVERY_AGENT;
    Why {
        text: format!(
            "The database is missing. Update sokmo-agent on {} to {major}.{minor}.{patch} or later first.",
            server.name
        ),
        help: Some(RestoreHelp::Server(server.public_id)),
        fault: Fault::Missing,
    }
}

fn missing_for(kind: DatabaseKind, server: &Server, restore: &BackupRestore) -> Why {
    if kind != DatabaseKind::Postgresql || restore.purpose.is_test() || !can_stop(restore) {
        return missing_database();
    }
    recovery_reason(server)
}

pub(super) fn recovery_reason(server: &Server) -> Why {
    if !can_recover(server) {
        return update_agent(server);
    }
    Why {
        text: "The database is missing. Restore the backup into a new database.".to_owned(),
        help: None,
        fault: Fault::Missing,
    }
}

pub(super) fn failure(status: &JobStatus, server: &Server, restore: &BackupRestore) -> Why {
    if status.problem == Some(JobProblem::DatabaseMissing) {
        return missing_for(status.database, server, restore);
    }
    explain(status, &server.name, server.public_id)
}

fn missing_database() -> Why {
    Why {
        text: JobProblem::DatabaseMissing.message().to_owned(),
        help: Some(RestoreHelp::ByHand),
        fault: Fault::Other,
    }
}

pub(super) fn explain(status: &JobStatus, server: &str, id: Uuid) -> Why {
    let Some(problem) = status.problem else {
        return "It failed on the server.".to_owned().into();
    };
    let program = status.database.name();
    match problem {
        JobProblem::DatabaseUnavailable => return unavailable(status.database, None, server, id),
        JobProblem::DatabaseMissing => return missing_database(),
        JobProblem::DatabaseSetupFailed => {
            return format!(
                "{program} could not prepare a temporary database on {server}. Check its log, then try again."
            )
            .into();
        }
        JobProblem::DatabaseUnreadable => {
            return format!(
                "{program} could not read the database of this site. Check its log on {server}, then try again."
            )
            .into();
        }
        // An older agent used the same reason before giving the program any data.
        JobProblem::RestoreFailed if status.step == JobStep::ReadingBackup => {
            return format!(
                "The restore stopped before {program} could load the data. Check its log on {server}, then try again."
            )
            .into();
        }
        _ => {}
    }
    let mut text = problem.message_for(status.database).to_owned();
    if !status.missing.is_empty() {
        text = format!("{text} Missing: {}.", status.missing.join(", "));
    }
    if let Some(space) = status.space {
        text = format!(
            "{text} It needs about {} free and has {}.",
            gigabytes(space.needed),
            gigabytes(space.free)
        );
    }
    Why {
        fault: fault(problem),
        help: None,
        text,
    }
}

fn fault(problem: JobProblem) -> Fault {
    match problem {
        JobProblem::BackupDamaged
        | JobProblem::BackupKey
        | JobProblem::OlderPostgres
        | JobProblem::MissingDatabaseExtensions
        | JobProblem::ExtensionsNotAllowed
        | JobProblem::RestoreIncomplete => Fault::Backup,
        JobProblem::DiskSpace => Fault::Space,
        JobProblem::RestoreFailed => Fault::Unsure,
        _ => Fault::Other,
    }
}

fn gigabytes(bytes: u64) -> String {
    let tenths = bytes.div_ceil(100_000_000);
    format!("{}.{} GB", tenths / 10, tenths % 10)
}

/// What a step looks like in the output.
fn words(job: &JobStatus, status: RestoreStatus) -> Option<(&'static str, RestoreStep)> {
    Some(match job.step {
        JobStep::ReadingBackup => ("Opening the backup and looking for free disk space", RestoreStep::Check),
        JobStep::RestoringData => ("Reading the data into a new database", RestoreStep::Read),
        JobStep::BuildingIndexes => ("All data is in. Building indexes and checking keys", RestoreStep::Index),
        JobStep::CountingRows => ("Counting the rows of every table", RestoreStep::Count),
        JobStep::SwitchingDatabase if status == RestoreStatus::Promoting => {
            ("Giving the restored database the site's name", RestoreStep::Switch)
        }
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
    if restore.status == RestoreStatus::Promoting && !outcome::promotion_answer(&status, &job.to_string()) {
        let note = format!("{} did not confirm this switch. Sokmo keeps asking.", server.name);
        return wait_with(&restore, note, None).await;
    }
    let end = match status.state {
        JobState::Running => None,
        // A word from a newer agent. Only the end time tells whether it still works.
        JobState::Unknown if status.finished_at.is_none() => None,
        JobState::Succeeded => Some(End::Done(Some(Box::new(status.clone())))),
        JobState::Stopped => Some(End::Stopped(
            "It was stopped on the server. Nothing was changed.".to_owned(),
        )),
        JobState::Failed | JobState::Unknown => Some(End::Failed(failure(&status, &server, &restore))),
    };
    if let Some(end) = end {
        Box::pin(settle(&restore, end)).await?;
        return Ok(false);
    }
    let log = match words(&status, restore.status) {
        Some((words, part)) => with(&restore, step(words, Some(part))),
        None => restore.log.0.clone(),
    };
    let bytes = if restore.status.phase() == RestoreStatus::Restoring {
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
    restore.log.0.iter().any(progress)
        || (restore.status.phase() == RestoreStatus::Restoring && restore.bytes.is_some())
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

    fn reason(problem: &str, step: &str, kind: DatabaseKind) -> Why {
        let status: JobStatus = serde_json::from_value(json!({
            "id": "job", "kind": "restore_database", "state": "failed", "step": step,
            "started_at": 1, "updated_at": 2, "finished_at": 2, "bytes": 0, "database": kind,
            "problem": problem
        }))
        .unwrap();
        explain(&status, "db-1", Uuid::nil())
    }

    #[test]
    fn restore_problems_are_about_the_database_and_leave_the_backup_untested() {
        for kind in DatabaseKind::ALL {
            let down = reason("database_unavailable", "starting", kind);
            assert_eq!(down.fault, Fault::Other);
            assert_eq!(down.help, Some(RestoreHelp::Server(Uuid::nil())));
            assert_eq!(
                down.text,
                format!(
                    "{} did not answer on db-1. Check the server page, then try again.",
                    kind.name()
                )
            );
            let missing = reason("database_missing", "starting", kind);
            assert_eq!(missing.fault, Fault::Other);
            assert_eq!(missing.help, Some(RestoreHelp::ByHand));
            assert_eq!(
                missing.text,
                "The database of this site is not on the server any more. Put the backup back by hand."
            );
            let unreadable = reason("database_unreadable", "restoring_data", kind);
            assert_eq!(unreadable.fault, Fault::Other);
            assert!(unreadable.text.contains(kind.name()) && !unreadable.text.contains("backup"));
        }
    }

    #[test]
    fn only_a_confirmed_stop_suggests_starting_the_program() {
        for (state, words) in [
            (
                UnitState::Stopped,
                "is not running on web-1. An owner or admin can start it",
            ),
            (
                UnitState::Failed,
                "is not running on web-1. An owner or admin can start it",
            ),
            (
                UnitState::Running,
                "is running but is not accepting connections on web-1",
            ),
            (UnitState::Restarting, "is restarting on web-1"),
        ] {
            let why = unavailable(DatabaseKind::Postgresql, Some(state), "web-1", Uuid::nil());
            assert!(why.text.contains(words), "{}", why.text);
        }
    }

    #[test]
    fn restore_problems_making_the_copy_name_the_program_and_server() {
        for kind in DatabaseKind::ALL {
            let why = reason("database_setup_failed", "restoring_data", kind);
            assert_eq!(why.fault, Fault::Other);
            assert_eq!(
                why.text,
                format!(
                    "{} could not prepare a temporary database on db-1. Check its log, then try again.",
                    kind.name()
                )
            );
        }
    }

    #[test]
    fn restore_problems_before_an_old_agent_sent_data_say_nothing_about_the_backup() {
        let why = reason("restore_failed", "reading_backup", DatabaseKind::Postgresql);
        assert_eq!(why.fault, Fault::Other);
        assert!(!why.text.contains("backup"), "{}", why.text);
        assert_eq!(
            reason("restore_failed", "restoring_data", DatabaseKind::Postgresql).fault,
            Fault::Unsure
        );
    }
}
