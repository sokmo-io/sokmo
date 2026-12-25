//! Builds that GitHub finished, but whose message never came: the panel was away, or the message was lost on its
//! way. GitHub does not send it again by itself, so the panel asks.
//!
//! What it finds goes the same way as a message. The run and its attempt make sure that a build is deployed once,
//! also when the message still comes.

use std::collections::BTreeMap;

use laravel::time::{Dates, Timestamp, ToSpan};
use laravel::{cache, db};
use sokmo_github::webhook::WorkflowRun;
use sokmo_github::{Artifact, ArtifactRun};

use crate::actions::deployments::{FoundBuild, check_set_up};
use crate::jobs::{DeployWorkflowRun, LookForBuilds};
use crate::models::{GitHubApp, Site};
use crate::services::github::{Builds, Found, GitHub};

/// One question each. GitHub allows an installation 5,000 an hour, and deploys need them too.
const REPOSITORIES_A_CHECK: usize = 90;
/// Then the check stops, before the queue ends its job in the middle of a repository.
const SECONDS_A_CHECK: i64 = 150;
/// A build that waited longer is no surprise that anybody wants.
const DAYS: i64 = 7;
/// The message normally comes within seconds. It goes first, because the Diary then does not say that it was missed.
const MESSAGE_MINUTES: i64 = 2;
/// Questions about the runs of one branch. What is no build is remembered, so the next check asks for others.
const RUNS_A_BRANCH: usize = 5;
const REMEMBER_HOURS: i64 = 6;
/// GitHub is away, or refuses the panel: the next check asks again.
const ERRORS_IN_A_ROW: usize = 3;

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
    let sites = Site::query().filter(Site::team_id.eq(app.team_id)).get().await?;
    let mut repositories = BTreeMap::<String, Vec<Site>>::new();
    for site in sites {
        if !site.removing() && check_set_up(&site).is_ok() {
            repositories
                .entry(site.repository.to_lowercase())
                .or_default()
                .push(site);
        }
    }
    if repositories.is_empty() {
        return Ok(());
    }
    let last_key = format!("missed-builds:last:{}", app.id);
    let last: Option<String> = cache::get(&last_key).await?;
    let repositories = after(repositories.into_iter().collect(), last.as_deref());
    let began = laravel::now().timestamp();

    let Some(builds) = github.builds(app).await? else {
        return Ok(());
    };
    let mut errors = 0;
    for (repository, sites) in repositories.into_iter().take(REPOSITORIES_A_CHECK) {
        let now = laravel::now().timestamp();
        if now > began.plus(SECONDS_A_CHECK.seconds()) {
            break;
        }
        // Before the question, so that a check which ends here goes on behind it.
        cache::put(&last_key, &repository, 1.days()).await?;
        match look_at(&builds, &repository, sites, now).await {
            Ok(()) => errors = 0,
            Err(error) => {
                tracing::warn!(repository, %error, "could not ask GitHub for builds");
                errors += 1;
                if errors == ERRORS_IN_A_ROW {
                    break;
                }
            }
        }
    }
    Ok(())
}

/// The repositories in the order of this check: it goes on where the one before ended.
fn after<T>(mut repositories: Vec<(String, T)>, last: Option<&str>) -> Vec<(String, T)> {
    let behind = repositories.partition_point(|(name, _)| last.is_some_and(|last| name.as_str() <= last));
    let count = repositories.len().max(1);
    repositories.rotate_left(behind % count);
    repositories
}

async fn look_at(builds: &Builds<'_>, repository: &str, sites: Vec<Site>, now: Timestamp) -> laravel::Result<()> {
    let Some(artifacts) = builds.artifacts(repository).await? else {
        return Ok(());
    };
    let mut branches = BTreeMap::<String, Vec<Site>>::new();
    for site in sites {
        branches.entry(site.branch.clone()).or_default().push(site);
    }
    for (branch, sites) in branches {
        look_at_branch(builds, repository, &artifacts, &branch, sites, now).await?;
    }
    Ok(())
}

async fn look_at_branch(
    builds: &Builds<'_>,
    repository: &str,
    artifacts: &[Artifact],
    branch: &str,
    sites: Vec<Site>,
    now: Timestamp,
) -> laravel::Result<()> {
    let mut asked = 0;
    let mut newest: Option<Candidate> = None;
    // Builds can end in another order than their pushes came. Behind a build only a newer push counts.
    let mut push = 0;
    for artifact in builds.of_branch(artifacts, branch) {
        let (Some(of), Some(made_at)) = (&artifact.workflow_run, made_at(&artifact)) else {
            continue;
        };
        if made_at < now.minus(DAYS.days()) {
            break;
        }
        if of.id <= push {
            continue;
        }
        let wanting = wanting(&sites, &artifact, of, made_at, branch).await?;
        if wanting.is_empty() {
            push = of.id;
            continue;
        }
        let no_build = format!("missed-builds:no-build:{}", artifact.id);
        if cache::get::<bool>(&no_build).await?.is_some() {
            continue;
        }
        if asked == RUNS_A_BRANCH {
            break;
        }
        asked += 1;
        let run = match builds.run(repository, &artifact, branch).await? {
            Found::NotFinished => return Ok(()),
            Found::NotForSites => {
                cache::put(&no_build, true, REMEMBER_HOURS.hours()).await?;
                continue;
            }
            Found::Run(run) => run,
        };
        push = of.id;
        // A person started this run again, so they want it, also when a newer push is live.
        let again = run.run_attempt.is_some_and(|attempt| attempt > 1);
        let sites: Vec<_> = wanting
            .into_iter()
            .filter(|(_, newer_push)| again || !newer_push)
            .map(|(site, _)| site)
            .collect();
        if sites.is_empty() {
            // Too late for every site. A run that is started again makes another artifact.
            cache::put(&no_build, true, REMEMBER_HOURS.hours()).await?;
            continue;
        }
        newest = Some(Candidate {
            build: FoundBuild {
                artifact_id: artifact.id,
                made_at,
            },
            run,
            sites,
        });
        if again {
            break;
        }
    }
    match newest {
        Some(newest) => newest.deploy(builds.installation_id, branch, now).await,
        None => Ok(()),
    }
}

struct Candidate {
    build: FoundBuild,
    run: Box<WorkflowRun>,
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
                site,
                sha: run.head_sha.to_lowercase(),
                run_id: run.id,
                run_attempt: Some(run.run_attempt.unwrap_or(1)),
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

fn made_at(artifact: &Artifact) -> Option<Timestamp> {
    artifact.created_at.as_deref()?.parse().ok()
}

/// The sites that may want this build, and whether each has one of a newer push already.
async fn wanting(
    sites: &[Site],
    artifact: &Artifact,
    run: &ArtifactRun,
    made_at: Timestamp,
    branch: &str,
) -> laravel::Result<Vec<(Site, bool)>> {
    let sites: Vec<_> = sites.iter().filter(|site| made_at > site.builds_since).collect();
    if sites.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<_> = sites.iter().map(|site| site.id.to_string()).collect();
    let ids = format!("{{{}}}", ids.join(","));
    let (artifact, run) = (artifact.id.cast_signed(), run.id.cast_signed());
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
