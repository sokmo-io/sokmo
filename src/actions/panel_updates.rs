//! Updating the panel itself: finding a newer release, holding deploys and setups back while the
//! root-owned updater works, and recording how it ended.

use std::cmp::Reverse;
use std::time::Duration;

use laravel::cache::{self, LockTimeout};
use laravel::db::{self, Json};
use laravel::http::client;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::process::Process;
use laravel::queue;
use laravel::stream::TryStreamExt;
use laravel::time::{Span, Timestamp, ToSpan};
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use super::site_alerts;
use crate::jobs::StartPanelUpdate;
use crate::models::{
    ActorType, AuditLog, PanelRelease, PanelUpdate, PanelUpdateStatus, Security, Team, TeamRole, User,
};
use crate::notifications::panel_security;
use crate::services::panel_updater::{Answer, PanelUpdater, Report, ReportState};
use crate::services::release_signature::{ReleaseKey, SecurityFix};
use crate::support::version::Version;
use crate::support::writes::won;

pub const REPOSITORY: &str = "sokmo-io/sokmo";

/// Deploys, site changes and server setups. Checks and messages go on during an update.
const HELD_QUEUES: [&str; 2] = ["high", "maintenance"];

/// Server setup, the longest job, stops after three hours.
const WAIT_AT_MOST_HOURS: i64 = 4;
const STARTS_WITHIN_MINUTES: i64 = 2;
/// Longer than the job may run that holds the queues back.
const PAUSES_WITHIN_MINUTES: i64 = 2;
/// How long the commands for the queues wait for those of another update. The next try comes soon.
const TURN_SECONDS: i64 = 15;
/// One of them takes about a second. With the wait above, all of a turn fit in the minute that the job has.
const QUEUE_COMMAND_SECONDS: i64 = 15;
/// The lock of a turn ends by itself when the panel stops. Until then no other turn may begin.
const TURN_ENDS_SECONDS: i64 = 120;
const _: () = assert!(TURN_ENDS_SECONDS > 2 * QUEUE_COMMAND_SECONDS * HELD_QUEUES.len() as i64);
const _: () = assert!(TURN_SECONDS + QUEUE_COMMAND_SECONDS * HELD_QUEUES.len() as i64 <= 45);
/// A step that installs packages can be slow. No step takes this long.
const SILENT_AFTER_MINUTES: i64 = 60;
const SILENT: &str = "The updater went silent. See: journalctl -u 'sokmo-update*'";
/// After a reboot the server first goes back to the last good release.
const RECOVERS_WITHIN_MINUTES: i64 = 5;

/// The step of a waiting update whose queues are held back.
const HOLDING: &str = "hold";

const MAX_NOTES_CHARS: usize = 20_000;
/// The signed checksums hold a few lines, and one more for each security fix so far.
pub const MAX_SIGNED_BYTES: usize = 256 * 1024;
const LOOKS_EVERY_HOURS: u32 = 3;
/// Longer than ten pages and two files can take.
const LOOK_ENDS_MINUTES: i64 = 5;

/// Only an owner of the first team, the one made at install, looks after the panel itself. Anyone
/// can make a team and own it, so owning another team says nothing.
pub async fn authorize(user: &User) -> laravel::Result<()> {
    if is_panel_owner(user).await? {
        return Ok(());
    }
    Err(laravel::abort_with(403, "Only the panel's owner can do that."))
}

pub async fn is_panel_owner(user: &User) -> laravel::Result<bool> {
    let user_id = i64::try_from(user.id)?;
    let role = db::query!(
        "SELECT role FROM team_user WHERE user_id = {user_id}
         AND team_id = (SELECT id FROM teams ORDER BY id LIMIT 1)"
    )
    .scalar::<TeamRole>()
    .await?;
    Ok(role == Some(TeamRole::Owner))
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
    published_at: Option<Timestamp>,
}

