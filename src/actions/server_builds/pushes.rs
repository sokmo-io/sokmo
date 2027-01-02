use laravel::db::{self, FromRow, Json};
use laravel::model::update;
use laravel::time::Timestamp;

use super::{End, Ended, Of, close, of_a_push, tell};
use crate::actions::deployments;
use crate::models::{
    BuildState, BuildsOn, Deployment, DeploymentStatus, NextPush, PushDecision, Release, Runtime, Site, SiteBuild,
    Trigger, newest_of,
};
use crate::services::github::GitHub;

/// How far the clocks of GitHub and of the panel may be apart.
const CLOCKS_APART_SECONDS: i64 = 5 * 60;

// A push arrives.

/// A push to a branch, as GitHub told it.
pub struct Push {
    pub team_id: u64,
    /// GitHub's number of the repository.
    pub repository_id: u64,
    /// `owner/name` in lowercase.
    pub repository: String,
    pub branch: String,
    pub commit: NextPush,
    pub pushed_at: i64,
}

/// What Sokmo decided about a push for one of the sites that use its repository.
pub struct Decided {
    pub site_id: u64,
    pub decision: PushDecision,
}

/// The sites that keep the commit until their server builds it.
pub fn taken(decided: &[Decided]) -> Vec<u64> {
    let taken = decided.iter().filter(|one| one.decision == PushDecision::Taken);
    taken.map(|one| one.site_id).collect()
}

/// Leaves the commit on every site that may build this branch on its server, and says for each site of the
/// repository what was decided.
pub async fn take_push(push: &Push) -> laravel::Result<Vec<Decided>> {
    db::transaction(async |_| {
        let sites = || sites_of(push.team_id, push.repository_id, &push.repository);
        let (mut decided, mut may_take) = (Vec::new(), Vec::new());
        let candidates = sites().select(["id", "branch", "removing_at", "runtime", "builds_on"]);
        for site in candidates.get::<Candidate>().await? {
            match not_for(&site, &push.branch) {
                Some(decision) => decided.push(Decided {
                    site_id: site.id,
                    decision,
                }),
                None => may_take.push(site.id),
            }
        }
        if may_take.is_empty() {
            return Ok(decided);
        }
        // Only these wait for other work on the site.
        let locked = sites().filter(Site::id.is_in(may_take)).order_by(Site::id);
        for row in locked.lock_for_update().into_query().select().await? {
            let site = Candidate::from_row(&row)?;
            let decision = match not_for(&site, &push.branch) {
                Some(changed) => changed,
                None => {
                    // Even on this branch, one unreadable environment must not stop the other sites.
                    let Ok(mut site) = Site::from_row(&row) else {
                        tracing::warn!(site_id = site.id, "could not read the site for a push");
                        decided.push(Decided {
                            site_id: site.id,
                            decision: PushDecision::Unreadable,
                        });
                        continue;
                    };
                    take(&mut site, push).await?
                }
            };
            decided.push(Decided {
                site_id: site.id,
                decision,
            });
        }
        Ok(decided)
    })
    .await
}

/// The same decision for every site of the repository, for a push that left no commit on a branch.
pub async fn turn_away(
    team_id: u64,
    repository_id: u64,
    repository: &str,
    decision: PushDecision,
) -> laravel::Result<Vec<Decided>> {
    let sites = sites_of(team_id, repository_id, repository).pluck(Site::id).await?;
    let decided = sites.into_iter().map(|site_id| Decided { site_id, decision });
    Ok(decided.collect())
}

/// The name can change, and another repository can get it. Reading the code gives the site the new one.
fn sites_of(team_id: u64, repository_id: u64, repository: &str) -> db::Builder {
    let same_name = db::raw!("lower(repository COLLATE \"C\") = {repository}");
    db::table("sites")
        .filter(Site::team_id.eq(team_id))
        .filter(Site::repository_id.eq(repository_id) | (Site::repository_id.is_null() & same_name))
}

#[derive(FromRow)]
struct Candidate {
    id: u64,
    branch: String,
    removing_at: Option<Timestamp>,
    runtime: Runtime,
    builds_on: BuildsOn,
}

/// Why this site does not take a push to the branch, whatever its commit is.
fn not_for(site: &Candidate, branch: &str) -> Option<PushDecision> {
    if site.branch != branch {
        Some(PushDecision::OtherBranch)
    } else if site.removing_at.is_some() {
        Some(PushDecision::Removing)
    } else if site.runtime == Runtime::Unknown {
        Some(PushDecision::SiteUnknown)
    } else if site.builds_on == BuildsOn::Github {
        Some(PushDecision::GithubBuilds)
    } else {
        None
    }
}

