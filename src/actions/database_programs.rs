//! MySQL or MariaDB beside, or in place of, the PostgreSQL of a server: installing it, and what each program uses.
//! Like a PHP version, it is a job of the server's agent, so it goes on without the panel. See
//! `docs/decisions/0030-lost-database-connections.md` for what is saved when.
//!
//! A new site can ask for a program that its server does not have yet. Nothing but the rows says that it
//! waits: its setup is pending, and the program is being installed. So a panel that stops forgets nothing.

use std::collections::{BTreeMap, HashMap};

use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::prelude::{Dates, ToSpan};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::json;
use sokmo_engine::database::{DatabaseKind, DatabaseProgram};
use sokmo_engine::database_programs::{self, DATABASE_PROGRAMS_AGENT};
use sokmo_engine::job::{JobAnswer, JobProblem, JobState, JobStatus, JobStep};
use sokmo_engine::mysql::agent_for;
use sokmo_engine::php::iso;
use sokmo_engine::php::room::database_fits;

use super::php_versions::{self, News, agent_refusal, today};
use super::{agent_updates, backups, php_leftovers, restores};
use crate::jobs::{InstallDatabase, SetUpSite};
use crate::models::{
    ActorType, AuditLog, ConnectToken, LineTone, PairState, PhpLine, ProgramState, Server, ServerDatabase,
    ServerDatabaseReport, ServerMetric, ServerPair, ServerProgram, ServerStatus, SetupStatus, Site, User, second,
};
use crate::services::commands;
use crate::services::jobs::{self, Next};
use crate::services::remote::{Connection, Remote};
use crate::support::writes::won;

const ACTION: &str = "server.database_install";
/// Which programs a person can add, the suggested one first. A server has at most one of them, and its own
/// setup brings PostgreSQL.
pub const OFFERED: [DatabaseKind; 2] = [DatabaseKind::Mysql, DatabaseKind::Mariadb];
const MIB: u64 = 1024 * 1024;

/// How long an installation that a new site waits for stands in line behind another job of the server.
const WAIT_MINUTES: i64 = 30;

/// What a person can add to a server.
#[derive(Serialize)]
pub struct Offer {
    #[serde(flatten)]
    program: NewProgram,
    /// Why it cannot be added to this server.
    refusal: Option<String>,
}

/// A program that Sokmo can add, with its versions.
#[derive(Serialize)]
pub struct NewProgram {
    kind: DatabaseKind,
    suggested: &'static str,
    versions: Vec<Choice>,
}

impl NewProgram {
    pub fn all() -> Vec<Self> {
        OFFERED.into_iter().map(Self::of).collect()
    }

    fn of(kind: DatabaseKind) -> Self {
        let choice = |version| {
            let until = iso(kind.until(version)?);
            Some(Choice { version, until })
        };
        Self {
            kind,
            suggested: kind.suggested(),
            versions: kind.offered(today()).filter_map(choice).collect(),
        }
    }
}

#[derive(Serialize)]
struct Choice {
    version: &'static str,
    /// The day of its last fixes, such as `2034-04-30`.
    until: String,
}

impl Offer {
    pub fn kind(&self) -> DatabaseKind {
        self.program.kind
    }

    /// Whether the server can get it.
    pub fn possible(&self) -> bool {
        self.refusal.is_none()
    }

    /// Nothing when the server has a second program, or is getting it. After a try that failed all are
    /// offered again.
    pub async fn all(server: &Server, added: Option<&ServerDatabase>) -> laravel::Result<Vec<Self>> {
        if added.is_some_and(|added| added.state != ProgramState::Failed) {
            return Ok(Vec::new());
        }
        let token = ConnectToken::for_server(server.id).await?;
        let memory = memory(server.id).await?;
        let bound = Bound::of(&[server.id]).await?.remove(&server.id);
        let offer = |mut program: NewProgram| {
            let bound = bound.as_ref();
            let other = bound.filter(|bound| bound.kind != program.kind);
            let same = bound.and_then(|bound| program.versions.iter().position(|one| one.version == bound.version));
            if let Some(at) = same {
                program.versions = vec![program.versions.swap_remove(at)];
                program.suggested = program.versions[0].version;
            }
            Self {
                refusal: other
                    .map(|bound| bound.reason(server))
                    .or_else(|| refuses(server, program.kind, token.as_ref(), memory)),
                program,
            }
        };
        Ok(NewProgram::all().into_iter().map(offer).collect())
    }
}