/// When a panel looks for a release: every three hours, at a minute that its address decides, so that not
/// every panel asks GitHub at once.
pub fn looks_at(panel_url: &str) -> String {
    let hash = Sha256::digest(panel_url);
    let minute = u32::from_be_bytes([hash[0], hash[1], hash[2], hash[3]]) % (LOOKS_EVERY_HOURS * 60);
    format!("{} {}-23/{LOOKS_EVERY_HOURS} * * *", minute % 60, minute / 60)
}

pub async fn check_daily() -> laravel::Result<()> {
    if PanelRelease::current().await?.check_daily {
        check(0.seconds()).await?;
    }
    Ok(())
}

/// Looks for the newest release, or returns `None` when another look still runs after `patience`: the older
/// answer of two must not replace the newer one.
pub async fn check(patience: Span) -> laravel::Result<Option<PanelRelease>> {
    let turn = cache::lock("panel-release:look", LOOK_ENDS_MINUTES.minutes())?;
    match turn.block(patience).get(look).await {
        Ok(known) => Ok(Some(known)),
        Err(error) if error.is::<LockTimeout>() => Ok(None),
        Err(error) => Err(error),
    }
}

/// A failure is kept for the page, and the release found before stays.
async fn look() -> laravel::Result<PanelRelease> {
    let mut known = PanelRelease::current().await?;
    match newest_release(known.etag.as_deref()).await {
        Ok(Answered::Unchanged) => {
            update!(known {
                checked_at: laravel::now(),
                check_error: None::<String>,
            })
            .await?;
        }
        Ok(Answered::Newest(newest, etag)) => {
            update!(known {
                version: newest.as_ref().map(|(version, _)| version.to_string()),
                notes: newest
                    .as_ref()
                    .and_then(|(_, release)| release.body.as_deref())
                    .map(|notes| notes.chars().take(MAX_NOTES_CHARS).collect::<String>()),
                published_at: newest.as_ref().and_then(|(_, release)| release.published_at),
                checked_at: laravel::now(),
                check_error: None::<String>,
                etag,
            })
            .await?;
        }
        Err(error) => {
            tracing::warn!(%error, "could not look for a new panel release");
            update!(known {
                check_error: Some("Could not reach GitHub to look for a new release."),
            })
            .await?;
        }
    }
    read_signed(&mut known).await?;
    tell_owners().await?;
    Ok(known)
}

/// Reads the signed checksums of a new version, once. When that fails the version is still offered, what was
/// signed before still counts, and the next look tries again. Those of an older version are not read: whoever
/// can delete a release must not be able to silence it.
async fn read_signed(known: &mut PanelRelease) -> laravel::Result<()> {
    let Some(version) = known.newer()? else {
        return Ok(());
    };
    if known.is_signed()? {
        return Ok(());
    }
    let read = async {
        let key = laravel::resolve::<ReleaseKey>().await?;
        let sums = release_file(version, "SHA256SUMS").await?;
        let signature = release_file(version, "SHA256SUMS.sig").await?;
        key.fixes(version, &sums, &signature).await
    };
    match read.await {
        Ok(fixes) => {
            update!(known {
                signed_version: Some(version.to_string()),
                security_fixes: Json(fixes),
            })
            .await
        }
        Err(error) => {
            tracing::warn!(%error, %version, "could not check the signature of the newest panel release");
            Ok(())
        }
    }
}

async fn release_file(version: Version, name: &str) -> laravel::Result<Vec<u8>> {
    let read = async {
        let answer = client::get(format!(
            "https://github.com/{REPOSITORY}/releases/download/{version}/{name}"
        ))
        .header("User-Agent", "sokmo")
        .stream()
        .await?;
        if !answer.successful() {
            return Err(laravel::Error::msg(format!(
                "{name} answered HTTP {}",
                answer.status().as_u16()
            )));
        }
        let mut chunks = answer.chunks();
        let mut body = Vec::new();
        while let Some(chunk) = chunks.try_next().await? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_SIGNED_BYTES {
                return Err(laravel::Error::msg(format!("{name} is too long")));
            }
        }
        Ok(body)
    };
    // The streaming client's own timeout resets for each chunk.
    tokio::time::timeout(Duration::from_secs(15), read)
        .await
        .map_err(|_| laravel::Error::msg(format!("{name} did not come in time")))?
}

