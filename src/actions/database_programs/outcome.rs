//! Saving the result of an installation and what follows for its sites and the Diary.

use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::prelude::{Dates, ToSpan};
use laravel::str::Uuid;
use serde_json::{Value, json};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::database_programs::UnfinishedProgram;
use sokmo_engine::job::{JobProblem, JobStatus};

use super::{ACTION, Bound, BoundBy, failed_on, heard_of, name_pairs, other_program, progress, running, work_in};
use crate::actions::after_restore::WENT_BACK;
use crate::actions::php_versions;
use crate::jobs::SetUpSite;
use crate::models::{ActorType, AuditLog, LineTone, PhpLine, ProgramState, Server, ServerDatabase, SetupStatus, Site};
use crate::services::jobs::{self, Next};

/// How an installation stands on the server.
pub(super) enum Outcome {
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

/// Saves how the try of `added` stands, once, with everything that follows from it: the version of the pair,
/// the sites that wait, and the Diary. The only place that writes an outcome.
pub(super) async fn save(
    added: &ServerDatabase,
    server: &Server,
    job: Option<&JobStatus>,
    outcome: Outcome,
) -> laravel::Result<Next> {
    let (state, found, reason) = match outcome {
        Outcome::Runs => return progress(added, job).await,
        Outcome::There(kind, version) => (ProgramState::Ready, Some((kind, version)), None),
        Outcome::Ended { reason, left } => {
            let found = left.map(|left| (left.kind, left.version));
            (ProgramState::Failed, found, Some(reason))
        }
        Outcome::Unclear(Some(reason)) => (ProgramState::Unclear, None, Some(reason)),
        // However long it takes: the server answers, so it is not given up. A new try waits with the old job.
        Outcome::Newer => {
            let note = jobs::newer_note(&server.name);
            if added.error.as_ref() != Some(&note) {
                update!(running(added) { error: Some(note) }).await?;
            }
            return Ok(Next::Silent);
        }
        Outcome::Unclear(None) => {
            if added.sent_at.is_some() {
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
            }
            (ProgramState::Unclear, None, Some(no_answer(server, added)))
        }
    };
    finish(added, server, job, state, found, reason).await
}

const NOT_SAID: &str = "did not say how the last try ended. Check the server and try again.";
const NOT_REACHED: &str = "for two hours, so it does not know how this ended. Try again: what is there already stays.";

fn no_answer(server: &Server, added: &ServerDatabase) -> String {
    if added.sent_at.is_none() {
        format!("{} {NOT_SAID}", server.name)
    } else {
        format!("Sokmo could not reach {} {NOT_REACHED}", server.name)
    }
}

/// What the job said before its record was gone. The other sentences only say that nobody knew, and the server
/// can have another name since.
fn known_reason(row: &ServerDatabase) -> Option<String> {
    let nobody_knew = |reason: &String| {
        [NOT_SAID, NOT_REACHED, WENT_BACK]
            .iter()
            .any(|end| reason.ends_with(end))
    };
    let reason = row.error.clone().filter(|_| row.state == ProgramState::Unclear)?;
    (!nobody_knew(&reason)).then_some(reason)
}

async fn finish(
    added: &ServerDatabase,
    server: &Server,
    job: Option<&JobStatus>,
    state: ProgramState,
    found: Option<(DatabaseKind, String)>,
    mut reason: Option<String>,
) -> laravel::Result<Next> {
    let (ready, wanted) = (state == ProgramState::Ready, added.program());
    let heard = found.is_some();
    let (kind, version) = found.unwrap_or_else(|| (wanted, added.version.clone()));
    if kind != wanted {
        reason = Some(if ready {
            other_program(kind)
        } else {
            let (version, by) = (version.clone(), BoundBy::Unfinished);
            Bound { kind, version, by }.reason(server)
        });
    }
    let as_asked = kind == wanted && version == added.version;
    // The last job is over, and this try has not sent its own yet.
    let first = added.installing();
    let goes_on =
        first && added.job_id.is_some() && added.sent_at.is_none() && state == ProgramState::Failed && kind == wanted;
    db::transaction(async |_| {
        let Some(mut row) = ServerDatabase::query().lock_for_update().find(added.id).await? else {
            return Ok(Next::Over);
        };
        // Another worker may have saved it, or somebody tries again. The log of a try begins with who asked, and when.
        let same = row.state == added.state
            && row.job_id == added.job_id
            && row.sent_at.is_some() == added.sent_at.is_some()
            && row.log.first() == added.log.first()
            // Silence ends no try that another worker has heard from since. An open try is asked again every minute.
            && (state != ProgramState::Unclear || row.error == added.error);
        if !same {
            return Ok(Next::Over);
        }
        // A later report can settle the pair's version without changing the failure.
        if row.state == ProgramState::Failed && !ready {
            if heard {
                name_pairs(server, kind, &version).await?;
            }
            return Ok(Next::Over);
        }
        if row.state == state && row.error == reason {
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
        // Once the job record expires, the list still settles the state but cannot explain the failure. When it
        // names another version, the reason was about the one before.
        if state == ProgramState::Failed && as_asked && job.is_none() {
            reason = known_reason(&row).or(reason);
        }
        let previous = row.error.clone();
        let told = previous.as_deref().map(|reason| failed_on(server, &row, reason));
        let failed = reason.as_deref().map(|reason| failed_on(server, &row, reason));
        let (mut log, seen) = heard_of(&row, job);
        let trouble = reason.as_deref().filter(|_| !ready);
        if first || ready || row.error != reason {
            log.push(last_line(server, kind, &version, trouble, first));
        }
        // The job of another program or version did not install this one, now or later.
        let its_job = row.job_id.filter(|_| as_asked);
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
        let problem = job.and_then(|job| job.problem);
        tell_installation(server, added, &row, previous.as_deref(), reason.as_deref(), problem).await?;
        update_sites(added, &row, told, failed).await?;
        if heard {
            name_pairs(server, kind, &version).await?;
        }
        Ok(Next::Over)
    })
    .await
}

async fn update_sites(
    added: &ServerDatabase,
    row: &ServerDatabase,
    told: Option<String>,
    failed: Option<String>,
) -> laravel::Result<()> {
    let first = added.installing();
    if let Some(failed) = &failed {
        // Later, only those that failed with this installation.
        let waiting = if first {
            Site::setup_status.eq(SetupStatus::Pending)
        } else {
            // A site that a restore holds joins no new try, so only the sentence says that it was this one.
            let coded = Site::setup_error_code.eq(super::DATABASE_INSTALL);
            let told = Site::setup_error.eq(told.unwrap_or_default());
            Site::setup_status.eq(SetupStatus::Failed)
                & ((coded.clone() & Site::setup_held.eq(false)) | ((Site::setup_error_code.is_null() | coded) & told))
        };
        for mut site in locked(work_in(row.server_id, added.program()).filter(waiting)).await? {
            update!(site {
                setup_status: SetupStatus::Failed,
                setup_error: Some(failed),
                setup_error_code: Some(super::DATABASE_INSTALL),
            })
            .await?;
            if first {
                let meta = json!({ "reason": failed });
                tell(site.team_id, "site.setup", &site.domain, false, meta, None).await?;
            }
        }
    }
    if row.state == ProgramState::Ready {
        let waiting = Site::setup_status.is_in([SetupStatus::Pending, SetupStatus::Failed]);
        let waiting = work_in(row.server_id, row.program()).filter(waiting & Site::setup_held.eq(false));
        for mut site in locked(waiting).await? {
            update!(site {
                setup_status: SetupStatus::Pending,
                setup_error: None::<String>,
                setup_error_code: None::<String>,
            })
            .await?;
            // It is sent once this is committed.
            (SetUpSite { site_id: site.id }).dispatch().await?;
        }
    }
    Ok(())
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

async fn tell_installation(
    server: &Server,
    added: &ServerDatabase,
    row: &ServerDatabase,
    previous: Option<&str>,
    reason: Option<&str>,
    problem: Option<JobProblem>,
) -> laravel::Result<()> {
    let wanted = added.program();
    let ready = row.state == ProgramState::Ready;
    let other = row.program() != wanted;
    let different = ready && !other && row.version != added.version;
    // A refusal can arrive before the list of programs, including during upkeep.
    let refusal = match (ready, other, different) {
        (true, true, _) => Some(JobProblem::OtherDatabaseProgram),
        (true, false, true) => Some(JobProblem::OtherDatabaseVersion),
        (true, false, false) => None,
        _ => problem.filter(|why| matches!(why, JobProblem::OtherDatabaseProgram | JobProblem::OtherDatabaseVersion)),
    };
    if !added.installing() && !ready && refusal.is_none() {
        return Ok(());
    }
    if refusal.is_some_and(|why| previous == Some(why.message())) {
        return Ok(());
    }
    let refused = different && problem == Some(JobProblem::OtherDatabaseVersion);
    let done = ready && !other && !refused;
    if !done && added.state == ProgramState::Failed {
        return Ok(());
    }
    let version = if done { &row.version } else { &added.version };
    let mut meta = json!({ "server_id": server.id, "program": wanted.name(), "version": version });
    if ready && !done {
        meta["found_program"] = row.program().name().into();
        meta["found_version"] = row.version.clone().into();
    } else if different {
        meta["requested_version"] = added.version.clone().into();
    }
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
