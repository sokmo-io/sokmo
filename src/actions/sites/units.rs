use sokmo_engine::{RemoteCommand, Runner};

use crate::models::DaemonStatus;
use crate::services::commands::{self, Captured};

pub(super) fn restart_state(answer: &Captured) -> laravel::Result<&str> {
    if let [line] = answer.lines.as_slice()
        && sokmo_engine::look::UnitState::from_active_state(line.trim()).is_some()
    {
        return Ok(line.trim());
    }
    Err(laravel::Error::msg(
        "the server did not give one known service state. Check again in five minutes.",
    ))
}

pub(super) async fn read(
    runner: &dyn Runner,
    command: &RemoteCommand,
    expected: usize,
    redact: impl FnOnce(&str) -> String,
) -> laravel::Result<Vec<DaemonStatus>> {
    let read = commands::capture_data(runner, command).await?;
    if !read.succeeded {
        return Err(laravel::Error::msg(format!(
            "Could not read service states ({}). {} Check the services on the server.",
            read.exit,
            redact(read.last_line().trim())
        )));
    }
    if read.lines.len() != expected {
        return Err(laravel::Error::msg(format!(
            "Expected {expected} service states, got {}. Check again in five minutes.",
            read.lines.len()
        )));
    }

    Ok(read.lines.iter().map(|line| state_of(line.trim())).collect())
}

pub(super) fn state_of(word: &str) -> DaemonStatus {
    match word {
        "active" => DaemonStatus::Active,
        "failed" => DaemonStatus::Failed,
        _ => DaemonStatus::Inactive,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sokmo_engine::{FakeResponse, FakeRunner};

    fn command(key: &str) -> RemoteCommand {
        RemoteCommand {
            key: key.into(),
            script: String::new(),
            display: key.into(),
            stdin: None,
            timeout: std::time::Duration::from_secs(30),
        }
    }

    #[tokio::test]
    async fn a_warning_is_not_an_extra_service() {
        let runner = FakeRunner::new();
        runner.on_key(
            "site.status",
            FakeResponse::ok()
                .stdout("active")
                .stdout("failed")
                .stdout("active")
                .stderr("warning"),
        );
        assert_eq!(
            read(&runner, &command("site.status"), 3, str::to_owned).await.unwrap(),
            [DaemonStatus::Active, DaemonStatus::Failed, DaemonStatus::Active]
        );
    }

    #[tokio::test]
    async fn a_failed_read_keeps_the_servers_reason() {
        let runner = FakeRunner::new();
        runner.on_key("site.status", FakeResponse::exit(1).stderr("unit not found"));
        let error = read(&runner, &command("site.status"), 3, str::to_owned)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("unit not found"), "{error}");
    }

    #[tokio::test]
    async fn a_restart_needs_one_known_state() {
        for answer in [
            FakeResponse::ok(),
            FakeResponse::ok().stdout("unknown"),
            FakeResponse::ok().stdout("active failed"),
            FakeResponse::ok().stdout("active").stdout("failed"),
        ] {
            let runner = FakeRunner::new();
            runner.on_key("site.restart", answer);
            let result = commands::capture_data(&runner, &command("site.restart")).await.unwrap();
            assert!(restart_state(&result).is_err(), "{:?}", result.lines);
        }
    }
}
