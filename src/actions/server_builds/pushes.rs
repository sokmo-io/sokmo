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
use crate::services::github::clock::MOST_APART;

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
    let chosen = chosen(site).await?;
    // GitHub counts in seconds, and its messages can change places. What the branch had when Sokmo read it
    // can also be newer than a push from before, and so can what went live before the server built the site, and
    // the release that a person chose.
    let same_second = site.pushed_at == Some(push.pushed_at) && known.is_some();
    let known_since = [Some(site.builds_since), site.head_read_at, chosen];
    let known_since = known_since.into_iter().flatten().max().unwrap_or(site.builds_since);
    let unsure = same_second || push.pushed_at <= known_since.as_second() + MOST_APART;
    // The one that waits is told twice. One that ended says nothing about a push after a choice.
    let told_twice = same_second && site.next_push.is_some();
    // Nobody knows yet how far the clocks are apart, so GitHub is asked about each push that can be one.
    let perhaps_after = chosen.is_some_and(|chosen| came_after(push.pushed_at, chosen, -MOST_APART));
    if unsure && known.as_deref() == Some(push.commit.sha.as_str()) && (told_twice || !perhaps_after) {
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
/// is on its way. A build that Sokmo stopped, such as after a change of the branch, built nothing. One that is
/// [`from_before`] says nothing about a push that came since then.
async fn last_commit(site: &Site) -> laravel::Result<Option<String>> {
    let dropped = SiteBuild::query().filter(SiteBuild::site_id.eq(site.id) & SiteBuild::stopped_by.eq("Sokmo"));
    let deployments = site
        .deployments()
        .filter(Deployment::id.is_not_in(dropped.select_column(SiteBuild::deployment_id)));
    let live = site
        .deployments()
        .filter(deployments::went_live(site) | deployments::is_active());
    let newest = newest_of(Release::query(), Release::site_id, site.id)
        .filter(Release::branch.eq(site.branch.as_str()))
        .filter(Release::id.is_in(deployments.select_column(Deployment::release_id)))
        .filter(Release::built_here.eq(true) | Release::id.is_in(live.select_column(Deployment::release_id)))
        .first()
        .await?;
    match newest {
        Some(newest) if !from_before(site, newest.id).await? => Ok(Some(newest.sha)),
        _ => Ok(None),
    }
}

/// Whether this release was on its way when the site got the branch or the place for its builds that it has now, and did
/// not go live since. A busy server ends such a build, and it can fail. One that still waited in line then is as new as
/// any other.
async fn from_before(site: &Site, release_id: u64) -> laravel::Result<bool> {
    let in_line = SiteBuild::query()
        .filter(SiteBuild::site_id.eq(site.id))
        .filter(SiteBuild::sent_at.is_null() | SiteBuild::sent_at.ge(site.builds_since));
    site.deployments()
        .filter(Deployment::release_id.eq(release_id) & Deployment::created_at.lt(site.builds_since))
        .filter(Deployment::id.is_not_in(in_line.select_column(SiteBuild::deployment_id)))
        .filter(Deployment::finished_at.is_null() | Deployment::finished_at.ge(site.builds_since))
        .filter(Deployment::status.ne(DeploymentStatus::Succeeded))
        .exists()
        .await
}

/// Only what a push needs. The commands of a deploy are encrypted, and one that cannot be read must not stop the push of
/// another site.
#[derive(FromRow)]
struct Newest {
    id: u64,
    trigger: Trigger,
    created_at: Timestamp,
}

/// When somebody chose a release that was there already, if the newest deploy is that one. Found the way of
/// [`newest_of`].
async fn chosen(site: &Site) -> laravel::Result<Option<Timestamp>> {
    let newest = db::table("deployments")
        .filter(Deployment::site_id.between(site.id, site.id))
        .order_by(Deployment::site_id.desc())
        .order_by(Deployment::id.desc())
        .select(["id", "trigger", "created_at"]);
    let Some(newest) = newest.first::<Newest>().await? else {
        return Ok(None);
    };
    let built = SiteBuild::query().filter(SiteBuild::deployment_id.eq(newest.id));
    let chosen = newest.trigger != Trigger::Push && !built.exists().await?;
    Ok(chosen.then_some(newest.created_at))
}

/// Whether a push surely came after a choice. A message that comes late or twice has the time of a push from before it.
/// The push has GitHub's time, whose clock is at most this many seconds ahead of ours.
fn came_after(pushed_at: i64, chosen: Timestamp, most_ahead: i64) -> bool {
    pushed_at > chosen.as_second() + most_ahead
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
    let head = match laravel::resolve::<GitHub>().await?.branch_head_and_clock(site).await {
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
        let Some((head, most_ahead)) = head else {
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
        let next_push = match wanted(&now, &head.sha, most_ahead).await? {
            Wanted::AskAgain => return Ok(None),
            Wanted::Yes => Some(Json(head)),
            Wanted::No => None,
        };
        update!(now {
            next_push,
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

/// Whether the newest commit of the branch has to be built.
enum Wanted {
    Yes,
    No,
    /// It goes live already. That can fail, so GitHub is asked again afterwards.
    AskAgain,
}

async fn wanted(site: &Site, head: &str, most_ahead: i64) -> laravel::Result<Wanted> {
    // GitHub Actions can have built the live one.
    let is_live = match site.current_release_id {
        Some(live) => Release::find_or_fail(live).await?.sha == head,
        None => false,
    };
    let chosen = chosen(site).await?;
    let after_choice = chosen
        .zip(site.pushed_at)
        .is_some_and(|(chosen, pushed_at)| came_after(pushed_at, chosen, most_ahead));
    let active = site.deployments().filter(deployments::is_active()).first().await?;
    if let Some(active) = &active
        && (after_choice || from_before(site, active.release_id).await?)
        && Release::find_or_fail(active.release_id).await?.sha == head
    {
        return Ok(Wanted::AskAgain);
    }
    let wanted = if after_choice {
        active.is_some() || !is_live
    } else if chosen.is_some() && was_live(site, head).await? {
        // Somebody left this commit after its push.
        false
    } else {
        // What is on its way would replace the live one, and then the branch has to come after it.
        let leaves = match active {
            Some(deployment) => of_a_push(&deployment) || SiteBuild::of(deployment.id).await?.is_some(),
            None => false,
        };
        last_commit(site).await?.as_deref() != Some(head) && (leaves || !is_live)
    };
    Ok(if wanted { Wanted::Yes } else { Wanted::No })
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

#[cfg(test)]
mod tests {
    use super::*;

    use crate::services::github::clock::most_ahead;

    fn at(time: &str) -> Timestamp {
        format!("2027-01-03T{time}Z").parse().unwrap()
    }

    /// Somebody chose a release at twelve. GitHub's answer has the time that its clock had when it wrote that.
    #[test]
    fn a_push_comes_after_a_choice_only_when_that_is_sure() {
        let chosen = at("12:00:00.4");
        for (pushed, asked, date, after) in [
            // Nobody knows the difference, so the times count as they are.
            ("11:59:59", "12:00:10", None, false),
            ("12:00:00", "12:00:10", None, false),
            ("12:00:01", "12:00:10", None, true),
            ("11:54:59", "12:00:10", Some("09:00:00"), false),
            // The clock of GitHub is two minutes ahead. A second before the choice, and two after it.
            ("12:01:59", "12:00:10", Some("12:02:10"), false),
            ("12:02:02", "12:00:10", Some("12:02:10"), true),
            // The same push from before, and the answer took twenty seconds.
            ("12:01:59", "12:00:10", Some("12:02:30"), false),
            ("12:02:02", "12:00:10", Some("12:02:30"), false),
            // Almost five minutes ahead, and the answer took five seconds.
            ("12:03:55", "12:00:10", Some("12:05:10"), false),
            // Ours is half a minute ahead.
            ("11:59:40", "12:00:11", Some("11:59:41"), true),
            ("11:59:29", "12:00:11", Some("11:59:41"), false),
        ] {
            let date = date.map(|time| format!("Sun, 03 Jan 2027 {time} GMT"));
            let most = most_ahead(at(asked), date.as_deref());
            assert_eq!(
                came_after(at(pushed).as_second(), chosen, most),
                after,
                "{pushed} {asked} {date:?}"
            );
        }
    }
}