/// Sends one message for all security fixes that the owners did not hear about yet.
async fn tell_owners() -> laravel::Result<()> {
    db::transaction(async |_| {
        let mut known = PanelRelease::query().lock_for_update().first_or_fail().await?;
        // Without a release that helps there is nothing to do yet.
        let Some(security) = known.security()?.filter(|security| !security.gone) else {
            return Ok(());
        };
        let missing = known.missing_fixes()?;
        let (told, new): (Vec<_>, Vec<_>) = missing
            .iter()
            .partition(|fix| known.told_fixes.iter().any(|told| told.is_same(fix)));
        let Some(team_id) = Team::query().order_by(Team::id).value(Team::id).await? else {
            return Ok(());
        };
        if new.is_empty() {
            return Ok(());
        }
        site_alerts::owe(panel_security(team_id, &security.closed_by, &new, told.len())).await?;
        let told_fixes: Vec<SecurityFix> = missing.into_iter().cloned().collect();
        update!(known {
            told_fixes: Json(told_fixes)
        })
        .await
    })
    .await?;
    site_alerts::tell().await;
    Ok(())
}

/// What GitHub answered.
enum Answered {
    /// The same as last time.
    Unchanged,
    Newest(Option<(Version, GitHubRelease)>, Option<String>),
}

/// The server agent has its releases in the same repository, so GitHub's own "latest" is no use. The name of the
/// answer is kept only when the list has one page: an unchanged first page says nothing about the others.
async fn newest_release(etag: Option<&str>) -> laravel::Result<Answered> {
    const PER_PAGE: usize = 100;
    let mut newest: Option<(Version, GitHubRelease)> = None;
    let mut new_etag = None;
    for page in 1..=10 {
        let mut request = client::get(format!(
            "https://api.github.com/repos/{REPOSITORY}/releases?per_page={PER_PAGE}&page={page}"
        ))
        .header("User-Agent", "sokmo")
        .header("Accept", "application/vnd.github+json")
        .timeout(15.seconds());
        if let Some(etag) = etag.filter(|_| page == 1) {
            request = request.header("If-None-Match", etag);
        }
        let answer = request.await?;
        if page == 1 {
            if answer.status() == 304 {
                return Ok(Answered::Unchanged);
            }
            new_etag = answer.header("etag").map(str::to_owned);
        }
        let releases: Vec<GitHubRelease> = answer.ensure_successful()?.json()?;
        let last_page = releases.len() < PER_PAGE;
        if !last_page {
            new_etag = None;
        }
        let candidates = releases
            .into_iter()
            .filter(|release| !release.draft && !release.prerelease)
            .filter_map(|release| {
                let version = release.tag_name.parse::<Version>().ok()?;
                (version.is_release() && version.to_string() == release.tag_name).then_some((version, release))
            });
        newest = newest
            .into_iter()
            .chain(candidates)
            .min_by_key(|(version, _)| Reverse(*version));
        if last_page {
            break;
        }
    }
    Ok(Answered::Newest(newest, new_etag))
}

/// Hides the notice of a version. One about a security fix comes back for this person after a day.
pub async fn dismiss(user: &User, version: &str) -> laravel::Result<()> {
    let mut release = PanelRelease::current().await?;
    if let Some(security) = release.security()? {
        if security.closed_by == version {
            cache::put(&later(user, version), true, 1.day()).await?;
        }
    } else if release.version.as_deref() == Some(version) {
        update!(release {
            dismissed_version: Some(version)
        })
        .await?;
    }
    Ok(())
}

fn later(user: &User, version: &str) -> String {
    format!("panel-security:later:{}:{version}", user.id)
}

/// A newer version, or a security problem of the running one, as every page announces it.
#[derive(Serialize)]
pub struct Announced {
    /// The version on offer.
    version: Option<String>,
    security: Option<Urgent>,
}

