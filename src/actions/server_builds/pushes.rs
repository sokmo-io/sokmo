use laravel::db::{self, Json};
use laravel::model::update;

use super::{End, Ended, Of, close, of_a_push, tell};
use crate::actions::deployments;
use crate::models::{
    BuildState, BuildsOn, Deployment, DeploymentStatus, NextPush, Release, Site, SiteBuild, newest_of,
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

/// Leaves the commit on every site that builds this branch on its server, and returns those sites. A message
/// that an earlier push sent does not take the place of a later one.
pub async fn take_push(push: &Push) -> laravel::Result<Vec<u64>> {
    db::transaction(async |_| {
        let sites = Site::for_work()
            .filter(Site::team_id.eq(push.team_id) & Site::branch.eq(&push.branch))
            .filter(Site::builds_on.eq(BuildsOn::Server) & Site::removing_at.is_null())
            .order_by(Site::id)
            .lock_for_update()
            .get()
            .await?;
        let mut taken = Vec::new();
        for mut site in sites {
            let late = site.pushed_at.is_some_and(|newest| newest > push.pushed_at);
            // The name can change, and another repository can get it. Reading the code gives the site the new one.
            let its_own = match site.repository_id {
                Some(id) => id == push.repository_id,
                None => site.repository.to_lowercase() == push.repository,
            };
            if late || !its_own {
                continue;
            }
            let known = newest_commit(&site).await?;
            // GitHub counts in seconds, and its messages can change places. What the branch had when Sokmo read it
            // can also be newer than a push from before, and so can what went live before the server built the site, and
            // the release that a person chose.
            let same_second = site.pushed_at == Some(push.pushed_at) && known.is_some();
            let known_since = [
                Some(site.builds_since),
                site.head_read_at,
                chosen(&site).await?.map(|chosen| chosen.created_at),
            ];
            let known_since = known_since.into_iter().flatten().max().unwrap_or(site.builds_since);
            let unsure = same_second || push.pushed_at <= known_since.as_second() + CLOCKS_APART_SECONDS;
            // The one that waits is told twice. One that ended says nothing about a push after a choice.
            let told_twice = same_second && site.next_push.is_some();
            if unsure
                && known.as_deref() == Some(push.commit.sha.as_str())
                && (told_twice || chosen_before(&site, push.pushed_at).await?.is_none())
            {
                continue;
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
            taken.push(site.id);
        }
        Ok(taken)
    })
    .await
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

/// The newest deploy, when somebody chose a release for it that was there already.
async fn chosen(site: &Site) -> laravel::Result<Option<Deployment>> {
    let newest = newest_of(Deployment::query(), Deployment::site_id, site.id);
    let Some(newest) = newest.first().await? else {
        return Ok(None);
    };
    let chosen = !of_a_push(&newest) && SiteBuild::of(newest.id).await?.is_none();
    Ok(chosen.then_some(newest))
}

/// [`chosen`], when that was before this push. A message that comes late or twice has the time of a push from before
/// the choice.
async fn chosen_before(site: &Site, pushed_at: i64) -> laravel::Result<Option<Deployment>> {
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
        let mut now = Site::for_work().lock_for_update().find_or_fail(site.id).await?;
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

pub(super) fn waiting() -> db::Builder<Site> {
    SiteBuild::waiting_pushes().filter(Site::known_runtime())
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
