//! Jobs that a server finishes without the panel. See [`sokmo_engine::job`].

use sokmo_engine::RemoteCommand;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::job::{self, JOB_AGENT, JobAnswer, JobLimits, JobProblem, JobRequest, JobWork, Upload};
use sokmo_engine::php::PhpVersion;
use sokmo_engine::php::extensions::ExtensionChoice;
use sokmo_engine::php::settings::PhpSettings;
use sokmo_engine::restore::Download;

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

/// So a test that begins at night is over before most people work.
const TEST_SECONDS: u32 = 3 * 60 * 60;

/// A new job that restores a backup into a second database of the site. Without a name to keep, it
/// is a test: the server removes the database after it counted the rows.
pub fn restore_database(site: &Site, download: Download, keep_as: Option<&str>) -> JobRequest {
    let limits = match keep_as {
        Some(_) => JobLimits::RESTORE,
        None => JobLimits {
            seconds: TEST_SECONDS,
            ..JobLimits::RESTORE
        },
    };
    JobRequest {
        id: laravel::str::uuid7().to_string(),
        work: JobWork::RestoreDatabase {
            database: site.database_identity(),
            download,
            keep_as: keep_as.map(str::to_owned),
        },
        limits,
    }
}

/// A new job that gives a copy the name of the site's database, and that one another name.
pub fn switch_database(site: &Site, copy: &str, keep_as: &str) -> JobRequest {
    JobRequest {
        id: laravel::str::uuid7().to_string(),
        work: JobWork::SwitchDatabase {
            database: site.database_identity(),
            copy: copy.to_owned(),
            keep_as: keep_as.to_owned(),
        },
        limits: JobLimits::DATABASE,
    }
}

/// A new job that removes a copy of the site's database.
pub fn remove_copy(site: &Site, copy: &str) -> JobRequest {
    JobRequest {
        id: laravel::str::uuid7().to_string(),
        work: JobWork::RemoveCopy {
            database: site.database_identity(),
            copy: copy.to_owned(),
        },
        limits: JobLimits::DATABASE,
    }
}

/// A new job that installs a PHP version. It does nothing when the server has all of it.
pub fn install_php(version: PhpVersion) -> JobRequest {
    JobRequest {
        id: laravel::str::uuid7().to_string(),
        work: JobWork::InstallPhp { version },
        limits: JobLimits::PACKAGES,
    }
}

/// The job that installs a database program beside the server's setup. It does nothing when the server has
/// all of it.
pub fn install_database(id: &str, program: DatabaseKind, version: &str) -> JobRequest {
    JobRequest {
        id: id.to_owned(),
        work: JobWork::InstallDatabase {
            program,
            version: version.to_owned(),
        },
        limits: JobLimits::PACKAGES,
    }
}

/// The job that removes a PHP version. The server refuses when something uses it.
pub fn remove_php(id: &str, version: PhpVersion) -> JobRequest {
    JobRequest {
        id: id.to_owned(),
        work: JobWork::RemovePhp { version },
        limits: JobLimits::PACKAGES,
    }
}

/// The job that changes the PHP version, settings or extensions of a site. It installs first what the
/// server lacks. `None` keeps what the site has.
pub fn change_php(
    id: &str,
    site: &Site,
    version: PhpVersion,
    settings: Option<PhpSettings>,
    extensions: Option<ExtensionChoice>,
) -> JobRequest {
    JobRequest {
        id: id.to_owned(),
        work: JobWork::ChangePhp {
            site: site.id,
            owner: site.public_id.to_string(),
            version,
            settings,
            extensions,
            health_path: site.health_path.clone(),
        },
        limits: JobLimits::PACKAGES,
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
        if result.last_line().contains(JobProblem::SiteBusy.message()) {
            return Err(JobProblem::SiteBusy.into());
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