#[derive(Serialize)]
struct Urgent {
    #[serde(flatten)]
    security: Security,
    /// This person asked to be reminded tomorrow.
    later: bool,
    /// The panel looks for a release by itself.
    looks: bool,
}

/// What to announce to this user, unless they said no to it.
pub async fn announced(user: &User) -> laravel::Result<Option<Announced>> {
    if !is_panel_owner(user).await? {
        return Ok(None);
    }
    let Some(release) = PanelRelease::query().first().await? else {
        return Ok(None);
    };
    let version = release.newer()?.map(|version| version.to_string());
    let Some(security) = release.security()? else {
        let shown = version.is_some() && release.dismissed_version != version;
        return Ok(shown.then_some(Announced {
            version,
            security: None,
        }));
    };
    let later = cache::has(&later(user, &security.closed_by)).await?;
    let urgent = Urgent {
        security,
        later,
        looks: release.check_daily,
    };
    Ok(Some(Announced {
        version,
        security: Some(urgent),
    }))
}

/// Puts the update in line. It starts when no deploy or setup runs any more.
pub async fn start(user: &User, updater: &PanelUpdater, version: &str) -> laravel::Result<()> {
    if !updater.is_installed() {
        invalid!(version => "This server has no updater yet. Update over SSH once, then it works from here.");
    }
    let newer = PanelRelease::current().await?.newer()?;
    if newer.is_none_or(|newer| newer.to_string() != version) {
        invalid!(version => format!("{version} is not the newest release any more. Reload the page and try again."));
    }
    // The database knows only the names of this version, so it would allow another one.
    if PanelUpdate::active()
        .await?
        .is_some_and(|run| run.status == PanelUpdateStatus::Unknown)
    {
        invalid!(version => "This version of Sokmo cannot read the state of the last update. Update over SSH instead.");
    }
    let created = db::transaction(async |_| {
        create!(PanelUpdate {
            user_id: Some(user.id),
            from_version: running_version(),
            to_version: version,
            status: PanelUpdateStatus::Waiting,
        })
        .await
    })
    .await;
    match created {
        Err(error) if db::is_unique_violation(&error) => {
            invalid!(version => "An update is already on its way.");
        }
        created => created?,
    };
    // The scheduler queues it again within a minute if this fails.
    if let Err(error) = StartPanelUpdate.dispatch().await {
        tracing::warn!(%error, "could not queue the panel update");
    }
    Ok(())
}

pub fn running_version() -> String {
    format!("v{}", env!("CARGO_PKG_VERSION"))
}

/// A run as the page shows it: the updater's own report while it works, which is ahead of the row.
#[derive(Serialize)]
pub struct Progress {
    pub from_version: String,
    pub to_version: String,
    pub status: PanelUpdateStatus,
    pub step: Option<String>,
    pub error: Option<String>,
    pub log: Option<String>,
    /// Deploys and setups that an update in line still waits for.
    pub waiting_for: u64,
    /// The version that answers this request.
    pub running_version: String,
    pub finished_at: Option<Timestamp>,
}

/// The active run, or else the last one.
pub async fn progress(updater: &PanelUpdater) -> laravel::Result<Option<Progress>> {
    let Some(run) = PanelUpdate::query().order_by(PanelUpdate::id.desc()).first().await? else {
        return Ok(None);
    };
    let mut progress = Progress {
        waiting_for: 0,
        running_version: running_version(),
        status: run.status,
        step: run.step.clone(),
        error: run.error.clone(),
        log: run.log.clone(),
        finished_at: run.finished_at,
        from_version: run.from_version.clone(),
        to_version: run.to_version.clone(),
    };
    match run.status {
        PanelUpdateStatus::Waiting => progress.waiting_for = running_jobs().await?,
        PanelUpdateStatus::Running => {
            // One that cannot be read is for `check_running`. The page still opens.
            let report = updater.report().await.unwrap_or_default();
            if let Some(report) = report.filter(|report| belongs_to(report, &run)) {
                progress.log = Some(updater.log().await?);
                match report.state {
                    ReportState::Running => {}
                    ReportState::Succeeded => progress.status = PanelUpdateStatus::Succeeded,
                    ReportState::Failed => {
                        progress.status = PanelUpdateStatus::Failed;
                        progress.error = Some(stopped(&report));
                    }
                }
                progress.step = Some(report.step);
            }
        }
        _ => {}
    }
    Ok(Some(progress))
}

