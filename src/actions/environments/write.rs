//! What a write of shared/.env can tell us about the file left on the server.

use sokmo_engine::{ENV_KEY_MOVED, ENV_NOT_KNOWN, ENV_NOT_REPLACED, ENV_UNCHANGED, RemoteCommand};

use super::{EnvCutOff, EnvNotKnown, KeyMoved, NotSaved};
use crate::services::commands;
use crate::services::remote::Connection;

pub(in crate::actions) async fn send(connection: &Connection, command: &RemoteCommand) -> Result<(), NotSaved> {
    write_result(commands::capture(&*connection.runner, command).await)
}

fn write_result(answer: laravel::Result<commands::Captured>) -> Result<(), NotSaved> {
    let written = match answer {
        Ok(written) => written,
        Err(error) if commands::never_ran(&error) => return Err(NotSaved::Unchanged(error)),
        Err(error) => return Err(NotSaved::Lost(error)),
    };
    if written.succeeded {
        return Ok(());
    }
    let says = |words: &str| written.lines.iter().any(|line| line == words);
    if written.disconnected {
        return Err(NotSaved::Lost(EnvCutOff(
            "The connection to the server broke while saving. Its .env is whole: the old one, or the new one already. \
             Retry to be sure.",
        ).into()));
    }
    let failure = || write_error(&written);
    Err(if written.timed_out {
        NotSaved::Lost(failure())
    } else if says(ENV_KEY_MOVED) {
        NotSaved::unchanged(KeyMoved)
    } else if says(ENV_NOT_KNOWN) {
        NotSaved::unchanged(EnvNotKnown)
    } else if says(ENV_NOT_REPLACED) {
        NotSaved::unchanged(EnvCutOff(ENV_NOT_REPLACED))
    } else if says(ENV_UNCHANGED) {
        NotSaved::Unchanged(failure())
    } else {
        NotSaved::Uncertain(failure())
    })
}

#[derive(Debug, thiserror::Error)]
pub(in crate::actions) enum WriteFailure {
    #[error("Another change of shared/.env is still going. Try again in a minute.")]
    Busy,
    #[error("The disk of the server is full. Free some space, then try again.")]
    FullDisk,
    #[error("The file system of the server is read-only. Make it writable, then try again.")]
    ReadOnly,
}

fn write_error(written: &commands::Captured) -> laravel::Error {
    let contains = |words: &str| written.lines.iter().any(|line| line.contains(words));
    if written.code == Some(5) {
        WriteFailure::Busy.into()
    } else if contains("No space left on device") {
        WriteFailure::FullDisk.into()
    } else if contains("Read-only file system") {
        WriteFailure::ReadOnly.into()
    } else {
        laravel::Error::msg(format!("Writing shared/.env failed with {}. Try again.", written.exit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reason(code: i32, detail: &str) -> String {
        let Err(failure) = write_result(Ok(commands::Captured {
            succeeded: false,
            lines: vec![format!("APP_KEY=private-output {detail}"), ENV_UNCHANGED.into()],
            exit: code.to_string(),
            code: Some(code),
            disconnected: false,
            timed_out: false,
        })) else {
            panic!("the write failed");
        };
        let error = failure.into_error();
        assert!(!format!("{error:?}").contains("private-output"));
        super::super::told(&error).expect("a safe reason for setup and push")
    }

    #[test]
    fn a_full_disk_is_named_without_the_output() {
        assert_eq!(
            reason(1, "No space left on device"),
            "The disk of the server is full. Free some space, then try again."
        );
    }

    #[test]
    fn a_read_only_file_system_is_named_without_the_output() {
        assert_eq!(
            reason(1, "Read-only file system"),
            "The file system of the server is read-only. Make it writable, then try again."
        );
    }

    #[test]
    fn a_busy_environment_is_named_without_the_output() {
        assert_eq!(
            reason(5, ""),
            "Another change of shared/.env is still going. Try again in a minute."
        );
    }

    #[test]
    fn a_failed_environment_write_never_copies_output_into_the_error() {
        for code in [1, 124, 255] {
            let Err(failure) = write_result(Ok(commands::Captured {
                succeeded: false,
                lines: vec!["APP_KEY=private-output".into()],
                exit: code.to_string(),
                code: Some(code),
                disconnected: code == 255,
                timed_out: code == 124,
            })) else {
                panic!("the write failed");
            };
            assert!(!format!("{:?}", failure.into_error()).contains("private-output"));
        }
    }

    #[test]
    fn a_failed_write_is_unchanged_only_with_proof() {
        use sokmo_engine::RunnerError;

        let failed = |code: i32, line: &str| {
            write_result(Ok(commands::Captured {
                succeeded: false,
                lines: vec![line.to_owned()],
                exit: code.to_string(),
                code: Some(code),
                disconnected: code == 255,
                timed_out: code == 124,
            }))
        };
        for code in [124, 255] {
            assert!(matches!(failed(code, ""), Err(NotSaved::Lost(_))));
        }
        for reason in [ENV_UNCHANGED, ENV_NOT_REPLACED] {
            assert!(matches!(failed(1, reason), Err(NotSaved::Unchanged(_))));
        }
        assert!(matches!(failed(1, "rename failed"), Err(NotSaved::Uncertain(_))));
        let refused = RunnerError::Refused("stopped before sending".into());
        assert!(matches!(write_result(Err(refused.into())), Err(NotSaved::Unchanged(_))));
        assert!(matches!(
            write_result(Err(RunnerError::Lost.into())),
            Err(NotSaved::Lost(_))
        ));
    }
}