/// The one program and version that a server can get for now.
#[derive(Serialize)]
pub struct Bound {
    kind: DatabaseKind,
    version: String,
    #[serde(skip)]
    by: BoundBy,
}

#[derive(Clone, Copy)]
enum BoundBy {
    /// A pair of servers waits for it.
    Pair,
    /// Its installation ended halfway.
    Unfinished,
    /// It can be there already.
    Unclear,
}

impl Bound {
    /// By the ID of the server.
    async fn of(servers: &[u64]) -> laravel::Result<HashMap<u64, Self>> {
        let pairs = ServerPair::query()
            .filter(ServerPair::database_server_id.is_in(servers) & ServerPair::state.is_in(PairState::OPEN))
            .filter(ServerPair::database_kind.is_in(OFFERED.map(DatabaseKind::key)))
            .get()
            .await?;
        let failed = ServerDatabase::query()
            .filter(ServerDatabase::server_id.is_in(servers) & ServerDatabase::state.eq(ProgramState::Failed))
            .get()
            .await?;
        let pairs = pairs.into_iter().map(|pair| {
            let bound = Self {
                kind: pair.program(),
                version: pair.database_version,
                by: BoundBy::Pair,
            };
            (pair.database_server_id, bound)
        });
        let reports = ServerDatabaseReport::query()
            .filter(ServerDatabaseReport::server_id.is_in(servers) & ServerDatabaseReport::unfinished.is_not_null())
            .get()
            .await?;
        let unfinished = reports.into_iter().filter_map(|report| {
            let Json(half) = report.unfinished?;
            let bound = Self {
                kind: half.kind,
                version: half.version,
                by: BoundBy::Unfinished,
            };
            Some((report.server_id, bound))
        });
        // What is on the server, or can be, counts more than what waits, so it comes last.
        let unclear = failed.into_iter().filter(ServerDatabase::unclear).map(|added| {
            let bound = Self {
                kind: added.program(),
                version: added.version,
                by: BoundBy::Unclear,
            };
            (added.server_id, bound)
        });
        Ok(pairs.chain(unfinished).chain(unclear).collect())
    }

    fn reason(&self, server: &Server) -> String {
        let (program, name) = (format!("{} {}", self.kind.name(), self.version), &server.name);
        match self.by {
            BoundBy::Pair => {
                format!("{name} waits for {program}, for the app server that it is connected with. Choose that one.")
            }
            BoundBy::Unfinished => format!(
                "{program} is only partly installed on {name}, so the server takes no other one. Choose that one, and \
                 Sokmo goes on from there."
            ),
            BoundBy::Unclear => format!(
                "Sokmo does not know yet whether {program} is on {name}. It asks when the server answers again. Until \
                 then only {program} can be tried."
            ),
        }
    }
}

/// Why the agent of this server is too old for the program, wherever that runs.
pub(super) fn too_old(server: &Server, kind: DatabaseKind) -> Option<String> {
    agent_refusal(server, &format!("{} needs", kind.name()), agent_for(kind))
}

/// Why this server cannot get the program, apart from work that is running there now.
async fn refusal(server: &Server, kind: DatabaseKind) -> laravel::Result<Option<String>> {
    let token = ConnectToken::for_server(server.id).await?;
    Ok(refuses(server, kind, token.as_ref(), memory(server.id).await?))
}