fn stopped(report: &Report) -> String {
    if report.serving == report.to {
        return format!(
            "{} is running, but the last steps did not finish. Run the installer over SSH once to finish them.",
            report.to
        );
    }
    format!("The update stopped. {} is running.", report.serving)
}

/// Stops an update that still waits. Returns whether there was one.
pub async fn cancel(user: &User) -> laravel::Result<bool> {
    let Some(mut run) = PanelUpdate::active().await? else {
        return Ok(false);
    };
    if run.status != PanelUpdateStatus::Waiting {
        return Ok(false);
    }
    end(&mut run, PanelUpdateStatus::Cancelled, Some(user), Ending::default()).await
}

/// The commands for the queues take turns: a cleanup after one update must not come between those of the next
/// one.
fn queues_turn() -> laravel::Result<cache::Lock> {
    cache::lock("panel-update:queues", TURN_ENDS_SECONDS.seconds())
}

/// Whether the update may start now. Holds the queues back first, then waits for running jobs.
pub(crate) async fn ready(run: &mut PanelUpdate) -> laravel::Result<bool> {
    if run.step.is_none() {
        let id = run.id;
        let hold = async || {
            // Written first: whatever stops this job, follow_up knows that queues may be paused.
            update!(PanelUpdate::query().filter(PanelUpdate::id.eq(id)) { queues_paused: true }).await?;
            for queue in HELD_QUEUES {
                queue_command("queue:pause", queue).await?;
            }
            Ok(())
        };
        queues_turn()?.block(TURN_SECONDS.seconds()).get(hold).await?;
        // Cancelled while the commands ran: nobody else would let the queues go.
        *run = PanelUpdate::find_or_fail(run.id).await?;
        if run.status != PanelUpdateStatus::Waiting {
            update!(run { queues_paused: true }).await?;
            let_queues_go(run).await?;
            return Ok(false);
        }
        update!(run { step: Some(HOLDING) }).await?;
        // A worker may have taken a job just before it saw the pause. The next try counts it.
        return Ok(false);
    }
    Ok(running_jobs().await? == 0)
}

/// Deploys and setups that run now.
pub async fn running_jobs() -> laravel::Result<u64> {
    let connection = &laravel::config().queue.default;
    let mut running = 0;
    for queue in HELD_QUEUES {
        if let Some(sizes) = queue::manager().sizes(connection, queue).await? {
            running += sizes.reserved;
        }
    }
    Ok(running)
}

/// Hands the version to the updater.
pub(crate) async fn hand_over(run: &mut PanelUpdate, updater: &PanelUpdater) -> laravel::Result<()> {
    let claim = laravel::str::uuid7();
    let claimed = update!(PanelUpdate::query()
        .filter(PanelUpdate::id.eq(run.id) & PanelUpdate::status.eq(PanelUpdateStatus::Waiting)) {
        status: PanelUpdateStatus::Running,
        step: None::<String>,
        claim_id: Some(claim),
        started_at: laravel::now(),
    })
    .await?;
    if !won(
        claimed,
        PanelUpdate::query().filter(PanelUpdate::id.eq(run.id) & PanelUpdate::claim_id.eq(claim)),
    )
    .await?
    {
        return Ok(());
    }
    *run = PanelUpdate::find_or_fail(run.id).await?;
    let problem = match updater.request(run.to_version.parse()?).await {
        Ok(Answer::Accepted) => return Ok(()),
        Ok(Answer::Refused(reason)) => match reason.as_str() {
            "busy" => "Another update or install runs on this server. Wait for it to finish, then try again.",
            "version" => "The server refused this version. It only installs a release newer than the one that runs.",
            "setup" => "The server has no saved install settings. Update over SSH once, then it works from here.",
            _ => "The server refused the update. Update over SSH instead.",
        },
        // It may still have started: the connection can break after the updater took the request.
        Err(error) => {
            tracing::warn!(%error, "no answer from the panel updater");
            return Ok(());
        }
    };
    end(
        run,
        PanelUpdateStatus::Failed,
        None,
        Ending {
            error: Some(problem),
            ..Ending::default()
        },
    )
    .await?;
    Ok(())
}

