//! What happened to the last pushes to the repository of a site, for a person who misses a deploy.
//!
//! [`take_push`](super::server_builds::take_push) decides. This only remembers it, and nothing waits for it: a failure
//! here is logged, and the deploy goes on. What came of a push that was taken is not saved. It follows from the
//! releases and the push that waits on the site.

use laravel::db;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use super::deployments::{check_build_place, check_set_up};
use super::server_builds::{Decided, builds_here};
use super::site_move;
use super::status_report::array;
use crate::models::{PushDecision, Runtime, SetupStatus, Site, SitePolicy, SitePush, User};

/// The daily clean-up deletes older ones. See [`crate::actions::retention`].
pub const KEPT_DAYS: i64 = 30;
/// A busy repository does not fill the table until then.
pub const KEPT_PER_SITE: i64 = 50;

/// A message about a push.
pub struct Arrived {
    pub delivery_id: String,
    /// The branch or the tag.
    pub ref_name: String,
    pub sha: Option<String>,
    pub at: Timestamp,
}

/// Remembers the decision for each site. It must run outside the transaction that takes the push.
/// If the panel stops between the two writes, a second delivery can say the commit was already
/// known even though the first delivery started the build or left it waiting.
pub async fn keep(arrived: &Arrived, decided: &[Decided]) {
    if decided.is_empty() {
        return;
    }
    if let Err(error) = save(arrived, decided).await {
        tracing::warn!(%error, "could not remember what a push did");
    }
}

/// The same delivery keeps its time unless the decision changes. A push that was taken stays so,
/// and a decision only a newer panel knows stays as it is.
async fn save(arrived: &Arrived, decided: &[Decided]) -> laravel::Result<()> {
    let Arrived { delivery_id, at, .. } = arrived;
    let ref_name: String = arrived.ref_name.chars().take(255).collect();
    let sha: Option<String> = arrived.sha.as_ref().map(|sha| sha.chars().take(64).collect());
    let now = laravel::now().timestamp();
    let replaceable: Vec<_> = PushDecision::VARIANTS
        .iter()
        .filter(|decision| !matches!(decision, PushDecision::Taken | PushDecision::Unknown))
        .collect();
    let replaceable = serde_json::to_value(replaceable)?;
    // One at a time. A site that somebody works on does not hold up the others, and one can be gone by now.
    for Decided { site_id, decision } in decided {
        let (site_id, decision) = (site_id.cast_signed(), serde_json::to_value(decision)?);
        let kept = db::query!(
            "INSERT INTO site_pushes (site_id, delivery_id, ref_name, sha, decision, received_at, created_at, updated_at)
             SELECT id, {delivery_id}, {ref_name}, {sha}, {decision}::jsonb #>> '{{}}', {at}, {now}, {now}
             FROM sites WHERE id = {site_id}
             ON CONFLICT (site_id, delivery_id) DO UPDATE SET
                decision = excluded.decision, received_at = excluded.received_at, updated_at = excluded.updated_at
             WHERE site_pushes.decision <> excluded.decision
               AND jsonb_exists({replaceable}::jsonb, site_pushes.decision)
               AND (excluded.decision = 'taken' OR excluded.received_at >= site_pushes.received_at)"
        )
        .statement()
        .await;
        if let Err(error) = kept {
            tracing::warn!(site_id, %error, "could not remember what a push did");
        }
    }

    let sites = array(decided.iter().map(|one| one.site_id));
    db::query!(
        "DELETE FROM site_pushes p USING unnest({sites}::bigint[]) AS site(id)
         CROSS JOIN LATERAL (
             SELECT id, received_at FROM site_pushes WHERE site_id = site.id
             ORDER BY received_at DESC, id DESC
             OFFSET {KEPT_PER_SITE}
         ) AS old
         WHERE p.id = old.id AND p.received_at = old.received_at"
    )
    .delete()
    .await?;
    Ok(())
}

const MOVING: &str = "The site is moving to another server. Sokmo builds it after that.";

/// A push as the page of the site shows it.
#[derive(Debug, Serialize)]
pub struct SeenPush {
    /// The branch, or the tag when `decision` says so.
    pub ref_name: String,
    /// The first 7 characters.
    pub sha: Option<String>,
    pub received_at: Timestamp,
    pub decision: PushDecision,
    pub state: PushState,
    /// What happened and why, for a person.
    pub text: String,
}

/// What came of it until now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PushState {
    /// A release was made of its commit.
    Started,
    /// The site still holds this push.
    Waiting,
    Nothing,
}

/// The last pushes to the repository of the site, newest first, for somebody who may see the site.
pub async fn recent(user: &User, site: &Site) -> laravel::Result<Vec<SeenPush>> {
    user.authorize(SitePolicy::view, site).await?;
    let pushes = SitePush::query()
        .filter(SitePush::site_id.eq(site.id))
        .order_by(SitePush::received_at.desc())
        .order_by(SitePush::id.desc())
        .limit(KEPT_PER_SITE.unsigned_abs())
        .get()
        .await?;
    let Some(oldest) = pushes.last().map(|push| push.received_at) else {
        return Ok(Vec::new());
    };
    // A push can come while the page loads, so the site is read after them.
    let site = &Site::find_or_fail(site.id).await?;
    let releases = releases_since(site.id, oldest).await?;
    // What would stop the worker each time it looks at the push.
    let blocked = match site.next_push {
        Some(_) if site_move::reason(site).await?.is_some() => Some(MOVING),
        Some(_) => site.server().first_or_fail().await?.unknown_for(site).await?,
        None => None,
    };
    Ok(pushes
        .into_iter()
        .map(|push| {
            let released = releases.iter().any(|release| release.is_of(&push));
            let (state, text) = explain(site, &push, released, blocked);
            SeenPush {
                ref_name: push.ref_name,
                sha: push.sha.map(|sha| sha.chars().take(7).collect()),
                received_at: push.received_at,
                decision: push.decision,
                state,
                text,
            }
        })
        .collect())
}