fn refuses(server: &Server, kind: DatabaseKind, token: Option<&ConnectToken>, memory: Option<u64>) -> Option<String> {
    let name = kind.name();
    if let Some(reason) = too_old(server, kind) {
        return Some(reason);
    }
    // Only the first report of a server names its processor.
    let report = token.and_then(|token| token.report.as_ref());
    if kind == DatabaseKind::Mysql && report.is_some_and(|report| report["facts"]["x86_64"] == false) {
        return Some(JobProblem::NoPackagesForProcessor.message().to_owned());
    }
    // Without a reading the server itself looks once more.
    let memory = memory?;
    let postgres = !server.programs_with(None).is_empty();
    let fits = database_fits(memory, kind, postgres, server.role.can_create_site());
    (!fits).then(|| {
        let (beside, least) = if postgres { (" beside PostgreSQL", 2) } else { ("", 1) };
        format!(
            "{name}{beside} needs a server with {least} GB of memory, and {} has less.",
            server.name
        )
    })
}

/// Why a new site cannot have one of the offered programs, by the program.
pub type Refusals = BTreeMap<&'static str, String>;

/// Why a site on this server cannot have its database in a program of another one: both agents work on it.
pub fn guest_refusals(server: &Server) -> Refusals {
    let refused = OFFERED.into_iter();
    refused
        .filter_map(|kind| Some((kind.key(), too_old(server, kind)?)))
        .collect()
}

/// The same for the programs of each of these servers, by its ID, with the only one that it can get when
/// there is just one. One that is there, or that can come, is not refused. The newest metric of each has to
/// be loaded.
pub async fn refusals(
    servers: &[Server],
    programs: &HashMap<u64, Vec<ServerProgram>>,
) -> laravel::Result<HashMap<u64, (Refusals, Option<Bound>)>> {
    let tokens = ConnectToken::query()
        .filter(ConnectToken::server_id.is_in(servers.iter().map(|server| server.id)))
        .get()
        .await?;
    let ids: Vec<u64> = servers.iter().map(|server| server.id).collect();
    let mut bound = Bound::of(&ids).await?;
    let there = |server: &Server| programs.get(&server.id).and_then(|programs| second(programs));
    let refusal = |server: &Server, kind: DatabaseKind, bound: Option<&Bound>| {
        match there(server) {
            Some(there) if there == kind => return too_old(server, kind),
            Some(there) => return Some(other_program(there)),
            None => {}
        }
        if let Some(bound) = bound.filter(|bound| bound.kind != kind) {
            return Some(bound.reason(server));
        }
        let token = tokens.iter().find(|token| token.server_id == server.id);
        let total = server.latest_metric.as_ref().and_then(|metric| metric.mem_total_bytes);
        let memory = total
            .and_then(|bytes| u64::try_from(bytes).ok())
            .map(|bytes| bytes / MIB);
        refuses(server, kind, token, memory).or_else(|| php_versions::away(server))
    };
    let mut all = |server: &Server| {
        let bound = bound.remove(&server.id).filter(|_| there(server).is_none());
        let refused = OFFERED.into_iter();
        let refused = refused.filter_map(|kind| Some((kind.key(), refusal(server, kind, bound.as_ref())?)));
        (refused.collect(), bound)
    };
    Ok(servers.iter().map(|server| (server.id, all(server))).collect())
}

/// The version that a server gets when nobody chose one: the only possible one, or the one of the last try.
pub(super) async fn usual_version(server_id: u64, kind: DatabaseKind, last: Option<String>) -> laravel::Result<String> {
    let bound = Bound::of(&[server_id]).await?.remove(&server_id);
    let bound = bound.filter(|bound| bound.kind == kind).map(|bound| bound.version);
    Ok(bound.or(last).unwrap_or_else(|| kind.suggested().to_owned()))
}

/// Why MySQL and MariaDB do not go together.
pub(super) fn other_program(there: DatabaseKind) -> String {
    format!(
        "{} is on this server already. A server has MySQL or MariaDB, not both.",
        there.name()
    )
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
        begin(user, &server, kind, version, &FORM).await
    })
    .await?;
    if let Some(id) = queued {
        dispatch(id).await;
    }
    Ok(())
}