/// Leaves the commit on the locked site. A message that an earlier push sent does not take the place of a later one.
async fn take(site: &mut Site, push: &Push) -> laravel::Result<PushDecision> {
    if site.pushed_at.is_some_and(|newest| newest > push.pushed_at) {
        return Ok(PushDecision::Older);
    }
    let known = newest_commit(site).await?;
    // GitHub counts in seconds, and its messages can change places. What the branch had when Sokmo read it
    // can also be newer than a push from before, and so can what went live before the server built the site, and
    // the release that a person chose.
    let same_second = site.pushed_at == Some(push.pushed_at) && known.is_some();
    let known_since = [
        Some(site.builds_since),
        site.head_read_at,
        chosen(site).await?.map(|chosen| chosen.created_at),
    ];
    let known_since = known_since.into_iter().flatten().max().unwrap_or(site.builds_since);
    let unsure = same_second || push.pushed_at <= known_since.as_second() + CLOCKS_APART_SECONDS;
    // The one that waits is told twice. One that ended says nothing about a push after a choice.
    let told_twice = same_second && site.next_push.is_some();
    if unsure
        && known.as_deref() == Some(push.commit.sha.as_str())
        && (told_twice || chosen_before(site, push.pushed_at).await?.is_none())
    {
        return Ok(PushDecision::Known);
    }
    // Pushes that come one after another do not make the first one wait longer.
    let since = site.next_push.as_ref().and_then(|next| next.unsure_since);
    let commit = NextPush {
        unsure_since: unsure.then(|| since.unwrap_or_else(|| laravel::now().timestamp())),
        ..push.commit.clone()
    };
    update!(site {
        next_push: Some(Json(commit)),
        pushed_at: Some(push.pushed_at),
    })
    .await?;
    Ok(PushDecision::Taken)
}

/// The one that waits, or that of the last build.
async fn newest_commit(site: &Site) -> laravel::Result<Option<String>> {
    match &site.next_push {
        Some(push) => Ok(Some(push.0.sha.clone())),
        None => last_commit(site).await,
    }
}

/// Of the newest release of the site's branch that its server built, or that GitHub Actions built and that went live or
/// is on its way. A build that Sokmo stopped, such as after a change of the branch, built nothing.
async fn last_commit(site: &Site) -> laravel::Result<Option<String>> {
    let dropped = SiteBuild::query().filter(SiteBuild::site_id.eq(site.id) & SiteBuild::stopped_by.eq("Sokmo"));
    let deployments = site
        .deployments()
        .filter(Deployment::id.is_not_in(dropped.select_column(SiteBuild::deployment_id)));
    let live = site
        .deployments()
        .filter(deployments::went_live(site) | deployments::is_active());
    newest_of(Release::query(), Release::site_id, site.id)
        .filter(Release::branch.eq(site.branch.as_str()))
        .filter(Release::id.is_in(deployments.select_column(Deployment::release_id)))
        .filter(Release::built_here.eq(true) | Release::id.is_in(live.select_column(Deployment::release_id)))
        .value(Release::sha)
        .await
}

/// Only what a push needs. The commands of a deploy are encrypted, and one that cannot be read must not stop the push of
/// another site.
#[derive(FromRow)]
struct Chosen {
    id: u64,
    release_id: u64,
    trigger: Trigger,
    created_at: Timestamp,
}

/// The newest deploy, when somebody chose a release for it that was there already. Found the way of [`newest_of`].
async fn chosen(site: &Site) -> laravel::Result<Option<Chosen>> {
    let newest = db::table("deployments")
        .filter(Deployment::site_id.between(site.id, site.id))
        .order_by(Deployment::site_id.desc())
        .order_by(Deployment::id.desc())
        .select(["id", "release_id", "trigger", "created_at"]);
    let Some(newest) = newest.first::<Chosen>().await? else {
        return Ok(None);
    };
    let built = SiteBuild::query().filter(SiteBuild::deployment_id.eq(newest.id));
    let chosen = newest.trigger != Trigger::Push && !built.exists().await?;
    Ok(chosen.then_some(newest))
}

