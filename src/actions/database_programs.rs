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
use laravel::queue::Job;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::{Value, json};
use sokmo_engine::database::{DatabaseKind, DatabaseProgram};
use sokmo_engine::database_programs::{self, DATABASE_PROGRAMS_AGENT, UnfinishedProgram};
use sokmo_engine::job::{JobAnswer, JobProblem, JobState, JobStatus, JobStep};
use sokmo_engine::mysql::agent_for;
use sokmo_engine::php::iso;
use sokmo_engine::php::room::database_fits;

use super::php_versions::{self, agent_refusal, today};
use super::recovery::missing_messages;
use super::{agent_updates, backups, php_leftovers, restore_tests, restores};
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

/// How long an installation stands in line behind another job of the server.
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
        if added.is_some_and(|added| !added.failed()) {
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
        let unclear = ServerDatabase::query()
            .filter(ServerDatabase::server_id.is_in(servers) & ServerDatabase::state.eq(ProgramState::Unclear))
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
        let unclear = unclear.into_iter().map(|added| {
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
        Some(added) if !added.failed() => {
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
            // It can still work there, or be done, so the new try asks about it first.
            let lost_job = added.job_id.filter(|_| added.state == ProgramState::Unclear);
            // That job keeps its name until this try sends one of its own.
            let (actor, retry_actor) = match lost_job {
                Some(_) => (added.actor.clone(), Some(&user.name)),
                None => (user.name.clone(), None),
            };
            update!(added {
                kind: kind.key(),
                version,
                state: ProgramState::Installing,
                error: None::<String>,
                actor,
                retry_actor,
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
    let failed = Site::setup_status.eq(SetupStatus::Failed) & Site::setup_held.eq(false);
    update!(sites_in(server.id, kind).filter(failed) {
        setup_status: SetupStatus::Pending,
        setup_error: None::<String>,
    })
    .await?;
    name_pairs(server, kind, version).await?;
    let meta = json!({ "program": name, "version": version });
    AuditLog::on_server(user, server, ACTION, "started", Some(meta)).await?;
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

/// Sets up the new sites whose program is there and whose setup is not in the queue. [`save`] and the form do
/// it too, and this is for a panel that stopped just then.
async fn wake_sites() -> laravel::Result<()> {
    let waiting = Site::query()
        .filter(Site::setup_status.eq(SetupStatus::Pending) & Site::removing_at.is_null())
        .with(Site::server)
        .get()
        .await?;
    let mut ready = Vec::new();
    for site in waiting {
        // The end of an agent switch sends the setups itself.
        if site.server.status == ServerStatus::Ready
            && !site.server.switching_agent
            && matches!(standing(&site).await?, Standing::Ready)
        {
            ready.push(site);
        }
    }
    Box::pin(send_setups(ready)).await
}

/// Queues the setup of those that have no message in the queue and still wait for one.
pub async fn send_setups(sites: Vec<Site>) -> laravel::Result<()> {
    let message = |site: &Site| (SetUpSite::NAME, site.id, None);
    let missing = missing_messages(sites.iter().map(message).collect()).await?;
    for site in sites {
        if !missing.contains(&message(&site)) {
            continue;
        }
        // A worker can have done it since. It marks the site before its message leaves the queue.
        db::transaction(async |_| {
            let waiting = Site::query()
                .filter(Site::id.eq(site.id) & Site::setup_status.eq(SetupStatus::Pending))
                .filter(Site::removing_at.is_null())
                .lock_for_update()
                .first()
                .await?;
            match waiting {
                Some(site) => (SetUpSite { site }).dispatch().await.map(|_| ()),
                None => Ok(()),
            }
        })
        .await?;
    }
    Ok(())
}

/// Sends the installation to the server, or asks how it is going.
pub async fn advance(remote: &dyn Remote, id: u64) -> laravel::Result<Next> {
    // The row goes with its server.
    let Some(mut added) = ServerDatabase::query().find(id).await? else {
        return Ok(Next::Over);
    };
    if !added.installing() {
        return Ok(Next::Over);
    }
    let server = Server::find_or_fail(added.server_id).await?;
    if added.job_id.is_some() {
        // Somebody waits for a new try, so a slow server gets more time then.
        let connection = if added.sent_at.is_none() {
            remote.connect(&server).await
        } else {
            remote.connect_for_poll(&server).await
        };
        let (job, outcome) = match connection {
            Ok(connection) => Box::pin(ask(&connection, &server, &added)).await,
            Err(error) => {
                tracing::warn!(server_database_id = id, %error, "could not connect to ask about an installation");
                (None, Outcome::Unclear(None))
            }
        };
        return save(&added, &server, job.as_ref(), outcome).await;
    }
    match Box::pin(send(remote, &mut added, server.clone())).await {
        Ok(again) => Ok(again),
        // Nothing was changed there.
        Err(reason) => save(&added, &server, None, Outcome::Ended { reason, left: None }).await,
    }
}

/// How an installation stands on the server.
enum Outcome {
    /// It works, or is on its way there.
    Runs,
    /// The server has this program and version, whatever was asked for.
    There(DatabaseKind, String),
    /// It is over without the program. What is `left` binds the server.
    Ended {
        reason: String,
        left: Option<UnfinishedProgram>,
    },
    /// Nobody knows what the server has. The job can have said why it failed.
    Unclear(Option<String>),
    /// The agent is newer, and only an updated panel knows its answer.
    Newer,
}

/// Asks the server about the job, and about what it has. This only looks: [`save`] writes.
async fn ask(connection: &Connection, server: &Server, added: &ServerDatabase) -> (Option<JobStatus>, Outcome) {
    let warn = |error: laravel::Error| {
        tracing::warn!(server_database_id = added.id, %error, "the server did not say how an installation stands");
    };
    let mut why = None;
    let mut job = None;
    // The end of one that failed is known.
    if let Some(id) = added.job_id.filter(|_| added.state != ProgramState::Failed) {
        let id = id.to_string();
        let arriving = laravel::now().minus(jobs::ARRIVAL_MINUTES.minutes()).timestamp();
        match jobs::status(connection, &id).await {
            Ok(JobAnswer::Job(status)) => {
                if status.state == JobState::Running
                    || (status.state == JobState::Unknown && status.finished_at.is_none())
                {
                    return (Some(status), Outcome::Runs);
                }
                why = explain(&status, added.program());
                job = Some(status);
            }
            Ok(_) if added.sent_at.is_some_and(|sent| sent > arriving) => return (None, Outcome::Runs),
            Ok(_) if added.installing() && added.sent_at.is_some() => {
                why = Some(format!(
                    "{} does not know this job. It never started there.",
                    server.name
                ));
            }
            Ok(_) => {}
            Err(error) if jobs::newer(&error) => {
                warn(error);
                return (None, Outcome::Newer);
            }
            Err(error) => {
                if !jobs::lost(connection, &id, &error).await {
                    warn(error);
                    return (None, Outcome::Unclear(None));
                }
            }
        }
    }
    let done = job.is_some() && why.is_none();
    let outcome = match Box::pin(read(connection, server.id)).await {
        Ok(_) if done && added.installing() => Outcome::There(added.program(), added.version.clone()),
        Ok(report) => match (found(&report.programs), report.unfinished) {
            (Some((kind, version)), _) => Outcome::There(kind, version.to_owned()),
            (None, left) => {
                let left = left.map(|Json(left)| left);
                Outcome::Ended {
                    reason: why.unwrap_or_else(|| missing(server, added.program(), left.as_ref())),
                    left,
                }
            }
        },
        Err(error) => {
            warn(error);
            // It is ready without the numbers too.
            if done {
                Outcome::There(added.program(), added.version.clone())
            } else {
                Outcome::Unclear(why)
            }
        }
    };
    (job, outcome)
}

/// Why a program is not there, when no job says it.
fn missing(server: &Server, kind: DatabaseKind, left: Option<&UnfinishedProgram>) -> String {
    match left {
        Some(left) => format!(
            "{} answers again. {} {} is only partly installed there. Try again, and Sokmo goes on from there.",
            server.name,
            left.kind.name(),
            left.version
        ),
        None => format!(
            "{} answers again, and {} is not ready there. Try again.",
            server.name,
            kind.name()
        ),
    }
}

/// Saves how the try of `added` stands, once, with everything that follows from it: the version of the pair,
/// the sites that wait, and the Diary. The only place that writes an outcome.
async fn save(
    added: &ServerDatabase,
    server: &Server,
    job: Option<&JobStatus>,
    outcome: Outcome,
) -> laravel::Result<Next> {
    let same = || (added.program(), added.version.clone());
    // The server said the program and version itself.
    let mut heard = false;
    let (state, (kind, version), mut reason) = match outcome {
        Outcome::Runs => return progress(added, job).await,
        Outcome::There(kind, version) => {
            heard = true;
            (ProgramState::Ready, (kind, version), None)
        }
        Outcome::Ended { reason, left } => {
            heard = left.is_some();
            let left = left.map_or_else(same, |left| (left.kind, left.version));
            (ProgramState::Failed, left, Some(reason))
        }
        Outcome::Unclear(Some(reason)) => (ProgramState::Unclear, same(), Some(reason)),
        // However long it takes: the server answers, so it is not given up. A new try waits with the old job.
        Outcome::Newer => {
            let note = jobs::newer_note(&server.name);
            if added.error.as_ref() != Some(&note) {
                update!(running(added) { error: Some(note) }).await?;
            }
            return Ok(Next::Silent);
        }
        // A person pressed "Try again" and waits.
        Outcome::Unclear(None) if added.sent_at.is_none() => {
            let reason = format!(
                "{} did not say how the last try ended. Check the server and try again.",
                server.name
            );
            (ProgramState::Unclear, same(), Some(reason))
        }
        Outcome::Unclear(None) => {
            let give_up = laravel::now()
                .minus(php_versions::GIVE_UP_MINUTES.minutes())
                .timestamp();
            let silent = php_versions::silent_since(server, added.error.as_deref(), added.updated_at);
            if silent.is_none_or(|since| since > give_up) {
                let note = php_versions::silent_note(&server.name);
                if added.error.as_ref() != Some(&note) {
                    update!(running(added) { error: Some(note) }).await?;
                }
                return Ok(Next::Silent);
            }
            let reason = format!(
                "Sokmo could not reach {} for two hours, so it does not know how this ended. Try again: what is \
                 there already stays.",
                server.name
            );
            (ProgramState::Unclear, same(), Some(reason))
        }
    };
    let (ready, wanted) = (state == ProgramState::Ready, added.program());
    if kind != wanted {
        reason = Some(if ready {
            other_program(kind)
        } else {
            let (version, by) = (version.clone(), BoundBy::Unfinished);
            Bound { kind, version, by }.reason(server)
        });
    }
    // The last job is over, and this try has not sent its own yet.
    let first = added.installing();
    let goes_on =
        first && added.job_id.is_some() && added.sent_at.is_none() && state == ProgramState::Failed && kind == wanted;
    db::transaction(async |_| {
        let Some(mut row) = ServerDatabase::query().lock_for_update().find(added.id).await? else {
            return Ok(Next::Over);
        };
        // Another worker may have saved it, or somebody tries again. The log of a try begins with who asked, and when.
        let same = row.state == added.state && row.job_id == added.job_id && row.log.first() == added.log.first();
        let known = row.state == ProgramState::Failed && !ready;
        if !same || known || (row.state == state && row.error == reason) {
            return Ok(Next::Over);
        }
        if goes_on {
            update!(row {
                version: &version,
                job_id: None::<Uuid>,
            })
            .await?;
            name_pairs(server, kind, &version).await?;
            return Ok(Next::Ask);
        }
        let told = row.error.as_deref().map(|reason| failed_on(server, &row, reason));
        let failed = reason.as_deref().map(|reason| failed_on(server, &row, reason));
        let (mut log, seen) = heard_of(&row, job);
        let trouble = reason.as_deref().filter(|_| !ready);
        log.push(last_line(server, kind, &version, trouble, first));
        // The job of another program or version did not install this one, now or later.
        let its_job = row.job_id.filter(|_| kind == wanted && version == added.version);
        update!(row {
            kind: kind.key(),
            version: &version,
            state,
            job_id: its_job,
            retry_actor: None::<String>,
            error: reason.clone().filter(|_| !ready),
            log: Json(log),
            output_seen: seen,
            finished_at: (state != ProgramState::Unclear).then(|| laravel::now().timestamp()),
        })
        .await?;
        tell_installation(server, added, &row, reason.as_deref()).await?;
        if let Some(failed) = &failed {
            // Later, only those that failed with this installation.
            let waiting = if first {
                Site::setup_status.eq(SetupStatus::Pending)
            } else {
                Site::setup_status.eq(SetupStatus::Failed) & Site::setup_error.eq(told.unwrap_or_default())
            };
            for mut site in locked(sites_in(server.id, wanted).filter(waiting)).await? {
                update!(site {
                    setup_status: SetupStatus::Failed,
                    setup_error: Some(failed),
                })
                .await?;
                if first {
                    let meta = json!({ "reason": failed });
                    tell(site.team_id, "site.setup", &site.domain, false, meta, None).await?;
                }
            }
        }
        if ready {
            let waiting = Site::setup_status.is_in([SetupStatus::Pending, SetupStatus::Failed]);
            let waiting = sites_in(server.id, kind).filter(waiting & Site::setup_held.eq(false));
            for mut site in locked(waiting).await? {
                update!(site {
                    setup_status: SetupStatus::Pending,
                    setup_error: None::<String>,
                })
                .await?;
                // It is sent once this is committed.
                (SetUpSite { site }).dispatch().await?;
            }
        }
        if heard {
            name_pairs(server, kind, &version).await?;
        }
        Ok(Next::Over)
    })
    .await
}

/// How the log of a try ends. A later answer says that the server was away.
fn last_line(server: &Server, kind: DatabaseKind, version: &str, trouble: Option<&str>, first: bool) -> PhpLine {
    let (server, kind) = (&server.name, kind.name());
    match trouble {
        Some(reason) => PhpLine::new(LineTone::Bad, reason),
        None if first => PhpLine::new(LineTone::Good, format!("{kind} {version} is ready on {server}")),
        None => PhpLine::new(
            LineTone::Good,
            format!("{server} answers again: {kind} {version} is ready there"),
        ),
    }
}

async fn locked(sites: db::Builder<Site>) -> laravel::Result<Vec<Site>> {
    Ok(sites
        .order_by(Site::id)
        .lock_for_update()
        .get()
        .await?
        .into_iter()
        .collect())
}

/// A pair tries again with the version that its page names.
async fn name_pairs(server: &Server, kind: DatabaseKind, version: &str) -> laravel::Result<()> {
    let pairs = ServerPair::query()
        .filter(ServerPair::database_server_id.eq(server.id) & ServerPair::database_kind.eq(kind.key()))
        .filter(ServerPair::database_version.ne(version));
    update!(pairs {
        database_version: version
    })
    .await?;
    Ok(())
}

async fn tell_installation(
    server: &Server,
    added: &ServerDatabase,
    row: &ServerDatabase,
    reason: Option<&str>,
) -> laravel::Result<()> {
    let wanted = added.program();
    let done = row.state == ProgramState::Ready && row.program() == wanted;
    if !added.installing() && !done {
        return Ok(());
    }
    let version = if done { &row.version } else { &added.version };
    let mut meta = json!({ "server_id": server.id, "program": wanted.name(), "version": version });
    if let Some(reason) = reason {
        meta["reason"] = reason.into();
    }
    // A retry or a restore can leave a request open that never sent this job.
    let late = done && (!added.installing() || added.retry_actor.is_some());
    if late {
        meta["confirmed_late"] = true.into();
    }
    let requester = (late && row.job_id.is_some()).then_some(row.actor.as_str());
    tell(server.team_id, ACTION, &server.name, done, meta, requester).await
}

async fn tell(
    team_id: u64,
    action: &str,
    target: &str,
    succeeded: bool,
    meta: Value,
    requester: Option<&str>,
) -> laravel::Result<()> {
    let (actor_type, actor_name) = match requester {
        Some(name) => (ActorType::User, name),
        None => (ActorType::Sokmo, "Sokmo"),
    };
    create!(AuditLog {
        team_id,
        actor_type,
        actor_name,
        action,
        target,
        result: if succeeded { "succeeded" } else { "failed" },
        meta: Some(meta),
    })
    .await?;
    Ok(())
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
async fn send(remote: &dyn Remote, added: &mut ServerDatabase, mut server: Server) -> Result<Next, String> {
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
    // No new one begins while the program is on its way.
    if let Err(error) = Box::pin(restore_tests::make_way(remote, &[server.id])).await {
        tracing::warn!(server_database_id = id, %error, "could not stop a restore test for an installation");
    }
    // Saved before it is sent: after a lost connection, the ID is how the panel finds the job.
    let job: Uuid = laravel::str::uuid7();
    let sent_at = Some(laravel::now().timestamp());
    let saved = update!(running(added) {
        job_id: Some(job),
        actor: added.retry_actor.as_ref().unwrap_or(&added.actor),
        retry_actor: None::<String>,
        sent_at,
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
    (added.job_id, added.sent_at) = (Some(job), sent_at);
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
                Ok(JobAnswer::Unknown) if jobs::said_no(&error) => Err(error.to_string()),
                // Also when it does not know the job yet: it writes that down only after its preparations.
                Ok(_) => Ok(Next::Ask),
                Err(_) => Ok(Next::Silent),
            }
        }
    }
}

/// The installation waits until the server is done with its other job, such as the PHP of a new site or a
/// restore test that could not be stopped. The minute's check sends it again.
async fn stand_in_line(added: &ServerDatabase, server: &Server) -> laravel::Result<bool> {
    let asked_at = added.log.first().map_or(added.updated_at, |line| line.at);
    if asked_at < laravel::now().minus(WAIT_MINUTES.minutes()).timestamp() {
        return Ok(false);
    }
    update!(running(added) {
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

/// What a job says while it works.
async fn progress(added: &ServerDatabase, job: Option<&JobStatus>) -> laravel::Result<Next> {
    let Some(job) = job.filter(|_| added.installing()) else {
        return Ok(Next::Ask);
    };
    if added.sent_at.is_none() {
        // The job of the try before goes on as the one of this try.
        update!(running(added) { sent_at: Some(laravel::now().timestamp()) }).await?;
        return Ok(Next::Ask);
    }
    let (log, output_seen) = heard_of(added, Some(job));
    if log != added.log.0 || added.error.is_some() {
        update!(running(added) {
            log: Json(log),
            output_seen,
            error: None::<String>,
        })
        .await?;
    }
    Ok(Next::Ask)
}

/// The log with what the job has printed since the last look.
fn heard_of(added: &ServerDatabase, job: Option<&JobStatus>) -> (Vec<PhpLine>, Option<i32>) {
    let mut log = added.log.0.clone();
    let Some(job) = job else {
        return (log, added.output_seen);
    };
    let words = words(job.step, added)
        .filter(|words| job.finished_at.is_none() && !log.iter().any(|line| line.text == *words))
        .map(step);
    // apt speaks only in the first step, and its last words can come together with the next one.
    let first = job.step == JobStep::Installing;
    log.extend(words.clone().filter(|_| first));
    let seen = added.output_seen.and_then(|seen| seen.try_into().ok()).unwrap_or(0);
    let seen = php_versions::hear(&mut log, job, seen);
    log.extend(words.filter(|_| !first));
    (log, i32::try_from(seen).ok())
}

/// The same try, while it runs. A new one can ask about the same job first, and its log begins with who asked.
fn running(added: &ServerDatabase) -> db::Builder<ServerDatabase> {
    ServerDatabase::query().filter(
        ServerDatabase::id.eq(added.id)
            & ServerDatabase::state.eq(ProgramState::Installing)
            & ServerDatabase::job_id.eq(added.job_id)
            & ServerDatabase::log.eq(added.log.clone()),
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

/// Why a job failed. The agent's messages for packages speak of PHP.
fn explain(job: &JobStatus, kind: DatabaseKind) -> Option<String> {
    let name = kind.name();
    Some(match job.problem {
        _ if job.state == JobState::Succeeded => return None,
        _ if job.state == JobState::Stopped => {
            "It was stopped on the server. Try again: what is there already stays.".into()
        }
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
    })
}

/// Asks the server what its programs use, with the other care of a server. An older agent is not asked.
pub async fn refresh(connection: &Connection, server: &Server) -> laravel::Result<()> {
    if !server.on_agent() || server.agent_version.is_none() {
        return Ok(());
    }
    if agent_refusal(server, "This needs", DATABASE_PROGRAMS_AGENT).is_some() {
        return Ok(());
    }
    // A panel before this one wrote down that a lost one had failed, so what is there counts after every failure.
    if let Some(added) = ServerDatabase::on(server.id).await?.filter(ServerDatabase::failed) {
        let (job, outcome) = Box::pin(ask(connection, server, &added)).await;
        // While a lost job runs, what is missing can still come.
        if !matches!(outcome, Outcome::Runs | Outcome::Unclear(None) | Outcome::Newer) {
            save(&added, server, job.as_ref(), outcome).await?;
            return Ok(());
        }
    }
    read(connection, server.id).await?;
    Ok(())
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
