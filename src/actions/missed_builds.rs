//! Builds that GitHub finished, but whose message never came: the panel was away, or the message was lost on its
//! way. GitHub does not send it again by itself, so the panel asks.
//!
//! What it finds goes the same way as a message. The run and its attempt make sure that a build is deployed once,
//! also when the message still comes.

use std::collections::BTreeMap;

use laravel::time::{Dates, Timestamp, ToSpan};
use laravel::{cache, db};
use serde::{Deserialize, Serialize};
use sokmo_github::webhook::WorkflowRun;

use crate::actions::deployments::{FoundBuild, check_set_up};
use crate::actions::server_builds::builds_here;
use crate::jobs::{DeployWorkflowRun, LookForBuilds};
use crate::models::{GitHubApp, Site, SiteMove};
use crate::services::github::{Builds, GitHub, Repository, RunBuild};

/// Two questions each, for pushes and for runs that a person started: 1,080 an hour with six checks. GitHub
/// allows an installation 5,000, and deploys need them too.
const BRANCHES_A_CHECK: usize = 90;
/// Then the check stops, before the queue ends its job in the middle of a repository.
const SECONDS_A_CHECK: i64 = 150;
/// A build that waited longer is no surprise that anybody wants.
const DAYS: i64 = 7;
/// The message normally comes within seconds. It goes first, because the Diary then does not say that it was missed.
const MESSAGE_MINUTES: i64 = 2;
/// Questions about the runs of one branch. What is no build is remembered, so the next check asks for others.
const RUNS_A_BRANCH: usize = 5;
/// For as long as GitHub lists the run here, or a busy branch starts again with the same ones.
const REMEMBER_DAYS: i64 = DAYS;
/// The branch can get a commit back.
const REMEMBER_HOURS: i64 = 6;
/// GitHub is away, or refuses the panel: the next check asks again.
const ERRORS_IN_A_ROW: usize = 3;

fn remembered(run_id: u64, attempt: u64) -> String {
    format!("missed-builds:run:{run_id}:{attempt}")
}

/// What this run made is gone or another one now. The next check asks again, and does not stop at it.
pub async fn forget(site: &Site, run_id: u64, attempt: u64) -> laravel::Result<()> {
    // A release that nobody deployed can never go live without its build, and would hide the build before it.
    db::transaction(async |_| {
        let site = Site::for_work().filter(Site::id.eq(site.id)).lock_for_update();
        let Some(site) = site.first().await? else { return Ok(()) };
        let (site, run) = (site.id.cast_signed(), run_id.cast_signed());
        db::query!(
            "DELETE FROM releases r WHERE r.site_id = {site} AND r.github_run_id = {run}
                AND NOT EXISTS (SELECT 1 FROM deployments d WHERE d.release_id = r.id)
                AND NOT EXISTS (SELECT 1 FROM sites s WHERE s.current_release_id = r.id)"
        )
        .statement()
        .await?;
        Ok(())
    })
    .await?;
    cache::forget(&remembered(run_id, attempt)).await?;
    Ok(())
}

/// One job a team, so that a slow answer for one holds up nobody else.
pub async fn look_everywhere() -> laravel::Result<()> {
    let apps = GitHubApp::query()
        .filter(GitHubApp::installation_id.is_not_null())
        .get()
        .await?;
    for app in apps {
        LookForBuilds { app }.dispatch().await?;
    }
    Ok(())
}