/// [`chosen`], when that was before this push. A message that comes late or twice has the time of a push from before
/// the choice.
async fn chosen_before(site: &Site, pushed_at: i64) -> laravel::Result<Option<Chosen>> {
    let chosen = chosen(site).await?;
    Ok(chosen.filter(|chosen| pushed_at > chosen.created_at.as_second()))
}

/// Whether this commit was live on the site at some time.
async fn was_live(site: &Site, sha: &str) -> laravel::Result<bool> {
    let releases = site.releases().filter(Release::sha.eq(sha));
    site.deployments()
        .filter(Deployment::release_id.is_in(releases.select_column(Release::id)))
        .filter(deployments::went_live(site))
        .exists()
        .await
}

/// The branch itself says which commit is the newest. Until GitHub answers, none of them is built.
pub(super) async fn ask_branch(site: &Site) -> laravel::Result<()> {
    let head = match laravel::resolve::<GitHub>().await?.branch_head(site).await {
        Ok(head) => head,
        Err(error) => {
            tracing::warn!(site_id = site.id, %error, "could not ask which push is newer");
            return Ok(());
        }
    };
    let ended = db::transaction(async |_| {
        let mut now = Site::for_build().lock_for_update().find_or_fail(site.id).await?;
        // Something else came while GitHub answered.
        if (&now.next_push, now.pushed_at, &now.branch) != (&site.next_push, site.pushed_at, &site.branch) {
            return Ok(None);
        }
        let read = Some(laravel::now().timestamp());
        let Some(head) = head else {
            // The branch is gone. The push that waits for its turn can be older than the one that is forgotten here,
            // and so can one that a busy server sends back.
            update!(now {
                next_push: None::<Json<NextPush>>,
                head_read_at: read,
                builds_since: laravel::now(),
            })
            .await?;
            return Box::pin(drop_waiting(now.id)).await;
        };
        // GitHub Actions can have built the live one.
        let live = match now.current_release_id {
            Some(live) => Some(Release::find_or_fail(live).await?.sha),
            None => None,
        };
        let is_live = live.as_ref() == Some(&head.sha);
        let active = now.deployments().filter(deployments::is_active()).first().await?;
        let chosen_first = match now.pushed_at {
            Some(at) => chosen_before(&now, at).await?,
            None => None,
        };
        let wanted = match (chosen_first, active) {
            (Some(chosen), Some(_)) => {
                if Release::find_or_fail(chosen.release_id).await?.sha == head.sha {
                    // It goes live already. That can fail, so GitHub is asked again afterwards.
                    return Ok(None);
                }
                true
            }
            (Some(_), None) => !is_live,
            // Somebody left this commit after its push.
            (None, _) if chosen(&now).await?.is_some() && was_live(&now, &head.sha).await? => false,
            // What is on its way would replace the live one, and then the branch has to come after it.
            (None, active) => {
                let leaves = match active {
                    Some(deployment) => of_a_push(&deployment) || SiteBuild::of(deployment.id).await?.is_some(),
                    None => false,
                };
                last_commit(&now).await?.as_ref() != Some(&head.sha) && (leaves || !is_live)
            }
        };
        update!(now {
            next_push: wanted.then_some(Json(head)),
            head_read_at: read,
        })
        .await?;
        Ok(None)
    })
    .await?;
    if let Some(ended) = &ended {
        Box::pin(tell(ended)).await;
    }
    Ok(())
}

pub(super) async fn waiting_push(site_id: u64) -> laravel::Result<Option<(Deployment, SiteBuild)>> {
    let waiting = SiteBuild::query()
        .filter(SiteBuild::site_id.is_in(Site::work_ids()))
        .filter(SiteBuild::site_id.eq(site_id) & SiteBuild::state.eq(BuildState::Waiting))
        .lock_for_update()
        .first()
        .await?;
    let Some(build) = waiting else { return Ok(None) };
    let deployment = Deployment::find_or_fail(build.deployment_id).await?;
    let known = deployment.status != DeploymentStatus::Unknown;
    Ok((known && of_a_push(&deployment)).then_some((deployment, build)))
}

/// Ends the push that waits, in the transaction that gives the site another branch or place. The site is locked, and
/// the caller calls [`tell`] afterwards.
pub async fn drop_waiting(site_id: u64) -> laravel::Result<Option<Ended>> {
    match waiting_push(site_id).await? {
        Some((_, build)) => close(build.id, Of::Waiting, End::Stopped("Sokmo".to_owned())).await,
        None => Ok(None),
    }
}
