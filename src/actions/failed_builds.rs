//! Builds that failed on GitHub. They never reach a deploy, so without this the panel says nothing about them.
//!
//! One row a site: a repeated or late webhook changes nothing, and a newer good build hides it.

use laravel::db;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::jobs::NoteFailedBuild;
use crate::models::{BuildFailure, Site, short_sha};

/// A workflow run that did not succeed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FailedRun {
    pub installation_id: u64,
    /// `owner/name` in lowercase.
    pub repository: String,
    pub branch: String,
    pub sha: String,
    pub message: String,
    /// The workflow's file name under `.github/workflows`.
    pub workflow: String,
    pub run_id: u64,
    pub run_attempt: u64,
    pub reason: BuildFailure,
    pub failed_at: Timestamp,
}

/// Queues a check of the run for each site of the team that deploys from its branch, and returns how many.
pub async fn check(team_id: u64, run: &FailedRun) -> laravel::Result<usize> {
    let sites = Site::for_build()
        .filter(Site::team_id.eq(team_id) & Site::branch.eq(&run.branch))
        .get()
        .await?;
    let mut queued = 0;
    for site in sites {
        if site.repository.to_lowercase() != run.repository || super::server_builds::builds_here(&site) {
            continue;
        }
        NoteFailedBuild {
            site_id: site.id,
            run: run.clone(),
        }
        .dispatch()
        .await?;
        queued += 1;
    }
    Ok(queued)
}

/// Keeps the run as the site's newest failed build, unless a newer one is there already.
pub async fn note(site: &Site, run: &FailedRun) -> laravel::Result<()> {
    let site_id = i64::try_from(site.id)?;
    let (run_id, run_attempt) = (i64::try_from(run.run_id)?, i64::try_from(run.run_attempt)?);
    let FailedRun {
        repository,
        branch,
        sha,
        message,
        reason,
        failed_at,
        ..
    } = run;
    let now = laravel::now().timestamp();
    db::query!(
        "INSERT INTO failed_builds (site_id, github_run_id, github_run_attempt, repository, branch, sha, message,
                                    reason, failed_at, created_at, updated_at)
         VALUES ({site_id}, {run_id}, {run_attempt}, {repository}, {branch}, {sha}, {message},
                 {reason}, {failed_at}, {now}, {now})
         ON CONFLICT (site_id) DO UPDATE SET
            github_run_id = excluded.github_run_id, github_run_attempt = excluded.github_run_attempt,
            repository = excluded.repository, branch = excluded.branch, sha = excluded.sha,
            message = excluded.message, reason = excluded.reason, failed_at = excluded.failed_at,
            updated_at = excluded.updated_at
         WHERE (failed_builds.github_run_id, failed_builds.github_run_attempt)
             < (excluded.github_run_id, excluded.github_run_attempt)"
    )
    .statement()
    .await?;
    Ok(())
}

#[derive(db::FromRow)]
struct OpenRow {
    site_id: Uuid,
    site_name: String,
    repository: String,
    run_id: i64,
    sha: String,
    message: String,
    reason: BuildFailure,
    failed_at: Timestamp,
    live_sha: Option<String>,
    live_unknown: bool,
}

/// A failed build as the site page and Deploys show it.
#[derive(Serialize)]
pub struct OpenFailure {
    site: FailedSite,
    pub(crate) full_sha: String,
    live_full_sha: Option<String>,
    sha: String,
    pub(crate) message: String,
    pub(crate) reason: BuildFailure,
    pub(crate) url: String,
    pub(crate) failed_at: Timestamp,
    /// The commit that is live, which the failed build did not change.
    live_sha: Option<String>,
    live_unknown: bool,
}

#[derive(Serialize)]
struct FailedSite {
    repository: String,
    id: Uuid,
    name: String,
}

/// The failed builds that still count, newest first: the site still deploys from that branch, and no build of
/// the same run or a newer one became a release.
pub async fn open(team_id: u64, project_id: Option<u64>, site_id: Option<u64>) -> laravel::Result<Vec<OpenFailure>> {
    let team_id = i64::try_from(team_id)?;
    let project = project_id.map(i64::try_from).transpose()?;
    let site = site_id.map(i64::try_from).transpose()?;
    let rows: Vec<OpenRow> = db::query!(
        "SELECT sites.public_id AS site_id, sites.name AS site_name, failed.repository, failed.github_run_id AS run_id,
                failed.sha, failed.message, failed.reason, failed.failed_at, live.sha AS live_sha,
                (sites.status NOT IN ('up', 'deploying', 'waiting') AND sites.current_release_id IS NULL) AS live_unknown
         FROM failed_builds AS failed
         JOIN sites ON sites.id = failed.site_id
         LEFT JOIN releases AS live ON live.id = sites.current_release_id
         WHERE sites.team_id = {team_id}
           AND ({project}::bigint IS NULL OR sites.project_id = {project})
           AND ({site}::bigint IS NULL OR sites.id = {site})
           AND sites.builds_on = 'github'
           AND failed.branch = sites.branch AND failed.repository = lower(sites.repository)
           AND NOT EXISTS (
               SELECT 1 FROM releases
               WHERE releases.site_id = failed.site_id AND releases.github_run_id >= failed.github_run_id
           )
         ORDER BY failed.failed_at DESC, failed.id DESC"
    )
    .select_as()
    .await?;
    Ok(rows.into_iter().map(OpenFailure::from).collect())
}

impl From<OpenRow> for OpenFailure {
    fn from(row: OpenRow) -> Self {
        Self {
            url: format!("https://github.com/{}/actions/runs/{}", row.repository, row.run_id),
            site: FailedSite {
                id: row.site_id,
                name: row.site_name,
                repository: row.repository,
            },
            sha: short_sha(&row.sha).to_owned(),
            full_sha: row.sha,
            message: row.message.lines().next().unwrap_or_default().to_owned(),
            reason: row.reason,
            failed_at: row.failed_at,
            live_sha: row.live_sha.as_deref().map(|sha| short_sha(sha).to_owned()),
            live_full_sha: row.live_sha,
            live_unknown: row.live_unknown,
        }
    }
}