pub async fn look(github: &GitHub, app: &GitHubApp) -> laravel::Result<()> {
    let sites = Site::for_build()
        .filter(Site::team_id.eq(app.team_id) & Site::id.is_not_in(SiteMove::sites()))
        .get()
        .await?;
    let sites: Vec<_> = sites
        .into_iter()
        .filter(|site| !site.removing() && !builds_here(site) && check_set_up(site).is_ok())
        .collect();
    if sites.is_empty() {
        return Ok(());
    }
    let began = laravel::now().timestamp();
    let Some(builds) = github.builds(app).await? else {
        return Ok(());
    };
    let mut branches = BTreeMap::<String, (Repository, String, Vec<Site>)>::new();
    for site in sites {
        if let Some(repository) = builds.repository_of(&site).await? {
            let key = format!("{} {}", repository.name.to_string().to_lowercase(), site.branch);
            let of_branch = (repository, site.branch.clone(), Vec::new());
            branches.entry(key).or_insert(of_branch).2.push(site);
        }
    }
    let last_key = format!("missed-builds:last:{}", app.id);
    let last: Option<String> = cache::get(&last_key).await?;
    let branches = after(branches.into_iter().collect(), last.as_deref());

    let mut errors = 0;
    for (key, (repository, branch, sites)) in branches.into_iter().take(BRANCHES_A_CHECK) {
        let now = laravel::now().timestamp();
        if now > began.plus(SECONDS_A_CHECK.seconds()) {
            break;
        }
        // Before the question, so that a check which ends here goes on behind it.
        cache::put(&last_key, &key, 1.days()).await?;
        match look_at_branch(&builds, &repository, &branch, sites, now).await {
            Ok(()) => errors = 0,
            Err(error) => {
                tracing::warn!(repository = %repository.name, branch, %error, "could not ask GitHub for builds");
                errors += 1;
                if errors == ERRORS_IN_A_ROW {
                    break;
                }
            }
        }
    }
    Ok(())
}

/// The branches in the order of this check: it goes on where the one before ended.
fn after<T>(mut branches: Vec<(String, T)>, last: Option<&str>) -> Vec<(String, T)> {
    let behind = branches.partition_point(|(name, _)| last.is_some_and(|last| name.as_str() <= last));
    let count = branches.len().max(1);
    branches.rotate_left(behind % count);
    branches
}

async fn look_at_branch(
    builds: &Builds<'_>,
    repository: &Repository,
    branch: &str,
    sites: Vec<Site>,
    now: Timestamp,
) -> laravel::Result<()> {
    let mut asked = 0;
    let mut newest: Option<Candidate> = None;
    // Builds can end in another order than their pushes came. Behind a build only a newer push counts.
    let mut push = 0;
    for run in builds.runs(repository, branch, now.minus(DAYS.days())).await? {
        if run.id <= push {
            continue;
        }
        // What an attempt uploaded stays the same, so one question is enough for the checks to come.
        let attempt = run.run_attempt.unwrap_or(1);
        let key = remembered(run.id, attempt);
        let made = match cache::get::<Made>(&key).await? {
            Some(made) => made,
            None if asked == RUNS_A_BRANCH => break,
            None => {
                asked += 1;
                let artifact = match builds.artifact(repository, &run).await? {
                    RunBuild::Ready(artifact) => Some(artifact),
                    RunBuild::None => None,
                    // The list and the run are not from the same moment. The next check asks again.
                    RunBuild::StartedAgain | RunBuild::NotYet | RunBuild::NotOnBranch => continue,
                };
                let made = Made(artifact.as_ref().and_then(|artifact| {
                    Some(FoundBuild {
                        artifact_id: artifact.id,
                        made_at: artifact.created_at.as_deref()?.parse().ok()?,
                    })
                }));
                cache::put(&key, &made, REMEMBER_DAYS.days()).await?;
                made
            }
        };
        let Made(Some(build)) = made else {
            continue;
        };
        let wanting = wanting(&sites, build, run.id, branch).await?;
        if wanting.is_empty() {
            push = run.id;
            continue;
        }
        let not_for_sites = format!("missed-builds:no-build:{}", build.artifact_id);
        if cache::get::<bool>(&not_for_sites).await?.is_some() {
            continue;
        }
        // A person started this run again, so they want it, also when a newer push is live.
        let again = attempt > 1;
        let sites: Vec<_> = wanting
            .into_iter()
            .filter(|(_, newer_push)| again || !newer_push)
            .map(|(site, _)| site)
            .collect();
        // Too late for every site, or a tag with the name of the branch.
        if sites.is_empty() || !builds.on_branch(repository, branch, &run.head_sha).await? {
            cache::put(&not_for_sites, true, REMEMBER_HOURS.hours()).await?;
            continue;
        }
        push = run.id;
        newest = Some(Candidate { build, run, sites });
        if again {
            break;
        }
    }
    match newest {
        Some(newest) => newest.deploy(builds.installation_id, branch, now).await,
        None => Ok(()),
    }
}