/// Every minute: starts what waits, and records what ended. After an update this is already the
/// new release, or the old one again when it failed.
pub async fn follow_up(updater: &PanelUpdater) -> laravel::Result<()> {
    if let Some(mut run) = PanelUpdate::active().await? {
        match run.status {
            PanelUpdateStatus::Waiting if older_than(run.created_at, WAIT_AT_MOST_HOURS.hours()) => {
                let problem = "A deploy or server setup did not finish in time. Nothing was changed.";
                end(
                    &mut run,
                    PanelUpdateStatus::Failed,
                    None,
                    Ending {
                        error: Some(problem),
                        ..Ending::default()
                    },
                )
                .await?;
            }
            PanelUpdateStatus::Waiting => {
                StartPanelUpdate.dispatch().await?;
            }
            PanelUpdateStatus::Unknown => {}
            _ => check_running(&mut run, updater).await?,
        }
    }
    let ended = PanelUpdate::query()
        .filter(PanelUpdate::queues_paused.eq(true))
        .filter(PanelUpdate::status.is_in(PanelUpdateStatus::ENDED) | PanelUpdate::finished_at.is_not_null())
        .get()
        .await?;
    for mut run in ended {
        let_queues_go(&mut run).await?;
    }
    Ok(())
}

async fn check_running(run: &mut PanelUpdate, updater: &PanelUpdater) -> laravel::Result<()> {
    let report = match updater.report().await {
        Ok(report) => report.filter(|report| belongs_to(report, run)),
        // A full disk can leave half a report. The updater can still be at work, and stops before this time.
        Err(error) => {
            tracing::warn!(%error, "could not read the report of the panel updater");
            if run
                .started_at
                .is_none_or(|at| older_than(at, SILENT_AFTER_MINUTES.minutes()))
            {
                let ending = Ending {
                    error: Some(SILENT),
                    ..Ending::default()
                };
                end(run, PanelUpdateStatus::Failed, None, ending).await?;
            }
            return Ok(());
        }
    };
    let Some(report) = report else {
        if run
            .started_at
            .is_none_or(|at| older_than(at, STARTS_WITHIN_MINUTES.minutes()))
        {
            let problem = "The updater on this server did not start. See: journalctl -u 'sokmo-update*'";
            end(
                run,
                PanelUpdateStatus::Failed,
                None,
                Ending {
                    error: Some(problem),
                    ..Ending::default()
                },
            )
            .await?;
        }
        return Ok(());
    };
    let step = Some(report.step.as_str());
    let failed = async |run: &mut PanelUpdate, problem: &str| {
        let ending = Ending {
            step,
            error: Some(problem),
            log: Some(updater.log().await?),
        };
        end(run, PanelUpdateStatus::Failed, None, ending).await
    };
    let written_at = Timestamp::from_second(report.updated_at)?;
    match report.state {
        ReportState::Succeeded => {
            end(run, PanelUpdateStatus::Succeeded, None, Ending::default()).await?;
        }
        ReportState::Failed => {
            failed(run, &stopped(&report)).await?;
        }
        ReportState::Running => {
            if older_than(written_at, SILENT_AFTER_MINUTES.minutes()) {
                failed(run, SILENT).await?;
            } else if older_than(written_at, RECOVERS_WITHIN_MINUTES.minutes())
                && updater.restarted_since(&report).await?
            {
                failed(run, "The server restarted during the update.").await?;
            }
        }
    }
    Ok(())
}