/// The fields of the form that asks, for the reason beside the right one.
pub(super) struct Asked {
    pub kind: &'static str,
    pub version: &'static str,
}

const FORM: Asked = Asked {
    kind: "kind",
    version: "version",
};

/// Saves an installation. Call it with the server locked, and [`dispatch`] what it returns once that is
/// committed. Nothing when the server is getting the program already.
pub(super) async fn begin(
    user: &User,
    server: &Server,
    kind: &str,
    version: &str,
    asked: &Asked,
) -> laravel::Result<Option<u64>> {
    let of_kind = || asked.kind.to_owned();
    let Some(kind) = DatabaseKind::from_key(kind).filter(|kind| OFFERED.contains(kind)) else {
        invalid!(of_kind() => "Sokmo can add MySQL or MariaDB to a server.");
    };
    let name = kind.name();
    if !kind.offered(today()).any(|offered| offered == version) {
        let versions: Vec<_> = kind.offered(today()).collect();
        invalid!(asked.version.to_owned() => format!("Choose {name} {}.", versions.join(" or ")));
    }
    // The care of the server can find the program at this moment, and it locks only this row.
    let added = ServerDatabase::query()
        .filter(ServerDatabase::server_id.eq(server.id))
        .lock_for_update()
        .first()
        .await?;
    match &added {
        Some(added) if added.installing() && added.program() == kind => return Ok(None),
        Some(added) if added.state == ProgramState::Ready && added.program() == kind => {
            invalid!(of_kind() => format!("{} has {name} {} already.", server.name, added.version));
        }
        Some(added) if added.state != ProgramState::Failed => {
            invalid!(of_kind() => other_program(added.program()));
        }
        _ => {}
    }
    if let Some(bound) = Bound::of(&[server.id]).await?.remove(&server.id) {
        if bound.kind != kind {
            invalid!(of_kind() => bound.reason(server));
        }
        if bound.version != version {
            invalid!(asked.version.to_owned() => bound.reason(server));
        }
    }
    if let Some(reason) = refusal(server, kind).await? {
        invalid!(of_kind() => reason);
    }
    if let Some(reason) = php_versions::away(server) {
        invalid!(of_kind() => reason);
    }
    if let Some(reason) = at_work(server).await? {
        invalid!(of_kind() => reason);
    }
    let log = Json(vec![step(format!("{} asked for {name} {version}", user.name))]);
    let id = match added {
        Some(mut added) => {
            // It can still work there, or be done: see `resume`.
            let lost_job = added.job_id.filter(|_| added.unclear());
            update!(added {
                kind: kind.key(),
                version,
                state: ProgramState::Installing,
                error: None::<String>,
                actor: &user.name,
                job_id: lost_job,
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
    // The sites that failed without it go on when it is there, whichever page asked for the new try.
    update!(sites_in(server.id, kind).filter(Site::setup_status.eq(SetupStatus::Failed)) {
        setup_status: SetupStatus::Pending,
        setup_error: None::<String>,
    })
    .await?;
    let meta = json!({ "program": name, "version": version });
    AuditLog::for_team(user, server.team_id, ACTION, &server.name, "started", Some(meta)).await?;
    Ok(Some(id))
}

/// The sites that have, or will have, their database in this program of the server.
pub fn sites_in(server_id: u64, kind: DatabaseKind) -> db::Builder<Site> {
    let here = Site::server_id.eq(server_id) & Site::database.eq("local");
    Site::query()
        .filter(Site::database_kind.eq(kind.key()) & Site::removing_at.is_null())
        .filter(Site::database_server_id.eq(server_id) | here)
}

/// How the program of a site's database stands on the server that is to have it.
pub enum Standing {
    /// It is there, or the site needs none.
    Ready,
    /// The setup of the site begins when it is there.
    Installing,
    /// Why there is none.
    Missing(String),
}

pub async fn standing(site: &Site) -> laravel::Result<Standing> {
    let kind = site.database_program();
    if !site.uses_program() || kind == DatabaseKind::Postgresql {
        return Ok(Standing::Ready);
    }
    let server_id = site.database_server_id.unwrap_or(site.server_id);
    let added = ServerDatabase::on(server_id)
        .await?
        .filter(|added| added.program() == kind);
    Ok(match added {
        Some(added) if added.state == ProgramState::Ready => Standing::Ready,
        Some(added) if added.installing() => Standing::Installing,
        added => {
            let server = Server::find_or_fail(server_id).await?;
            Standing::Missing(
                match added.as_ref().and_then(|added| Some((added, added.error.as_ref()?))) {
                    Some((added, reason)) => failed_on(&server, added, reason),
                    None => format!("{} has no {}. Retry to install it.", server.name, kind.name()),
                },
            )
        }
    })
}

fn failed_on(server: &Server, added: &ServerDatabase, reason: &str) -> String {
    let name = added.program().name();
    format!(
        "{name} {} could not be installed on {}. {reason}",
        added.version, server.name
    )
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
pub(super) async fn dispatch(server_database_id: u64) {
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
    Box::pin(wake_sites()).await
}

/// Sets up the sites whose program is there by now. [`over`] does it too, and this is for a panel that
/// stopped just then.
async fn wake_sites() -> laravel::Result<()> {
    let waiting = Site::query()
        .filter(Site::setup_status.eq(SetupStatus::Pending) & Site::removing_at.is_null())
        .filter(Site::database_kind.is_in(OFFERED.map(DatabaseKind::key)))
        .with(Site::server)
        .get()
        .await?;
    for site in waiting {
        if site.server.status == ServerStatus::Ready && matches!(standing(&site).await?, Standing::Ready) {
            // Nothing happens when its setup is in the queue already.
            (SetUpSite { site }).dispatch().await?;
        }
    }
    Ok(())
}

/// Sends the installation to the server, or asks how it is going.
pub async fn advance(remote: &dyn Remote, id: u64) -> laravel::Result<Next> {
    // The row goes with its server.
    let Some(added) = ServerDatabase::query().find(id).await? else {
        return Ok(Next::Over);
    };
    if !added.installing() {
        return Ok(Next::Over);
    }
    let server = Server::find_or_fail(added.server_id).await?;
    match added.job_id {
        Some(job) if added.sent_at.is_none() => return Box::pin(resume(remote, &added, &server, job)).await,
        Some(_) => return Box::pin(follow(remote, added, &server)).await,
        None => {}
    }
    match Box::pin(send(remote, &added, server)).await {
        Ok(again) => Ok(again),
        Err(reason) => over(&added, Some(reason), true).await,
    }
}

/// Begins a new try after one whose end nobody heard. The server says first how that one ended, and what it
/// has. Until then its job stays written down.
async fn resume(remote: &dyn Remote, added: &ServerDatabase, server: &Server, job: Uuid) -> laravel::Result<Next> {
    let heard = async {
        let connection = remote.connect(server).await?;
        match lost_job(&connection, job).await? {
            // `follow` goes on with it.
            Some(status) if still_runs(&status) => {
                update!(running(added) { sent_at: Some(laravel::now().timestamp()) }).await?;
            }
            Some(status) if status.state == JobState::Succeeded => {
                return end(&connection, added, server, &status).await;
            }
            _ if has(&Box::pin(read(&connection, server.id)).await?, added) => return over(added, None, true).await,
            _ => {
                update!(running(added) { job_id: None::<Uuid> }).await?;
            }
        }
        Ok::<_, laravel::Error>(Next::Ask)
    };
    match heard.await {
        Ok(next) => Ok(next),
        Err(error) => {
            tracing::warn!(server_database_id = added.id, %error, "could not ask about a lost installation");
            let reason = format!(
                "{} did not say how the last try ended. Check the server and try again.",
                server.name
            );
            over(added, Some(reason), false).await
        }
    }
}

/// What the server wrote down about a job. Without a record that anybody can read, only what the server has
/// tells how it ended.
async fn lost_job(connection: &Connection, job: Uuid) -> laravel::Result<Option<JobStatus>> {
    match jobs::status(connection, &job.to_string()).await {
        Ok(JobAnswer::Job(status)) => Ok(Some(status)),
        Ok(_) => Ok(None),
        Err(error) if error.is::<jobs::UnreadableJob>() => {
            tracing::warn!(%job, %error, "could not read the job of a lost installation");
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

fn still_runs(job: &JobStatus) -> bool {
    job.state == JobState::Running || (job.state == JobState::Unknown && job.finished_at.is_none())
}

/// Saves the end that the server told.
async fn end(
    connection: &Connection,
    added: &ServerDatabase,
    server: &Server,
    status: &JobStatus,
) -> laravel::Result<Next> {
    // First the numbers, so the page that says "ready" has them. It is ready without them too.
    let report = Box::pin(read(connection, server.id)).await;
    if let Err(error) = &report {
        tracing::warn!(server_id = server.id, %error, "could not read the database programs after an installation");
    }
    let reason = match status.state {
        JobState::Succeeded => None,
        // Cut off after its last step.
        _ if report.as_ref().is_ok_and(|report| has(report, added)) => None,
        JobState::Stopped => Some("It was stopped on the server. Try again: what is there already stays.".into()),
        _ => Some(explain(status, added.program())),
    };
    // A failure can leave packages. Until the server says so or not, nothing else is possible there.
    let known = reason.is_none() || report.is_ok();
    over(added, reason, known).await
}

/// Whether the server has what this try was for.
fn has(report: &ServerDatabaseReport, added: &ServerDatabase) -> bool {
    found(&report.programs) == Some((added.program(), added.version.as_str()))
}

/// MySQL or MariaDB in the answer of a server, with the version that a person chooses.
fn found(programs: &[DatabaseProgram]) -> Option<(DatabaseKind, &'static str)> {
    programs.iter().find_map(|program| {
        let (kind, has) = (program.kind, &program.version);
        let mut versions = kind.versions().iter();
        let version = versions.find(|one| has == *one || has.starts_with(&format!("{one}.")))?;
        (kind != DatabaseKind::Postgresql).then_some((kind, *version))
    })
}

/// An error is the reason a person reads: nothing was changed then.
async fn send(remote: &dyn Remote, added: &ServerDatabase, mut server: Server) -> Result<Next, String> {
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
    let needed = agent_for(kind);
    let has = Box::pin(agent_updates::keep_current_now(&connection, &mut server, needed))
        .await
        .map_err(unexpected)?;
    if has.is_none_or(|has| has < needed) {
        let reason = agent_refusal(&server, &format!("{} needs", kind.name()), needed);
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
        return Ok(Next::Ask);
    }
    let job = job.to_string();
    match jobs::start(&connection, &jobs::install_database(&job, kind, &added.version)).await {
        Ok(JobAnswer::Job(_)) => Ok(Next::Ask),
        Ok(JobAnswer::Busy { .. }) if stand_in_line(added, &server).await.map_err(unexpected)? => Ok(Next::Over),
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
                Ok(_) => Ok(Next::Ask),
                Err(_) => Ok(Next::Silent),
            }
        }
    }
}

/// A new site that needs the program waits until the server is done with its other job, such as the PHP of
/// another new site. The minute's check sends the installation again.
async fn stand_in_line(added: &ServerDatabase, server: &Server) -> laravel::Result<bool> {
    let asked_at = added.log.first().map_or(added.updated_at, |line| line.at);
    let waits = sites_in(server.id, added.program()).filter(Site::setup_status.eq(SetupStatus::Pending));
    if asked_at < laravel::now().minus(WAIT_MINUTES.minutes()).timestamp() || !waits.exists().await? {
        return Ok(false);
    }
    let this = ServerDatabase::query()
        .filter(ServerDatabase::id.eq(added.id) & ServerDatabase::state.eq(ProgramState::Installing));
    update!(this {
        job_id: None::<Uuid>,
        sent_at: None::<Timestamp>,
        error: Some(format!(
            "{} finishes another job first. This goes on by itself.",
            server.name
        )),
    })
    .await?;
    Ok(true)
}

async fn follow(remote: &dyn Remote, added: ServerDatabase, server: &Server) -> laravel::Result<Next> {
    let Some(job) = added.job_id else {
        return Ok(Next::Over);
    };
    let sent = added.sent_at.unwrap_or(added.updated_at);
    let silent = added.error.is_some().then_some(added.updated_at);
    let (connection, news) = Box::pin(php_versions::ask(remote, server, job, sent, silent)).await;
    let status = match news {
        News::Job(status) => status,
        News::NotYet => return Ok(Next::Ask),
        News::NeverStarted(reason) => return over(&added, Some(reason), true).await,
        News::Lost => {
            let reason = format!(
                "Sokmo could not reach {} for two hours, so it does not know how this ended. Try again: what is \
                 there already stays.",
                server.name
            );
            return over(&added, Some(reason), false).await;
        }
        News::Silent(note) => {
            if added.error.as_ref() != Some(&note) {
                update!(running(&added) { error: Some(note) }).await?;
            }
            return Ok(Next::Silent);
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
    match &connection {
        Some(connection) if !still_runs(&status) => end(connection, &added, server, &status).await,
        _ => Ok(Next::Ask),
    }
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
        Some(JobProblem::ForeignDatabase) if let Some(file) = &job.in_the_way => {
            format!("{file} is not from {name}. Move it to another folder, then try again. Sokmo deleted nothing.")
        }
        Some(JobProblem::Interrupted) => {
            "It was cut off, for example by a server restart. Try again: Sokmo goes on from there.".into()
        }
        _ => php_versions::explain(job),
    }
}

/// Saves how it ended, once, and only for the try that `added` is. `known` is false when the panel gave up
/// before the server said it.
async fn over(added: &ServerDatabase, reason: Option<String>, known: bool) -> laravel::Result<Next> {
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
            error: reason.clone(),
            log: Json(log),
            finished_at: known.then(|| laravel::now().timestamp()),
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
        let failed = reason.map(|reason| failed_on(&server, &added, &reason));
        let waiting = sites_in(server.id, added.program())
            .filter(Site::setup_status.eq(SetupStatus::Pending))
            .order_by(Site::id)
            .lock_for_update()
            .get()
            .await?;
        for mut site in waiting {
            let Some(reason) = failed.as_deref() else {
                // It is sent once this is committed.
                (SetUpSite { site }).dispatch().await?;
                continue;
            };
            update!(site {
                setup_status: SetupStatus::Failed,
                setup_error: Some(reason),
            })
            .await?;
            create!(AuditLog {
                team_id: site.team_id,
                actor_type: ActorType::Sokmo,
                actor_name: "Sokmo",
                action: "site.setup",
                target: &site.domain,
                result: "failed",
                meta: Some(json!({ "reason": reason })),
            })
            .await?;
        }
        Ok(())
    })
    .await?;
    Ok(Next::Over)
}

/// Asks the server what its programs use, with the other care of a server. An older agent is not asked.
pub async fn refresh(connection: &Connection, server: &Server) -> laravel::Result<()> {
    if !server.on_agent() || server.agent_version.is_none() {
        return Ok(());
    }
    if agent_refusal(server, "This needs", DATABASE_PROGRAMS_AGENT).is_some() {
        return Ok(());
    }
    let failed = ServerDatabase::on(server.id)
        .await?
        .filter(|added| added.state == ProgramState::Failed);
    // While a lost job runs, what is missing can still come.
    let lost = failed.as_ref().filter(|added| added.unclear());
    let runs = match lost.and_then(|added| added.job_id) {
        Some(job) => lost_job(connection, job).await?.is_some_and(|job| still_runs(&job)),
        None => false,
    };
    let report = read(connection, server.id).await?;
    match failed {
        Some(added) if !runs => settle(server, &added, report).await,
        _ => Ok(()),
    }
}

/// An installation failed, or nobody heard how it ended, and now the server says what it has. A panel before
/// this one wrote down that a lost one had failed, so what is there counts after every failure.
async fn settle(server: &Server, failed: &ServerDatabase, report: ServerDatabaseReport) -> laravel::Result<()> {
    let there = found(&report.programs);
    if there.is_none() && !failed.unclear() {
        return Ok(());
    }
    db::transaction(async |_| {
        let added = ServerDatabase::query().lock_for_update().find(failed.id).await?;
        // Somebody tries again.
        let same = |added: &ServerDatabase| added.state == ProgramState::Failed && added.job_id == failed.job_id;
        let Some(mut added) = added.filter(same) else {
            return Ok(());
        };
        let finished_at = Some(laravel::now().timestamp());
        let Some((kind, version)) = there else {
            let half = report.unfinished.clone();
            let reason = match &half {
                Some(Json(half)) => format!(
                    "{} answers again. {} {} is only partly installed there. Try again, and Sokmo goes on from there.",
                    server.name,
                    half.kind.name(),
                    half.version
                ),
                None => format!(
                    "{} answers again, and {} is not ready there. Try again.",
                    server.name,
                    added.program().name()
                ),
            };
            // "Try again" is for the one that the server takes.
            let (kind, version) = half.map_or_else(
                || (added.kind.clone(), added.version.clone()),
                |Json(half)| (half.kind.key().to_owned(), half.version),
            );
            return update!(added {
                kind,
                version,
                error: Some(reason),
                finished_at,
            })
            .await;
        };
        let mut log = added.log.0.clone();
        let words = format!(
            "{} answers again: {} {version} is ready there",
            server.name,
            kind.name()
        );
        log.push(PhpLine::new(LineTone::Good, words));
        update!(added {
            kind: kind.key(),
            version,
            state: ProgramState::Ready,
            error: None::<String>,
            log: Json(log),
            finished_at,
        })
        .await?;
        // The minute's check sends them.
        update!(sites_in(server.id, kind).filter(Site::setup_status.eq(SetupStatus::Failed)) {
            setup_status: SetupStatus::Pending,
            setup_error: None::<String>,
        })
        .await?;
        create!(AuditLog {
            team_id: server.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: ACTION,
            target: &server.name,
            result: "succeeded",
            meta: Some(json!({ "program": kind.name(), "version": version })),
        })
        .await?;
        Ok(())
    })
    .await
}

/// Asks the server what it has, and returns the newest answer that the panel knows: one that was asked for
/// earlier can arrive later.
async fn read(connection: &Connection, server_id: u64) -> laravel::Result<ServerDatabaseReport> {
    let asked = laravel::now().timestamp();
    let answer = commands::capture_data(&*connection.runner, &database_programs::status()).await?;
    let text = answer.lines.join("\n");
    let programs = database_programs::parse_status(&text)
        .filter(|_| answer.succeeded)
        .ok_or_else(|| laravel::Error::msg("The server did not say which database programs it has."))?;
    let programs = Json(programs);
    let unfinished = database_programs::parse_unfinished(&text).map(Json);
    let report = ServerDatabaseReport::first_or_create(
        ServerDatabaseReport::server_id.eq(server_id),
        create!(ServerDatabaseReport {
            programs: programs.clone(),
            unfinished: unfinished.clone(),
            answered_at: asked,
            ..
        }),
    )
    .await?;
    let older = ServerDatabaseReport::query()
        .filter(ServerDatabaseReport::id.eq(report.id) & ServerDatabaseReport::answered_at.le(asked));
    update!(older {
        programs,
        unfinished,
        answered_at: asked,
    })
    .await?;
    ServerDatabaseReport::find_or_fail(report.id).await
}
