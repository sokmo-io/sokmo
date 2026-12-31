//! Jobs that a server finishes without the panel. See [`sokmo_engine::job`].

use std::time::Duration;

use laravel::time::{Dates, Timestamp, ToSpan};
use sokmo_engine::build::{self, BuildWork, Frontend, LogPart};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::job::{self, JOB_AGENT, JobAnswer, JobLimits, JobProblem, JobRequest, JobWork, Upload};
use sokmo_engine::known::Unread;
use sokmo_engine::php::PhpVersion;
use sokmo_engine::php::extensions::ExtensionChoice;
use sokmo_engine::php::settings::PhpSettings;
use sokmo_engine::restore::Download;
use sokmo_engine::{RemoteCommand, RunnerError, ValidationError};

use super::{commands, remote::Connection};
use crate::models::{BuildCommands, Site, SiteBuild};

/// Someone watches, so [`watch`] looks often, up to the minute's check, which starts it again.
const LOOKS: usize = 28;
const PAUSE: Duration = Duration::from_secs(2);

/// How long a server may say that it does not know a job that was just sent.
pub const ARRIVAL_MINUTES: i64 = 3;

/// How often [`stop_sent`] asks.
const STOPS: usize = 3;

/// What is left to do after a look at a job on a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// It goes on.
    Ask,
    /// The server did not answer.
    Silent,
    /// Other work goes first. That starts it when it ends, and the minute's check does too.
    Later,
    Over,
}

/// Looks until the job is over, or has to wait for other work. Two silent answers in a row end it too: every one
/// costs seconds, in which the worker could do something for another server.
pub async fn watch<F: Future<Output = laravel::Result<Next>>>(mut look: impl FnMut() -> F) -> laravel::Result<()> {
    let mut last = look().await?;
    for _ in 1..LOOKS {
        if matches!(last, Next::Over | Next::Later) {
            break;
        }
        tokio::time::sleep(PAUSE).await;
        let next = look().await?;
        if (last, next) == (Next::Silent, Next::Silent) {
            break;
        }
        last = next;
    }
    Ok(())
}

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
pub fn restore_database(site: &Site, download: Download, keep_as: Option<&str>, allow_missing: bool) -> JobRequest {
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
            allow_missing,
            database: site.database_identity(),
            download,
            keep_as: keep_as.map(str::to_owned),
        },
        limits,
    }
}

/// A new job that gives a copy the name of the site's database, and that one another name.
pub fn switch_database(site: &Site, copy: &str, keep_as: &str, allow_missing: bool) -> JobRequest {
    JobRequest {
        id: laravel::str::uuid7().to_string(),
        work: JobWork::SwitchDatabase {
            allow_missing,
            database: site.database_identity(),
            copy: copy.to_owned(),
            keep_as: keep_as.to_owned(),
        },
        limits: JobLimits::DATABASE,
    }
}