/// A report can be about an older run, for example when the updater never started this one.
fn belongs_to(report: &Report, run: &PanelUpdate) -> bool {
    report.to == run.to_version && run.started_at.is_some_and(|at| report.started_at >= at.as_second() - 5)
}

fn older_than(at: Timestamp, age: impl Into<laravel::time::Span>) -> bool {
    at < laravel::now().minus(age.into()).timestamp()
}

/// How a run ended, for the page and the diary.
#[derive(Default)]
struct Ending<'a> {
    step: Option<&'a str>,
    error: Option<&'a str>,
    log: Option<String>,
}

/// Ends a run once, writes the diary, and lets deploys and setups go on. Returns whether it still
/// had the status in `run`.
async fn end(
    run: &mut PanelUpdate,
    status: PanelUpdateStatus,
    ended_by: Option<&User>,
    ending: Ending<'_>,
) -> laravel::Result<bool> {
    let changed = db::transaction(async |_| {
        let changed = update!(PanelUpdate::query()
            .filter(PanelUpdate::id.eq(run.id) & PanelUpdate::status.eq(run.status)) {
            status,
            step: ending.step,
            error: ending.error,
            log: ending.log.as_deref(),
            finished_at: laravel::now(),
        })
        .await?;
        if changed > 0 {
            record(run, status, ended_by, &ending).await?;
        }
        Ok(changed > 0)
    })
    .await?;
    if changed {
        *run = PanelUpdate::find_or_fail(run.id).await?;
        // follow_up tries again every minute.
        if let Err(error) = let_queues_go(run).await {
            tracing::warn!(%error, "could not resume the queues after a panel update");
        }
    }
    Ok(changed)
}

async fn record(
    run: &PanelUpdate,
    status: PanelUpdateStatus,
    ended_by: Option<&User>,
    ending: &Ending<'_>,
) -> laravel::Result<()> {
    let team_id = Team::query().order_by(Team::id).value(Team::id).await?.or_abort(404)?;
    let starter = match (ended_by, run.user_id) {
        (Some(user), _) => Some(user.clone()),
        (None, Some(id)) => User::find(id).await?,
        (None, None) => None,
    };
    let result = match status {
        PanelUpdateStatus::Succeeded => "succeeded",
        PanelUpdateStatus::Cancelled => "cancelled",
        _ => "failed",
    };
    create!(AuditLog {
        team_id,
        actor_type: if starter.is_some() {
            ActorType::User
        } else {
            ActorType::Sokmo
        },
        actor_name: starter.as_ref().map_or("Sokmo", |user| user.name.as_str()),
        action: "panel.update",
        target: &run.to_version,
        result,
        meta: Some(json!({ "from": run.from_version, "step": ending.step, "reason": ending.error })),
    })
    .await?;
    Ok(())
}

async fn let_queues_go(run: &mut PanelUpdate) -> laravel::Result<()> {
    if !run.queues_paused {
        return Ok(());
    }
    // The job that pauses them can still be at it when a person cancels.
    let late = run.started_at.is_some()
        || run
            .finished_at
            .is_none_or(|at| older_than(at, PAUSES_WITHIN_MINUTES.minutes()));
    let let_go = async || {
        match PanelUpdate::active().await? {
            // A newer update holds them now, and lets them go itself.
            Some(active) => Ok(active.queues_paused),
            None => {
                for queue in HELD_QUEUES {
                    queue_command("queue:continue", queue).await?;
                }
                Ok(late)
            }
        }
    };
    let settled = queues_turn()?.block(TURN_SECONDS.seconds()).get(let_go).await?;
    if settled {
        update!(run { queues_paused: false }).await?;
    }
    Ok(())
}

/// The framework pauses queues through its own commands only.
async fn queue_command(command: &str, queue: &str) -> laravel::Result<()> {
    let program = std::env::current_exe()?;
    Process::new([program.as_os_str(), command.as_ref(), queue.as_ref()])
        .timeout(QUEUE_COMMAND_SECONDS.seconds())
        .run()
        .await?
        .ensure_successful()?;
    Ok(())
}