#[derive(db::FromRow)]
struct Built {
    sha: String,
    built_here: bool,
    created_at: Timestamp,
}

impl Built {
    fn is_of(&self, push: &SitePush) -> bool {
        push.sha.as_ref() == Some(&self.sha)
            && self.created_at >= push.received_at
            && matches!(
                (push.decision, self.built_here),
                (PushDecision::Taken, true) | (PushDecision::GithubBuilds, false)
            )
    }
}

/// The newest release of each commit from each place.
async fn releases_since(site_id: u64, since: Timestamp) -> laravel::Result<Vec<Built>> {
    let site_id = i64::try_from(site_id)?;
    db::query!(
        "SELECT sha, built_here, max(created_at) AS created_at FROM releases
         WHERE site_id = {site_id} AND created_at >= {since}
           AND (built_here OR github_artifact_id IS NOT NULL)
         GROUP BY sha, built_here"
    )
    .select_as()
    .await
}

fn explain(site: &Site, push: &SitePush, released: bool, blocked: Option<&str>) -> (PushState, String) {
    let (name, branch) = (&push.ref_name, &site.branch);
    // Only a site that builds on its server can fetch a commit by itself.
    let newest = if builds_here(site) {
        "Press Deploy now to get the newest commit."
    } else {
        "Run the workflow again on GitHub to build the newest commit."
    };
    let text = match push.decision {
        PushDecision::Taken if released => {
            return (PushState::Started, "Sokmo began a deploy of this commit.".to_owned());
        }
        PushDecision::GithubBuilds if released => {
            let text = "GitHub Actions built this commit, and Sokmo took the build.";
            return (PushState::Started, text.to_owned());
        }
        PushDecision::Taken if waits(site, push) => return (PushState::Waiting, why_it_waits(site, blocked)),
        PushDecision::Taken => format!("A newer commit took its place, or the site changed before its turn. {newest}"),
        // The site can have another branch since then.
        PushDecision::OtherBranch if name == branch => {
            format!("The site used another branch when this push came. {newest}")
        }
        PushDecision::OtherBranch => format!("This push went to {name}. The site deploys {branch}."),
        PushDecision::BranchDeleted if name == branch => {
            format!("The branch {name} was deleted on GitHub. Push it again, or choose another branch for the site.")
        }
        PushDecision::BranchDeleted => format!("The branch {name} was deleted on GitHub. The site deploys {branch}."),
        PushDecision::Tag => format!("This is the tag {name}. Sokmo deploys the branch {branch}."),
        PushDecision::GithubBuilds => {
            "No build of this commit has come from GitHub Actions since this push arrived. Check the Actions tab on \
             GitHub."
                .to_owned()
        }
        PushDecision::Older => {
            format!("Sokmo had a newer push already when this one came. Is the commit missing? {newest}")
        }
        PushDecision::Known => "Sokmo already had this commit, so there was nothing new to build.".to_owned(),
        PushDecision::Removing => "Sokmo was deleting the site when this push came.".to_owned(),
        PushDecision::Unreadable => format!(
            "Sokmo could not read the settings of this site, such as its environment. Repair them first. {newest}"
        ),
        PushDecision::SiteUnknown => {
            "A newer version of Sokmo saved the language of this site. Update Sokmo to deploy it.".to_owned()
        }
        PushDecision::Unknown => {
            "A newer version of Sokmo saved what happened to this push. Update Sokmo to read it.".to_owned()
        }
    };
    (PushState::Nothing, text)
}

fn waits(site: &Site, push: &SitePush) -> bool {
    let next = site.next_push.as_ref();
    next.zip(push.sha.as_ref()).is_some_and(|(next, sha)| next.sha == *sha)
}

fn why_it_waits(site: &Site, blocked: Option<&str>) -> String {
    if let Err(reason) = check_build_place(site) {
        return format!("This push waits. {reason}");
    }
    if site.runtime == Runtime::Unknown {
        return Runtime::UNKNOWN.to_owned();
    }
    if site.setup_status == SetupStatus::Unknown {
        return "A newer version of Sokmo saved the setup of this site. Update Sokmo to build this push.".to_owned();
    }
    if let Some(reason) = blocked {
        return format!("This push waits. {reason}");
    }
    if !builds_here(site) {
        return "This site no longer builds on its server. Check the Actions tab of the repository on GitHub."
            .to_owned();
    }
    match check_set_up(site) {
        Err(_) if matches!(site.setup_status, SetupStatus::Pending | SetupStatus::Running) => {
            "The site is not set up yet. Sokmo builds this push by itself when the setup is done.".to_owned()
        }
        Err(reason) => format!("This push waits. {reason}"),
        Ok(()) if site.next_push.as_ref().is_some_and(|next| next.unsure_since.is_some()) => format!(
            "This push waits until GitHub says which commit of {} is the newest. Sokmo asks again every minute.",
            site.branch
        ),
        Ok(()) => "This push waits for its turn. Sokmo tries again every minute.".to_owned(),
    }
}