/// A new job that removes a copy of the site's database. `made_by` is the job that made it, for a server that can
/// compare it.
pub fn remove_copy(site: &Site, copy: &str, made_by: Option<String>) -> JobRequest {
    JobRequest {
        id: laravel::str::uuid7().to_string(),
        work: JobWork::RemoveCopy {
            database: site.database_identity(),
            copy: copy.to_owned(),
            job: made_by,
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

/// The job that gives a site a Redis of its own, or another limit in MiB to the one it has.
pub fn set_redis(id: &str, site: &Site, limit_mb: u32) -> JobRequest {
    JobRequest {
        id: id.to_owned(),
        work: JobWork::SetRedis {
            site: site.id,
            owner: site.public_id.to_string(),
            limit_mb,
        },
        limits: JobLimits::PACKAGES,
    }
}

/// The job that removes the Redis of a site with its data. One that has jobs stays. `only_begun`: it goes on with a
/// removal that was cut off, and leaves any other Redis alone.
pub fn remove_redis(id: &str, site: &Site, only_begun: bool) -> JobRequest {
    JobRequest {
        id: id.to_owned(),
        work: JobWork::RemoveRedis {
            site: site.id,
            owner: site.public_id.to_string(),
            only_begun,
        },
        limits: JobLimits::PACKAGES,
    }
}

/// The job that builds a release of the site from the code at this address, which ends after a few minutes.
/// `used_mib` is the most that one of the last good builds needed. Without a `frontend` the server installs no Node.js.
pub fn build(
    id: &str,
    site: &Site,
    commands: Option<&BuildCommands>,
    code: &str,
    build: &SiteBuild,
    used_mib: Option<u32>,
    frontend: Option<Frontend>,
) -> JobRequest {
    JobRequest {
        id: id.to_owned(),
        work: JobWork::Build(BuildWork {
            site: site.id,
            owner: site.public_id.to_string(),
            code: code.to_owned(),
            sign_in: site.composer_auth.as_deref().cloned(),
            install: commands.and_then(|commands| commands.install.clone()),
            used_mib,
            frontend,
            fresh: build.without_kept,
        }),
        limits: JobLimits {
            memory_mib: build.memory_mib.try_into().unwrap_or(build::MEMORY),
            ..JobLimits::BUILD
        },
    }
}

/// The job that gives the server a version of Composer for its builds, or the newest one.
pub fn set_composer(id: &str, version: Option<&str>, newest: Option<&str>) -> JobRequest {
    JobRequest {
        id: id.to_owned(),
        work: JobWork::SetComposer {
            version: version.map(str::to_owned),
            newest: newest.map(str::to_owned),
        },
        limits: JobLimits::COMPOSER,
    }
}

/// The server answered, but not about this job. It can still know another one.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct UnreadableJob {
    message: String,
    /// The server has a record of the job, and nobody can read it. Any other answer can be another one soon.
    pub damaged: bool,
    newer: bool,
}

/// Whether the server says for certain that nothing works on this job any more.
pub async fn stopped(connection: &Connection, id: &str) -> laravel::Result<bool> {
    let answer = commands::capture_data(&*connection.runner, &job::unit(id)?).await?;
    Ok(answer.succeeded && matches!(answer.last_line().trim(), "inactive" | "failed"))
}

/// Whether this error of [`status`] is the last word about a job: it ended, and nobody can read how.
pub async fn lost(connection: &Connection, id: &str, error: &laravel::Error) -> bool {
    error.downcast_ref().is_some_and(|job: &UnreadableJob| job.damaged)
        && stopped(connection, id).await.unwrap_or(false)
}

/// Whether the server said something about a job that this version does not know, because its agent is newer, or was
/// not asked for that reason. It is no refusal, no end and no success: only an updated panel can tell.
pub fn newer(error: &laravel::Error) -> bool {
    error.downcast_ref().is_some_and(|job: &UnreadableJob| job.newer)
        || matches!(error.downcast_ref(), Some(RunnerError::Refused(_)))
}

/// What a person reads about that, wherever it is.
pub fn newer_note(server: &str) -> String {
    format!("The agent on {server} is newer than this Sokmo. Update Sokmo to go on.")
}

/// Whether a job is surely not on the server after this error of [`start`]. After a lost connection it may still
/// be on its way there, and the server says that it does not know it.
pub fn said_no(error: &laravel::Error) -> bool {
    (error.is::<UnreadableJob>() && !newer(error)) || error.is::<JobProblem>() || error.is::<ValidationError>()
}

pub async fn start(connection: &Connection, request: &JobRequest) -> laravel::Result<JobAnswer> {
    send(connection, job::start(request)?).await
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct LostAnswer(String);

/// Only a broken connection or a time limit calls for repeating a start during site setup.
pub fn lost_answer(error: &laravel::Error) -> bool {
    error.is::<LostAnswer>()
        || matches!(
            error.downcast_ref(),
            Some(RunnerError::Timeout(_) | RunnerError::Wait(_) | RunnerError::Lost)
        )
}

#[derive(Debug)]
pub enum Start {
    /// The regular check reads the progress or the result.
    Known,
    /// The agent checks the request before writing its first record.
    Arriving,
    Silent,
    Busy,
    /// The start itself answered unknown.
    Unknown,
    Refused(laravel::Error),
}

/// The caller saved the ID before sending. Only the regular check decides when it is too late to arrive.
pub async fn start_and_check(connection: &Connection, request: &JobRequest) -> Start {
    let error = match start(connection, request).await {
        Ok(JobAnswer::Job(_)) => return Start::Known,
        Ok(JobAnswer::Busy { .. }) => return Start::Busy,
        Ok(JobAnswer::Unknown) => return Start::Unknown,
        Err(error) => error,
    };
    tracing::warn!(job = %request.id, %error, "the server did not confirm the job");
    let answer = if request.work.kind().builds() {
        build_status(connection, &request.id).await
    } else {
        status(connection, &request.id).await
    };
    match answer {
        Ok(JobAnswer::Job(_)) => Start::Known,
        Ok(JobAnswer::Unknown) if said_no(&error) => Start::Refused(error),
        Ok(JobAnswer::Unknown | JobAnswer::Busy { .. }) => Start::Arriving,
        Err(_) => Start::Silent,
    }
}

pub async fn status(connection: &Connection, id: &str) -> laravel::Result<JobAnswer> {
    send(connection, job::status(id)?).await
}

pub async fn stop(connection: &Connection, id: &str) -> laravel::Result<JobAnswer> {
    send(connection, job::stop(id)?).await
}

/// Builds and changes of Composer have commands of their own on the server.
pub async fn build_status(connection: &Connection, id: &str) -> laravel::Result<JobAnswer> {
    send(connection, build::status(id)?).await
}

/// What a build printed, from a position on.
pub async fn build_log(connection: &Connection, id: &str, from: u64) -> laravel::Result<LogPart> {
    let command = build::log(id, from)?;
    let result = commands::capture_data(&*connection.runner, &command).await?;
    let part = result
        .succeeded
        .then(|| LogPart::parse(&result.lines.join("\n")))
        .flatten();
    part.ok_or_else(|| laravel::Error::msg(format!("{} gave no output Sokmo can read.", command.display)))
}

/// Removes the packed release of a build that no deploy takes.
pub async fn discard_build(connection: &Connection, id: &str) -> laravel::Result<()> {
    commands::require(connection, &build::discard(id)?).await?;
    Ok(())
}

/// Like [`stop_sent`], for a build.
pub async fn stop_build_sent(connection: &Connection, id: &str, sent: Timestamp) -> laravel::Result<JobAnswer> {
    stop_with(connection, build::stop(id)?, sent).await
}

/// Stops a job that was sent at this time. A server that does not know a new one can still get it, so
/// that is no answer yet. It is an error when it stays so.
pub async fn stop_sent(connection: &Connection, id: &str, sent: Timestamp) -> laravel::Result<JobAnswer> {
    stop_with(connection, job::stop(id)?, sent).await
}

async fn stop_with(connection: &Connection, command: RemoteCommand, sent: Timestamp) -> laravel::Result<JobAnswer> {
    for asked in 1..=STOPS {
        let answer = send(connection, command.clone()).await?;
        let arriving = sent > laravel::now().minus(ARRIVAL_MINUTES.minutes()).timestamp();
        if !matches!(answer, JobAnswer::Unknown) || !arriving {
            return Ok(answer);
        }
        if asked < STOPS {
            tokio::time::sleep(PAUSE).await;
        }
    }
    Err(laravel::Error::msg("The job is still on its way to the server."))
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
        let error = format!("{} failed ({}): {}", command.display, result.exit, result.last_line());
        if result.disconnected || result.timed_out {
            return Err(LostAnswer(error).into());
        }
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
        // The cause follows below it.
        let damaged = result.lines.iter().any(|line| line.contains("Damaged job status"));
        return Err(UnreadableJob {
            message: error,
            damaged,
            newer: false,
        }
        .into());
    }
    JobAnswer::parse(&result.lines.join("\n")).map_err(|unread| {
        let newer = unread == Unread::Newer;
        UnreadableJob {
            message: if newer {
                newer_note("this server")
            } else {
                format!("{} gave an answer Sokmo cannot read.", command.display)
            },
            damaged: false,
            newer,
        }
        .into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::agent;
    use sokmo_engine::{FakeResponse, FakeRunner};

    #[tokio::test]
    async fn a_start_that_times_out_is_no_refusal() {
        let request = install_php(PhpVersion::V8_4);
        for (exit, refused) in [(1, true), (255, false), (124, false)] {
            let runner = FakeRunner::new();
            runner.on_key("job.start", FakeResponse::exit(exit));
            let error = start(&agent(&runner), &request).await.unwrap_err();
            assert_eq!(said_no(&error), refused, "{error}");
        }
    }

    /// The time limit of the panel itself ends the connection while the server may go on.
    #[test]
    fn a_command_that_the_panel_stopped_can_still_arrive() {
        use std::time::Duration;

        for error in [
            RunnerError::Timeout(Duration::from_secs(90)),
            RunnerError::Wait(std::io::Error::other("no status")),
            RunnerError::Lost,
        ] {
            assert!(lost_answer(&error.into()));
        }
        assert!(!lost_answer(&RunnerError::Refused("Not now.".into()).into()));
    }

    #[tokio::test]
    async fn an_unknown_job_preserves_the_refusal_but_waits_for_a_newer_agent() {
        let request = install_php(PhpVersion::V8_4);
        let check = async |start| {
            let runner = FakeRunner::new();
            runner.on_key("job.start", start);
            runner.on_key("job.status", FakeResponse::ok().stdout(r#"{"answer":"unknown"}"#));
            start_and_check(&agent(&runner), &request).await
        };
        let Start::Refused(error) = check(FakeResponse::exit(1).stderr("Disk is read-only")).await else {
            panic!("the agent refused the start");
        };
        assert!(error.to_string().contains("Disk is read-only"));
        let newer = FakeResponse::ok().stdout(r#"{"answer":"queued"}"#);
        assert!(matches!(check(newer).await, Start::Arriving));
        assert!(matches!(
            check(FakeResponse::ok().stdout("cut off")).await,
            Start::Refused(_)
        ));
    }

    #[tokio::test]
    async fn an_unknown_job_after_a_lost_start_keeps_its_id_on_either_lane() {
        let php = install_php(PhpVersion::V8_4);
        let composer = set_composer(&laravel::str::uuid7().to_string(), None, None);
        for (request, lane) in [(php, "job"), (composer, "build")] {
            for exit in [124, 255] {
                let runner = FakeRunner::new();
                runner.on_key(&format!("{lane}.start"), FakeResponse::exit(exit));
                runner.on_key(
                    &format!("{lane}.status"),
                    FakeResponse::ok().stdout(r#"{"answer":"unknown"}"#),
                );
                assert!(matches!(
                    start_and_check(&agent(&runner), &request).await,
                    Start::Arriving
                ));
                let history = runner.history();
                assert_eq!(history.len(), 2);
                assert!(history[1].script.contains(&request.id));
            }
        }
    }

    #[tokio::test]
    async fn a_lost_start_can_be_followed_by_progress_a_result_or_silence() {
        let request = install_php(PhpVersion::V8_4);
        let after = async |answer| {
            let runner = FakeRunner::new();
            runner.on_key("job.start", FakeResponse::exit(255));
            runner.on_key("job.status", answer);
            start_and_check(&agent(&runner), &request).await
        };
        for state in ["running", "succeeded"] {
            let answer = serde_json::json!({
                "answer": "job", "id": request.id, "kind": "install_php", "state": state, "step": "installing",
                "started_at": 1, "updated_at": 9, "finished_at": (state == "succeeded").then_some(9),
                "bytes": 0, "problem": null
            });
            assert!(matches!(
                after(FakeResponse::ok().stdout(answer.to_string())).await,
                Start::Known
            ));
        }
        assert!(matches!(after(FakeResponse::exit(255)).await, Start::Silent));
        assert!(matches!(
            after(FakeResponse::ok().stdout("cut off")).await,
            Start::Silent
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn only_two_silent_answers_in_a_row_end_the_looking() {
        use Next::{Ask, Over, Silent};

        for (answers, looks) in [
            (vec![Ask, Silent, Ask, Silent, Silent, Ask], 5),
            (vec![Silent, Over, Ask], 2),
            (vec![Over, Ask], 1),
            (vec![Ask; 40], LOOKS),
        ] {
            let mut left = answers.iter();
            let look = || std::future::ready(Ok(*left.next().unwrap()));
            watch(look).await.unwrap();
            assert_eq!(answers.len() - left.len(), looks);
        }
    }
}
