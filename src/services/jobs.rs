//! Jobs that a server finishes without the panel. See [`sokmo_engine::job`].

use sokmo_engine::RemoteCommand;
use sokmo_engine::job::{self, JOB_AGENT, JobAnswer, JobLimits, JobRequest, JobWork, Upload};

use super::{commands, remote::Connection};
use crate::models::Site;

/// A new job that measures a dump of the site's database. Save its ID before sending it: after a
/// lost connection the same request is safe to send again.
pub fn measure_dump(site: &Site) -> JobRequest {
    JobRequest {
        id: laravel::str::uuid7().to_string(),
        work: JobWork::MeasureDump {
            database: site.database_identity(),
        },
        limits: JobLimits::STREAMED_DUMP,
    }
}

/// A new job that sends an encrypted dump of the site's database to storage.
pub fn back_up(site: &Site, upload: Upload) -> JobRequest {
    JobRequest {
        id: laravel::str::uuid7().to_string(),
        work: JobWork::BackUp {
            database: site.database_identity(),
            upload,
        },
        limits: JobLimits::STREAMED_DUMP,
    }
}

pub async fn start(connection: &Connection, request: &JobRequest) -> laravel::Result<JobAnswer> {
    send(connection, job::start(request)?).await
}

pub async fn status(connection: &Connection, id: &str) -> laravel::Result<JobAnswer> {
    send(connection, job::status(id)?).await
}

pub async fn stop(connection: &Connection, id: &str) -> laravel::Result<JobAnswer> {
    send(connection, job::stop(id)?).await
}

async fn send(connection: &Connection, command: RemoteCommand) -> laravel::Result<JobAnswer> {
    let (major, minor, patch) = JOB_AGENT;
    let too_old = || {
        laravel::Error::msg(format!(
            "This server needs sokmo-agent {major}.{minor}.{patch} or later."
        ))
    };
    if !connection.agent() {
        return Err(too_old());
    }
    let result = commands::capture_data(&*connection.runner, &command).await?;
    if !result.succeeded {
        // A database server's older agent has its own words for it.
        if ["Unknown operation", "Database server operation required"]
            .iter()
            .any(|words| result.last_line().contains(words))
        {
            return Err(too_old());
        }
        return Err(laravel::Error::msg(format!(
            "{} failed ({}): {}",
            command.display,
            result.exit,
            result.last_line()
        )));
    }
    JobAnswer::parse(&result.lines.join("\n"))
        .ok_or_else(|| laravel::Error::msg(format!("{} gave an answer Sokmo cannot read.", command.display)))
}