/// The build that a run uploaded, if it did.
#[derive(Clone, Copy, Serialize, Deserialize)]
struct Made(Option<FoundBuild>);

struct Candidate {
    build: FoundBuild,
    run: WorkflowRun,
    sites: Vec<Site>,
}

impl Candidate {
    async fn deploy(self, installation_id: u64, branch: &str, now: Timestamp) -> laravel::Result<()> {
        let run = self.run;
        let finished = run.updated_at.as_deref().and_then(|at| at.parse::<Timestamp>().ok());
        if finished.is_some_and(|at| at > now.minus(MESSAGE_MINUTES.minutes())) {
            return Ok(());
        }
        for site in self.sites {
            tracing::info!(site_id = site.id, run_id = run.id, "found a build that did not go live");
            DeployWorkflowRun {
                site_id: site.id,
                sha: run.head_sha.to_lowercase(),
                run_id: run.id,
                run_attempt: Some(run.run_attempt.unwrap_or(1)),
                started_at: run.run_started_at.as_deref().and_then(|at| at.parse().ok()),
                received_at: Some(finished.unwrap_or(self.build.made_at)),
                installation_id,
                message: run.head_commit.as_ref().map(|c| c.message.clone()).unwrap_or_default(),
                branch: Some(branch.to_owned()),
                found: Some(self.build),
            }
            .dispatch()
            .await?;
        }
        Ok(())
    }
}

/// The sites that may want this build, and whether each has one of a newer push already.
async fn wanting(sites: &[Site], build: FoundBuild, run_id: u64, branch: &str) -> laravel::Result<Vec<(Site, bool)>> {
    let sites: Vec<_> = sites.iter().filter(|site| build.made_at > site.builds_since).collect();
    if sites.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<_> = sites.iter().map(|site| site.id.to_string()).collect();
    let ids = format!("{{{}}}", ids.join(","));
    let (artifact, run) = (build.artifact_id.cast_signed(), run_id.cast_signed());
    // Known: this build, a newer one of the same or a newer push, or an older push that a person built again later.
    let has: Vec<(i64, bool, bool)> = db::query!(
        "SELECT r.site_id,
                COALESCE(bool_or(r.github_artifact_id = {artifact}
                    OR r.github_run_id >= {run} AND COALESCE(r.github_artifact_id > {artifact}, TRUE)
                    OR r.github_artifact_id > {artifact} AND EXISTS (
                        SELECT 1 FROM deployments d WHERE d.release_id = r.id AND d.github_run_attempt > 1
                    )), FALSE),
                COALESCE(bool_or(r.github_run_id > {run}), FALSE)
         FROM releases r
         WHERE r.site_id = ANY({ids}::bigint[]) AND (r.branch = {branch} OR r.branch IS NULL)
         GROUP BY r.site_id"
    )
    .select_as()
    .await?;
    let has: BTreeMap<u64, (bool, bool)> = has
        .into_iter()
        .map(|(site, known, newer_push)| (site.cast_unsigned(), (known, newer_push)))
        .collect();
    Ok(sites
        .into_iter()
        .filter_map(|site| {
            let (known, newer_push) = has.get(&site.id).copied().unwrap_or_default();
            (!known).then(|| (site.clone(), newer_push))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_goes_on_where_the_one_before_ended() {
        let order = |last| {
            let names = ["a", "b", "d"].map(|name| (name.to_owned(), ()));
            after(names.into(), last)
                .into_iter()
                .map(|(name, ())| name)
                .collect::<String>()
        };
        assert_eq!([order(None), order(Some("a")), order(Some("c"))], ["abd", "bda", "dab"]);
        // The last one, and one that is gone.
        assert_eq!([order(Some("d")), order(Some("z"))], ["abd", "abd"]);
        assert!(after(Vec::<(String, ())>::new(), Some("a")).is_empty());
    }
}
