//! MySQL beside, or in place of, the PostgreSQL of a server: installing it, and what each program uses.
//! Like a PHP version, it is a job of the server's agent, so it goes on without the panel. See
//! `docs/decisions/0030-lost-database-connections.md` for what is saved when.

use laravel::db::{self, Json};
use laravel::model::{create, row, update};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::json;
use sokmo_engine::database::{DatabaseKind, DatabaseProgram};
use sokmo_engine::database_programs::{self, DATABASE_PROGRAMS_AGENT};
use sokmo_engine::job::{JobAnswer, JobProblem, JobState, JobStatus, JobStep};
use sokmo_engine::known::Known;
use sokmo_engine::php::iso;
use sokmo_engine::php::room::database_fits;

use super::php_versions::{self, News, agent_refusal, today};
use super::{agent_updates, backups, php_leftovers, restores};
use crate::jobs::InstallDatabase;
use crate::models::{
    ActorType, AuditLog, ConnectToken, LineTone, PhpLine, ProgramState, Server, ServerDatabase, ServerDatabaseReport,
    ServerMetric, User,
};
use crate::services::remote::{Connection, Remote};
use crate::services::{commands, jobs};
use crate::support::writes::won;

const ACTION: &str = "server.database_install";
/// Which programs a person can add. The server's own setup brings PostgreSQL.
const OFFERED: DatabaseKind = DatabaseKind::Mysql;
const MIB: u64 = 1024 * 1024;

/// What a person can add to a server.
#[derive(Serialize)]
pub struct Offer {
    kind: DatabaseKind,
    suggested: &'static str,
    versions: Vec<Choice>,
    /// Why it cannot be added to this server.
    refusal: Option<String>,
}

#[derive(Serialize)]
struct Choice {
    version: &'static str,
    /// The day of its last fixes, such as `2034-04-30`.
    until: String,
}

impl Offer {
    pub fn kind(&self) -> DatabaseKind {
        self.kind
    }

    /// Nothing when the server has a second program, or is getting it. After a try that failed it is
    /// offered again.
    pub async fn of(server: &Server, added: Option<&ServerDatabase>) -> laravel::Result<Option<Self>> {
        if added.is_some_and(|added| added.state != ProgramState::Failed) {
            return Ok(None);
        }
        let choice = |version| {
            let until = iso(OFFERED.until(version)?);
            Some(Choice { version, until })
        };
        Ok(Some(Self {
            kind: OFFERED,
            suggested: OFFERED.suggested(),
            versions: OFFERED.offered(today()).filter_map(choice).collect(),
            refusal: refusal(server, OFFERED).await?,
        }))
    }
}

/// Why this server cannot get the program, apart from work that is running there now.
async fn refusal(server: &Server, kind: DatabaseKind) -> laravel::Result<Option<String>> {
    let name = kind.name();
    if let Some(reason) = agent_refusal(server, &format!("{name} needs"), DATABASE_PROGRAMS_AGENT) {
        return Ok(Some(reason));
    }
    // Only the first report of a server names its processor.
    let token = ConnectToken::for_server(server.id).await?;
    let report = token.as_ref().and_then(|token| token.report.as_ref());
    if kind == DatabaseKind::Mysql && report.is_some_and(|report| report["facts"]["x86_64"] == false) {
        return Ok(Some(JobProblem::NoPackagesForProcessor.message().to_owned()));
    }
    let Some(memory) = memory(server.id).await? else {
        // The server itself looks once more.
        return Ok(None);
    };
    let postgres = !server.programs_with(None).is_empty();
    let fits = database_fits(memory, kind, postgres, server.role.can_create_site());
    Ok((!fits).then(|| {
        let (beside, least) = if postgres { (" beside PostgreSQL", 2) } else { ("", 1) };
        format!(
            "{name}{beside} needs a server with {least} GB of memory, and {} has less.",
            server.name
        )
    }))
}

/// The memory of a server in MiB, from its newest reading.
async fn memory(server_id: u64) -> laravel::Result<Option<u64>> {
    let total: Option<Option<i64>> = ServerMetric::query()
        .filter(ServerMetric::server_id.eq(server_id) & ServerMetric::mem_total_bytes.is_not_null())
        .order_by(ServerMetric::captured_at.desc())
        .value(ServerMetric::mem_total_bytes)
        .await?;
    Ok(total
        .flatten()
        .and_then(|bytes| u64::try_from(bytes).ok())
        .map(|bytes| bytes / MIB))
}

/// Whether a program is being installed on the server, which runs one job at a time.
pub async fn installing(server_id: u64) -> laravel::Result<bool> {
    ServerDatabase::query()
        .filter(ServerDatabase::server_id.eq(server_id) & ServerDatabase::state.eq(ProgramState::Installing))
        .exists()
        .await
}

/// Queues an installation. A second press, and a try after one that failed, use the same row.
pub async fn install(user: &User, server: &Server, kind: &str, version: &str) -> laravel::Result<()> {
    let queued = db::transaction(async |_| {
        let server = Server::query()
            .filter(Server::id.eq(server.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let Some(kind) = DatabaseKind::from_key(kind).filter(|kind| *kind == OFFERED) else {
            invalid!(kind => format!("Sokmo can add {} to a server.", OFFERED.name()));
        };
        let name = kind.name();
        if !kind.offered(today()).any(|offered| offered == version) {
            let versions: Vec<_> = kind.offered(today()).collect();
            invalid!(version => format!("Choose {name} {}.", versions.join(" or ")));
        }
        let added = ServerDatabase::on(server.id).await?;
        match &added {
            Some(added) if added.installing() => return Ok(None),
            Some(added) if added.state == ProgramState::Ready && added.program() == kind => {
                invalid!(kind => format!("{} has {name} {} already.", server.name, added.version));
            }
            Some(added) if added.state == ProgramState::Ready => {
                invalid!(kind => JobProblem::OtherDatabaseProgram.message());
            }
            _ => {}
        }
        if let Some(reason) = refusal(&server, kind).await? {
            invalid!(kind => reason);
        }
        if let Some(reason) = php_versions::away(&server) {
            invalid!(kind => reason);
        }
        if let Some(reason) = at_work(&server).await? {
            invalid!(kind => reason);
        }
        let log = Json(vec![step(format!("{} asked for {name} {version}", user.name))]);
        let id = match added {
            Some(mut added) => {
                update!(added {
                    kind: kind.key(),
                    version,
                    state: ProgramState::Installing,
                    error: None::<String>,
                    actor: &user.name,
                    job_id: None::<Uuid>,
                    log,
                    output_seen: None::<i32>,
                    sent_at: None::<Timestamp>,
                    finished_at: None::<Timestamp>,
                })
                .await?;
                added.id
            }
            None => {
                let added = create!(ServerDatabase {
                    server_id: server.id,
                    kind: kind.key(),
                    version,
                    state: ProgramState::Installing,
                    actor: &user.name,
                    log,
                })
                .await?;
                added.id
            }
        };
        let meta = json!({ "program": name, "version": version });
        AuditLog::for_team(user, server.team_id, ACTION, &server.name, "started", Some(meta)).await?;
        Ok(Some(id))
    })
    .await?;
    if let Some(id) = queued {
        dispatch(id).await;
    }
    Ok(())
}

/// What has to end first on the server.
async fn at_work(server: &Server) -> laravel::Result<Option<String>> {
    let what = if backups::busy(server.id).await? || restores::busy_for_a_person(server.id, None).await? {
        "is busy with a backup"
    } else if php_versions::removing(server.id).await? {
        "is removing a PHP version"
    } else if php_leftovers::changing_on(server.id).await? {
        "is changing the PHP of a site"
    } else {
        return Ok(None);
    };
    Ok(Some(format!("{} {what}. Try again when it is done.", server.name)))
}

/// The minute's check sends it too, so a queue that is down only delays it.
async fn dispatch(server_database_id: u64) {
    if let Err(error) = (InstallDatabase { server_database_id }).dispatch().await {
        tracing::warn!(server_database_id, %error, "could not queue the installation of a database program");
    }
}

/// Every minute: goes on with the installations that a worker left.
pub async fn move_along() -> laravel::Result<()> {
    let open = ServerDatabase::query()
        .filter(ServerDatabase::state.eq(ProgramState::Installing))
        .pluck(ServerDatabase::id)
        .await?;
    for server_database_id in open {
        (InstallDatabase { server_database_id }).dispatch().await?;
    }
    Ok(())
}

/// Sends the installation to the server, or asks how it is going. Returns whether to ask again soon.
pub async fn advance(remote: &dyn Remote, id: u64) -> laravel::Result<bool> {
    // The row goes with its server.
    let Some(added) = ServerDatabase::query().find(id).await? else {
        return Ok(false);
    };
    if !added.installing() {
        return Ok(false);
    }
    let server = Server::find_or_fail(added.server_id).await?;
    if added.job_id.is_some() {
        return Box::pin(follow(remote, added, &server)).await;
    }
    match Box::pin(send(remote, &added, server)).await {
        Ok(()) => Ok(true),
        Err(reason) => over(&added, Some(reason)).await,
    }
}

/// An error is the reason a person reads. Nothing was changed then.
async fn send(remote: &dyn Remote, added: &ServerDatabase, mut server: Server) -> Result<(), String> {
    let id = added.id;
    let kind = added.program();
    let unexpected = |error: laravel::Error| {
        tracing::error!(server_database_id = id, %error, "could not start the installation of a database program");
        "The panel could not start the installation. Try again.".to_owned()
    };
    let connection = remote.connect(&server).await.map_err(|error| {
        tracing::warn!(server_database_id = id, %error, "could not connect to install a database program");
        format!("Could not connect to {}. Check the server and try again.", server.name)
    })?;
    let has = Box::pin(agent_updates::keep_current_now(
        &connection,
        &mut server,
        DATABASE_PROGRAMS_AGENT,
    ))
    .await
    .map_err(unexpected)?;
    if has.is_none_or(|has| has < DATABASE_PROGRAMS_AGENT) {
        let reason = agent_refusal(&server, &format!("{} needs", kind.name()), DATABASE_PROGRAMS_AGENT);
        return Err(reason.unwrap_or_else(|| format!("{} did not say which agent it has. Try again.", server.name)));
    }
    // Saved before it is sent: after a lost connection, the ID is how the panel finds the job.
    let job: Uuid = laravel::str::uuid7();
    let waiting = ServerDatabase::query().filter(
        ServerDatabase::id.eq(id)
            & ServerDatabase::state.eq(ProgramState::Installing)
            & ServerDatabase::job_id.is_null(),
    );
    let saved = update!(waiting {
        job_id: Some(job),
        sent_at: Some(laravel::now().timestamp()),
    })
    .await
    .map_err(unexpected)?;
    if !won(
        saved,
        ServerDatabase::query().filter(ServerDatabase::id.eq(id) & ServerDatabase::job_id.eq(job)),
    )
    .await
    .map_err(unexpected)?
    {
        return Ok(());
    }
    let job = job.to_string();
    match jobs::start(&connection, &jobs::install_database(&job, kind, &added.version)).await {
        Ok(JobAnswer::Job(_)) => Ok(()),
        Ok(JobAnswer::Busy { .. }) => Err(format!(
            "{} is busy with another job. Nothing was changed. Try again when it is done.",
            server.name
        )),
        Ok(JobAnswer::Unknown) => Err(format!("{} did not accept the job. Nothing was changed.", server.name)),
        // The connection can break after the server took the job. Following it tells.
        Err(error) => {
            tracing::warn!(server_database_id = id, %error, "the server did not confirm an installation");
            match jobs::status(&connection, &job).await {
                Ok(JobAnswer::Unknown) => Err(error.to_string()),
                _ => Ok(()),
            }
        }
    }
}

async fn follow(remote: &dyn Remote, added: ServerDatabase, server: &Server) -> laravel::Result<bool> {
    let Some(job) = added.job_id else {
        return Ok(false);
    };
    let sent = added.sent_at.unwrap_or(added.updated_at);
    let (connection, news) = Box::pin(php_versions::ask(remote, server, job, sent)).await;
    let status = match news {
        News::Job(status) => status,
        News::NotYet => return Ok(true),
        News::NeverStarted(reason) => return over(&added, Some(reason)).await,
        News::Lost => {
            let reason = format!(
                "Sokmo could not reach {} for two hours, so it does not know how this ended. Try again: what is \
                 there already stays.",
                server.name
            );
            return over(&added, Some(reason)).await;
        }
        News::Silent(note) => {
            if added.error.as_ref() != Some(&note) {
                update!(running(&added) { error: Some(note) }).await?;
            }
            return Ok(true);
        }
    };
    let mut log = added.log.0.clone();
    let words = words(status.step, &added)
        .filter(|words| status.finished_at.is_none() && !log.iter().any(|line| line.text == *words))
        .map(step);
    // apt speaks only in the first step, and its last words can come together with the next one.
    let first = status.step == JobStep::Installing;
    log.extend(words.clone().filter(|_| first));
    let seen = added.output_seen.and_then(|seen| seen.try_into().ok()).unwrap_or(0);
    let seen = php_versions::hear(&mut log, &status, seen);
    log.extend(words.filter(|_| !first));
    if log != added.log.0 || added.error.is_some() {
        update!(running(&added) {
            log: Json(log),
            output_seen: i32::try_from(seen).ok(),
            error: None::<String>,
        })
        .await?;
    }
    let reason = match status.state {
        JobState::Running => return Ok(true),
        JobState::Unknown if status.finished_at.is_none() => return Ok(true),
        JobState::Succeeded => None,
        JobState::Stopped => Some("It was stopped on the server. Try again: what is there already stays.".into()),
        JobState::Failed | JobState::Unknown => Some(explain(&status, added.program())),
    };
    // First the numbers, so the page that says "ready" has them. It is ready without them too.
    if reason.is_none()
        && let Some(connection) = &connection
        && let Err(error) = Box::pin(read(connection, server.id)).await
    {
        tracing::warn!(server_id = server.id, %error, "could not read the database programs after an installation");
    }
    over(&added, reason).await
}

/// The same try, while it runs. A new one after it has another job.
fn running(added: &ServerDatabase) -> db::Builder<ServerDatabase> {
    ServerDatabase::query().filter(
        ServerDatabase::id.eq(added.id)
            & ServerDatabase::state.eq(ProgramState::Installing)
            & ServerDatabase::job_id.eq(added.job_id),
    )
}

fn step(text: impl Into<String>) -> PhpLine {
    PhpLine::new(LineTone::Step, text)
}

fn words(step: JobStep, added: &ServerDatabase) -> Option<String> {
    let name = added.program().name();
    match step {
        JobStep::Installing => Some(format!("Installing {name} {} from its own packages", added.version)),
        JobStep::Checking => Some(format!("Checking that {name} answers, and only on this server")),
        _ => None,
    }
}

/// The agent's messages for packages speak of PHP.
fn explain(job: &JobStatus, kind: DatabaseKind) -> String {
    let name = kind.name();
    match job.problem {
        Some(JobProblem::WrongKey) => {
            format!("The signing key for the {name} packages is not the expected one. Nothing was changed.")
        }
        Some(JobProblem::PackageSource) => format!(
            "The server could not read the package source of {name}. Check its internet connection, and that no other \
             source for {name} is set up."
        ),
        Some(JobProblem::Interrupted) => {
            "It was cut off, for example by a server restart. Try again: Sokmo goes on from there.".into()
        }
        _ => php_versions::explain(job),
    }
}

/// Saves how it ended, once, and only for the try that `added` is. Returns that nothing is left to ask.
async fn over(added: &ServerDatabase, reason: Option<String>) -> laravel::Result<bool> {
    let (id, job) = (added.id, added.job_id);
    db::transaction(async |_| {
        let Some(mut added) = ServerDatabase::query().lock_for_update().find(id).await? else {
            return Ok(());
        };
        // Another worker may have saved it, or somebody tries again.
        if !added.installing() || (job.is_some() && added.job_id != job) {
            return Ok(());
        }
        let server = Server::find_or_fail(added.server_id).await?;
        let (name, version) = (added.program().name(), added.version.clone());
        let mut log = added.log.0.clone();
        let mut meta = json!({ "program": name, "version": version });
        let (state, result) = match &reason {
            None => {
                let words = format!("{name} {version} is ready on {}", server.name);
                log.push(PhpLine::new(LineTone::Good, words));
                (ProgramState::Ready, "succeeded")
            }
            Some(reason) => {
                log.push(PhpLine::new(LineTone::Bad, reason.as_str()));
                meta["reason"] = reason.as_str().into();
                (ProgramState::Failed, "failed")
            }
        };
        update!(added {
            state,
            error: reason,
            log: Json(log),
            finished_at: Some(laravel::now().timestamp()),
        })
        .await?;
        create!(AuditLog {
            team_id: server.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: ACTION,
            target: &server.name,
            result,
            meta: Some(meta),
        })
        .await?;
        Ok(())
    })
    .await?;
    Ok(false)
}

/// Asks the server what its programs use, with the other care of a server. An older agent is not asked.
pub async fn refresh(connection: &Connection, server: &Server) -> laravel::Result<()> {
    if !server.on_agent() || server.agent_version.is_none() {
        return Ok(());
    }
    if agent_refusal(server, "This needs", DATABASE_PROGRAMS_AGENT).is_some() {
        return Ok(());
    }
    read(connection, server.id).await
}

async fn read(connection: &Connection, server_id: u64) -> laravel::Result<()> {
    let answer = commands::capture_data(&*connection.runner, &database_programs::status()).await?;
    let programs = database_programs::parse_status(&answer.lines.join("\n"))
        .filter(|_| answer.succeeded)
        .ok_or_else(|| laravel::Error::msg("The server did not say which database programs it has."))?;
    ServerDatabaseReport::upsert(
        [row!(ServerDatabaseReport {
            server_id,
            programs: Json(programs),
            answered_at: laravel::now().timestamp(),
        })],
        [ServerDatabaseReport::server_id],
        (ServerDatabaseReport::programs, ServerDatabaseReport::answered_at),
    )
    .await?;
    Ok(())
}

/// What the server said last, and when. Nothing before its first answer.
pub async fn report(server_id: u64) -> laravel::Result<Option<(Known<DatabaseProgram>, Timestamp)>> {
    let last = ServerDatabaseReport::first_where(ServerDatabaseReport::server_id.eq(server_id)).await?;
    Ok(last.map(|last| (last.programs.0, last.answered_at)))
}
