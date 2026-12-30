//! Builds a Laravel PHP site on its own server. See `docs/decisions/0036-builds-on-the-server.md`.
//!
//! A build belongs to a deploy, which is there from the first second. Its steps have positions up to 0, and
//! those of the deploy follow from 1 on. The server does the work as a job; the panel sends it, asks how it
//! goes and never sends it twice. When the release is packed, the deploy goes on as every other one.
//!
//! A push only leaves its commit on the site ([`take_push`]). [`begin`] turns it into a build when the site
//! is free, right away or in a later minute.
//!
//! Who may take, replace or end a build follows from its state, its job and who asked for it. The table is in
//! the decision; [`begin`], [`claim`] and [`close`] are the three places that keep to it.

use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use sokmo_engine::build::{BuildReport, LogLine, PACKAGES_AGENT};
use sokmo_engine::job::{JobAnswer, JobProblem, JobState, JobStatus, JobStep};
use sokmo_engine::php::extensions::{Extension, ExtensionKind};

use super::build_frontends::{self, FRONTEND_STEPS};
use super::build_memory::{highest_peak, memory_limit};
use super::deploy_news::{self, Stopped};
use super::deployments::{self, Actor, NotSetUp, SiteBusy};
use super::kept_packages;
use super::php_versions::{self, News};
use super::site_changes;
use super::{agent_updates, log_sources};
use crate::jobs::{BuildSite, ChangeComposer, RunDeployment};
use crate::models::{
    AuditLog, BuildState, BuildTrouble, BuildsOn, Deployment, DeploymentStatus, DeploymentStep, FoundFrontend,
    NextPush, Release, Runtime, Server, ServerComposer, Site, SiteBuild, StepStatus, Trigger, TroubleCode, User,
};
use crate::services::github::{CodeToBuild, GitHub};
use crate::services::jobs::{self, Next};
use crate::services::remote::{Connection, Remote};
use crate::services::step_log::failure_message;
use crate::support::redact::Redactor;
use crate::support::writes::won;

/// The steps of a build as `(key, label)`, before those of the deploy.
pub const BUILD_STEPS: [(&str, &str); 4] = [
    ("build_code", "Get the code"),
    ("build_packages", "Install PHP packages"),
    ("build_prepare", "Prepare the app"),
    ("build_pack", "Check and pack"),
];

/// How long a server may be busy with something else before a build no longer waits for it.
pub(super) const WAIT_MINUTES: i64 = 120;
/// How far the clocks of GitHub and of the panel may be apart.
const CLOCKS_APART_SECONDS: i64 = 5 * 60;
/// How often the end of a log is asked for, before the build ends without it.
const LOG_LOOKS: usize = 3;
const LOG_PAUSE: std::time::Duration = std::time::Duration::from_secs(1);
const NO_LOG_END: &str = "The end of the log is missing.";

/// What the agent says when somebody else made a user with the name of the one that builds.
const FOREIGN_USER: &str = "that Sokmo did not make";
/// And when a site from before has that name.
const NAME_TAKEN: &str = "A site on this server has the name sokmo-build";

/// Whether the next release of the site is made on its server.
pub fn builds_here(site: &Site) -> bool {
    site.builds_on == BuildsOn::Server && site.runtime == Runtime::Php
}

/// Why this server cannot build now. An app with a frontend needs a newer agent than the others.
pub fn cannot_build(server: &Server, frontend: bool) -> Option<String> {
    if let Some(newer) = server.newer_agent() {
        return Some(newer);
    }
    let what = if frontend {
        "build an app with a frontend"
    } else {
        "build"
    };
    too_old_to(what, server, build_frontends::agent_for(frontend))
}

fn too_old_to(what: &str, server: &Server, needed @ (major, minor, patch): (u64, u64, u64)) -> Option<String> {
    (!log_sources::has_agent(server, needed)).then(|| {
        format!(
            "{} needs sokmo-agent {major}.{minor}.{patch} to {what}. Update it on the server page.",
            server.name
        )
    })
}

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
        let sites = Site::query()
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
    site.releases()
        .filter(Release::branch.eq(site.branch.as_str()))
        .filter(Release::id.is_in(deployments.select_column(Deployment::release_id)))
        .filter(Release::built_here.eq(true) | Release::id.is_in(live.select_column(Deployment::release_id)))
        .order_by(Release::id.desc())
        .value(Release::sha)
        .await
}

/// The newest deploy, when somebody chose a release for it that was there already.
async fn chosen(site: &Site) -> laravel::Result<Option<Deployment>> {
    let Some(newest) = site.deployments().order_by(Deployment::id.desc()).first().await? else {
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
async fn ask_branch(site: &Site) -> laravel::Result<()> {
    let head = match laravel::resolve::<GitHub>().await?.branch_head(site).await {
        Ok(head) => head,
        Err(error) => {
            tracing::warn!(site_id = site.id, %error, "could not ask which push is newer");
            return Ok(());
        }
    };
    let ended = db::transaction(async |_| {
        let mut now = Site::query().lock_for_update().find_or_fail(site.id).await?;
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

/// Builds the push that waits on the site, when nothing else happens there. A build of an earlier push that still
/// waits for its turn takes the newer commit instead. One that a person asked for keeps its own.
pub async fn begin(site_id: u64) -> laravel::Result<()> {
    let Some(site) = Site::find(site_id).await?.filter(|site| site.next_push.is_some()) else {
        return Ok(());
    };
    if builds_here(&site) && site.next_push.as_ref().is_some_and(|push| push.unsure_since.is_some()) {
        Box::pin(ask_branch(&site)).await?;
    }
    let begun = Box::pin(under_lock(&site, async |server, mut site| {
        let Some(push) = site.next_push.as_ref().map(|push| push.0.clone()) else {
            return Ok(None);
        };
        if !builds_here(&site) {
            // Somebody chose GitHub Actions meanwhile, and that builds this commit.
            update!(site {
                next_push: None::<Json<NextPush>>
            })
            .await?;
            return Box::pin(drop_waiting(site.id)).await;
        }
        let given_up = match push.unsure_since {
            Some(since) if since > laravel::now().minus(WAIT_MINUTES.minutes()).timestamp() => return Ok(None),
            since => since.is_some(),
        };
        let unanswered = |build_id, release_id| {
            let text = format!(
                "GitHub did not say for two hours which commit of {} is the newest, so nothing was built. Check the \
                 GitHub App, then press Deploy now.",
                site.branch
            );
            close(build_id, Of::Release(release_id), End::failed(TroubleCode::Code, text))
        };
        if let Some((deployment, mut build)) = waiting_push(site.id).await? {
            let release_id = Box::pin(replace(&site, deployment, &mut build, &push)).await?;
            let ended = match given_up {
                true => Box::pin(unanswered(build.id, release_id)).await?,
                false => None,
            };
            update!(site {
                next_push: None::<Json<NextPush>>
            })
            .await?;
            return Ok(ended);
        }
        let want = Want {
            commit: push,
            branch: None,
            trigger: Trigger::Push,
            actor: Actor::GitHub,
            newest: true,
            help: Help::Nothing,
            without_kept: false,
        };
        let deployment = Box::pin(place(&server, site.clone(), want)).await?;
        if !given_up {
            return Ok(None);
        }
        let build = SiteBuild::of(deployment.id).await?.or_abort(500)?;
        Box::pin(unanswered(build.id, deployment.release_id)).await
    }))
    .await;
    match begun {
        Ok(Some(ended)) => {
            Box::pin(tell(&ended)).await;
            Ok(())
        }
        // The next minute tries again.
        Err(error) if error.is::<SiteBusy>() || error.is::<NotSetUp>() => Ok(()),
        begun => begun.map(|_| ()),
    }
}

/// Such a build takes the newest push there is. Every other one has the commit that somebody chose.
fn of_a_push(deployment: &Deployment) -> bool {
    deployment.trigger == Trigger::Push
}

async fn waiting_push(site_id: u64) -> laravel::Result<Option<(Deployment, SiteBuild)>> {
    let waiting = SiteBuild::query()
        .filter(SiteBuild::site_id.eq(site_id) & SiteBuild::state.eq(BuildState::Waiting))
        .lock_for_update()
        .first()
        .await?;
    let Some(build) = waiting else { return Ok(None) };
    let deployment = Deployment::find_or_fail(build.deployment_id).await?;
    Ok(of_a_push(&deployment).then_some((deployment, build)))
}

/// Ends the push that waits, in the transaction that gives the site another branch or place. The site is locked, and
/// the caller calls [`tell`] afterwards.
pub async fn drop_waiting(site_id: u64) -> laravel::Result<Option<Ended>> {
    match waiting_push(site_id).await? {
        Some((_, build)) => close(build.id, Of::Waiting, End::Stopped("Sokmo".to_owned())).await,
        None => Ok(None),
    }
}

/// Returns the release that the build makes now. All the rest is as for a new build.
async fn replace(
    site: &Site,
    mut deployment: Deployment,
    build: &mut SiteBuild,
    push: &NextPush,
) -> laravel::Result<u64> {
    let before = deployment.release_id;
    let release = new_release(site, push, None).await?;
    update!(deployment {
        release_id: release.id,
        previous_release_id: site.current_release_id,
        build_commands: site.build_commands.as_deref().cloned(),
    })
    .await?;
    update!(build {
        memory_mib: memory_limit(site, build_frontends::has_one(site)).await?,
        frontend: None::<Json<FoundFrontend>>,
    })
    .await?;
    build_frontends::take_back(deployment.id).await?;
    // Nothing was ever made of it.
    Release::query().filter(Release::id.eq(before)).delete().await?;
    Ok(release.id)
}

// A build is queued.

/// What to build, and for whom.
struct Want<'a> {
    commit: NextPush,
    /// Where the commit comes from, when that is not the branch of the site.
    branch: Option<&'a str>,
    trigger: Trigger,
    actor: Actor<'a>,
    /// It is the newest commit of the branch, so no push has to wait any more.
    newest: bool,
    help: Help,
    /// It uses none of the packages that the server keeps.
    without_kept: bool,
}

/// What a build gets that the one before did not have.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Help {
    Nothing,
    /// This much memory, from now on.
    Memory(u32),
    /// A PHP extension, which is being added. The build waits for it.
    Extension,
    /// All packages installed again, and none of those that the server keeps.
    Fresh,
}

/// GitHub told of a push after it had said what the newest commit is.
#[derive(Debug, thiserror::Error)]
#[error("The branch has a newer commit. Review the deploy again.")]
pub struct NewerCommit;

/// Somebody changed the site after the caller had read it.
#[derive(Debug, thiserror::Error)]
#[error("The branch of this site or the place where it is built changed. Review the deploy again.")]
pub struct SiteChanged;

/// Builds the newest commit of the branch. The caller has read it from GitHub, and the site before that: so the
/// site must still be the same, and only a push that came since can be newer.
pub async fn deploy(site: &Site, commit: NextPush, trigger: Trigger, actor: Actor<'_>) -> laravel::Result<Deployment> {
    let want = Want {
        commit,
        branch: None,
        trigger,
        actor,
        newest: true,
        help: Help::Nothing,
        without_kept: false,
    };
    under_lock(site, async |server, locked| {
        if (&locked.branch, &locked.repository) != (&site.branch, &site.repository) || !builds_here(&locked) {
            return Err(SiteChanged.into());
        }
        same_release(&locked, site)?;
        if let Some(push) = &locked.next_push
            && push.0.sha != want.commit.sha
            && (locked.pushed_at, &locked.next_push) != (site.pushed_at, &site.next_push)
        {
            return Err(NewerCommit.into());
        }
        Box::pin(place(&server, locked, want)).await
    })
    .await
}

/// The person decided while another release was live.
fn same_release(locked: &Site, seen: &Site) -> laravel::Result<()> {
    if locked.current_release_id != seen.current_release_id {
        return Err(deployments::ReleaseChanged.into());
    }
    Ok(())
}

/// Builds a commit once more, also when the branch has moved on.
pub async fn again(
    site: &Site,
    release: &Release,
    trigger: Trigger,
    actor: Actor<'_>,
    help: Help,
) -> laravel::Result<Deployment> {
    let mut want = Want {
        commit: NextPush {
            sha: release.sha.clone(),
            message: release.message.clone(),
            unsure_since: None,
        },
        branch: release.branch.as_deref(),
        trigger,
        actor,
        newest: false,
        help,
        without_kept: false,
    };
    under_lock(site, async |server, locked| {
        if builds_here(site) && !builds_here(&locked) {
            return Err(SiteChanged.into());
        }
        same_release(&locked, site)?;
        let fresh = help == Help::Fresh;
        want.without_kept = Box::pin(kept_packages::leaves_out(fresh, release, &locked, &server)).await?;
        Box::pin(place(&server, locked, want)).await
    })
    .await
}

/// Holds the site like every other deploy does until its row is there.
async fn under_lock<T>(site: &Site, work: impl AsyncFnOnce(Server, Site) -> laravel::Result<T>) -> laravel::Result<T> {
    // Boxed: the lock and the transaction together overflow a worker's stack in debug builds. The rows too, or
    // each layer of the transaction holds a copy of them.
    let lock = deployments::release_lock(site)?;
    let locked = lock.get(async || Box::pin(db::transaction(async |_| Box::pin(with_rows(site, work)).await)).await);
    Box::pin(locked).await?.ok_or_else(|| SiteBusy::Work.into())
}

async fn with_rows<T>(site: &Site, work: impl AsyncFnOnce(Server, Site) -> laravel::Result<T>) -> laravel::Result<T> {
    let server = Server::query()
        .filter(Server::id.eq(site.server_id))
        .lock_for_update()
        .first_or_fail()
        .await?;
    let site = Site::query()
        .filter(Site::id.eq(site.id))
        .lock_for_update()
        .first_or_fail()
        .await?;
    Box::pin(work(server, site)).await
}

async fn place(server: &Server, mut site: Site, want: Want<'_>) -> laravel::Result<Deployment> {
    let changing = want.help != Help::Extension && site_changes::running(site.id).await?;
    if changing || deployments::site_taken(server, &site) || deployments::active(&site).await? {
        return Err(SiteBusy::Work.into());
    }
    if let Some(switch) = super::restores::held_by_switch(&site).await? {
        return Err(switch.into());
    }
    deployments::check_set_up(&site)?;

    if let Help::Memory(memory_mib) = want.help {
        update!(site {
            build_memory_mib: Some(i32::try_from(memory_mib)?)
        })
        .await?;
    }
    let of_the_branch = Release::branch.eq(site.branch.as_str()) & Release::outdated.eq(false);
    let newest = site.releases().filter(of_the_branch).order_by(Release::id.desc());
    let newest = newest.value(Release::sha).await?;
    let mut release = new_release(&site, &want.commit, want.branch).await?;
    if !want.newest && newest.is_some_and(|sha| sha != release.sha) {
        update!(release { outdated: true }).await?;
    }
    let deployment = create!(Deployment {
        team_id: site.team_id,
        site: &site,
        release: &release,
        previous_release_id: site.current_release_id,
        trigger: want.trigger,
        build_commands: site.build_commands.as_deref().cloned(),
        actor: want.actor.name(),
    })
    .await?;
    // The commit before had one, or not. This one says it when the build is sent.
    let frontend = build_frontends::has_one(&site);
    build_frontends::place_steps(&deployment, frontend).await?;
    deployments::add_steps(server, &site, &deployment).await?;
    let build = create!(SiteBuild {
        deployment_id: deployment.id,
        site_id: site.id,
        server_id: server.id,
        memory_mib: memory_limit(&site, frontend).await?,
        without_kept: want.without_kept,
    })
    .await?;
    deployments::record_queued(&site, &release, &deployment, want.actor, "deploy", false).await?;
    if want.newest {
        // Somebody who presses Deploy now has the commit from GitHub, and not from a message.
        let read = (want.trigger != Trigger::Push).then(|| laravel::now().timestamp());
        update!(site {
            next_push: None::<Json<NextPush>>,
            head_read_at: read.or(site.head_read_at),
        })
        .await?;
    }
    BuildSite { build_id: build.id }.dispatch().await?;
    Ok(deployment)
}

/// Each build has a folder of its own on the server, also for a commit that was built before.
async fn new_release(site: &Site, commit: &NextPush, branch: Option<&str>) -> laravel::Result<Release> {
    let (number,): (i64,) = db::query!("SELECT nextval(pg_get_serial_sequence('site_builds', 'id'))")
        .select_one_as()
        .await?
        .or_abort(500)?;
    let number = number.cast_unsigned();
    let folder = sokmo_engine::target::release_folder(&commit.sha, Some(number));
    create!(Release {
        site_id: site.id,
        sha: &commit.sha,
        build_id: Some(number),
        built_here: true,
        message: &commit.message,
        branch: Some(branch.unwrap_or(&site.branch)),
        path: format!("{}/releases/{folder}", site.base_dir()),
    })
    .await
}

// The build moves.

/// Every minute: goes on with the builds that a worker left, and begins with the pushes that wait.
pub async fn move_along() -> laravel::Result<()> {
    for build_id in SiteBuild::open().order_by(SiteBuild::id).pluck(SiteBuild::id).await? {
        BuildSite { build_id }.dispatch().await?;
    }
    let waiting = Site::query()
        .filter(Site::next_push.is_not_null())
        .order_by(Site::id)
        .pluck(Site::id)
        .await?;
    for site_id in waiting {
        // One site's trouble must not keep the others waiting.
        if let Err(error) = Box::pin(begin(site_id)).await {
            tracing::error!(site_id, %error, "could not begin with a push");
        }
    }
    Ok(())
}

/// After something of the site ended: a push that came meanwhile has its turn.
pub async fn go_on(site_id: u64) {
    if let Err(error) = Box::pin(begin(site_id)).await {
        tracing::warn!(site_id, %error, "could not begin with the push that waits");
    }
}

/// After work that builds wait for on this server: the next in line begins without the minute's check.
pub async fn next_on(server_id: u64) {
    if let Err(error) = send_next(server_id).await {
        tracing::warn!(server_id, %error, "could not begin with the next build of a server");
    }
}

async fn send_next(server_id: u64) -> laravel::Result<()> {
    let composer = ServerComposer::query()
        .filter(ServerComposer::server_id.eq(server_id) & ServerComposer::changing.is_not_null());
    if composer.exists().await? {
        ChangeComposer { server_id }.dispatch().await?;
        return Ok(());
    }
    if let Some(build_id) = in_line(server_id).value(SiteBuild::id).await? {
        BuildSite { build_id }.dispatch().await?;
    }
    Ok(())
}

/// How a build ended.
enum End {
    Built {
        report: BuildReport,
    },
    Failed {
        trouble: BuildTrouble,
        step: Option<&'static str>,
    },
    /// By this person, or by Sokmo when the site goes away.
    Stopped(String),
}

impl End {
    fn failed(code: TroubleCode, text: impl Into<String>) -> Self {
        Self::Failed {
            trouble: trouble(code, text),
            step: None,
        }
    }
}

pub(super) fn trouble(code: TroubleCode, text: impl Into<String>) -> BuildTrouble {
    BuildTrouble {
        code,
        text: text.into(),
        missing: Vec::new(),
        needed_mib: None,
        free_mib: None,
        said: None,
    }
}

/// Sends the build to the server when it is its turn, or asks how it is going.
pub async fn advance(remote: &dyn Remote, github: &GitHub, id: u64) -> laravel::Result<Next> {
    let Some(build) = SiteBuild::find(id).await?.filter(SiteBuild::is_open) else {
        return Ok(Next::Over);
    };
    let site = Site::find_or_fail(build.site_id).await?;
    let server = Server::find_or_fail(build.server_id).await?;
    if build.job_id.is_some() {
        return Box::pin(follow(remote, build, &site, &server)).await;
    }
    let deployment = Deployment::find_or_fail(build.deployment_id).await?;
    if site.next_push.is_some() && of_a_push(&deployment) {
        Box::pin(begin(site.id)).await?;
        if Site::find_or_fail(site.id).await?.next_push.is_some() {
            return Ok(Next::Later);
        }
        // The build has another commit now, or it is over.
        return Box::pin(advance(remote, github, id)).await;
    }
    if !its_turn(&build).await? {
        return Ok(Next::Later);
    }
    match Box::pin(send(remote, github, &build, &deployment, &site, server)).await? {
        Ok(next) => Ok(next),
        Err((of, end)) => {
            let ended = Box::pin(settle(id, of, end)).await?;
            // A newer push took its place meanwhile, another worker sent it, or somebody stopped it.
            Ok(if ended { Next::Over } else { Next::Ask })
        }
    }
}

/// The builds of a server that wait for their turn, in the order of it. A push that only GitHub can explain is
/// not in line, so it holds up no other site.
fn in_line(server_id: u64) -> db::Builder<SiteBuild> {
    SiteBuild::query()
        .filter(SiteBuild::server_id.eq(server_id) & SiteBuild::state.eq(BuildState::Waiting))
        .filter(db::raw!(
            "NOT EXISTS (
                SELECT FROM sites JOIN deployments ON deployments.site_id = sites.id
                WHERE deployments.id = site_builds.deployment_id AND deployments.trigger = 'push'
                  AND sites.next_push ->> 'unsure_since' IS NOT NULL
            )"
        ))
        .order_by(SiteBuild::id)
}

/// The build that this one waits for, on the same server.
pub async fn waits_for(build: &SiteBuild) -> laravel::Result<Option<SiteBuild>> {
    if build.state != BuildState::Waiting {
        return Ok(None);
    }
    let runs = SiteBuild::query()
        .filter(SiteBuild::server_id.eq(build.server_id) & SiteBuild::state.eq(BuildState::Running))
        .filter(SiteBuild::id.ne(build.id));
    match runs.first().await? {
        Some(runs) => Ok(Some(runs)),
        None => {
            in_line(build.server_id)
                .filter(SiteBuild::id.lt(build.id))
                .first()
                .await
        }
    }
}

async fn its_turn(build: &SiteBuild) -> laravel::Result<bool> {
    if waits_for(build).await?.is_some() || site_changes::running(build.site_id).await? {
        return Ok(false);
    }
    let composer = ServerComposer::query()
        .filter(ServerComposer::server_id.eq(build.server_id) & ServerComposer::changing.is_not_null())
        .exists()
        .await?;
    Ok(!composer)
}

/// For a server that takes the connection and then fails at the first question.
pub(super) fn no_agent_answer(server: &Server) -> String {
    format!(
        "Could not ask {} which agent it has. Check the server and try again.",
        server.name
    )
}

/// Updates the agent when it is too old for the build. The inner error is what a person reads.
async fn agent_for_it(
    connection: &Connection,
    server: &mut Server,
    frontend: bool,
    without_kept: bool,
) -> Result<(), String> {
    let mut needed = build_frontends::agent_for(frontend);
    if without_kept {
        needed = needed.max(PACKAGES_AGENT);
    }
    match Box::pin(agent_updates::keep_current_now(connection, server, needed)).await {
        Ok(Some(has)) if has >= needed => Ok(()),
        Ok(_) => Err(server
            .newer_agent()
            .or_else(|| {
                let without = without_kept.then(|| too_old_to("build without kept packages", server, needed));
                without.unwrap_or_else(|| cannot_build(server, frontend))
            })
            .unwrap_or_else(|| format!("{} did not say which agent it has. Try again.", server.name))),
        // Every later build of the server waits behind this one.
        Err(error) => {
            tracing::warn!(server_id = server.id, %error, "could not check the agent for a build");
            Err(no_agent_answer(server))
        }
    }
}

/// The code of a commit, for a server whose agent can build it. The link ends after five minutes, so nothing slow comes
/// after it. It is never saved and never logged. `build` has what GitHub said about the same commit when it was sent
/// before.
async fn code_for(
    connection: &Connection,
    github: &GitHub,
    site: &Site,
    server: &mut Server,
    sha: &str,
    build: &SiteBuild,
) -> Result<CodeToBuild, (TroubleCode, String)> {
    let old_agent = |text| (TroubleCode::Server, text);
    let no_code = |error| (TroubleCode::Code, format!("GitHub did not give the code. {error}"));
    // What the site had before says nothing about this commit.
    agent_for_it(connection, server, false, build.without_kept)
        .await
        .map_err(old_agent)?;
    let mut code = github.code_to_build(site, sha).await.map_err(no_code)?;
    code.frontend = code.frontend.or_else(|| build.frontend.as_deref().cloned());
    if !code.builds_a_frontend() || cannot_build(server, true).is_none() {
        return Ok(code);
    }
    // A new agent can take longer than the link lives. What the commit says does not change.
    agent_for_it(connection, server, true, build.without_kept)
        .await
        .map_err(old_agent)?;
    let link = github.link_to(site, sha).await.map_err(no_code)?;
    Ok(CodeToBuild { link, ..code })
}

/// The inner error is how the build ended, and what it has to be for that. Nothing runs on the server then.
async fn send(
    remote: &dyn Remote,
    github: &GitHub,
    build: &SiteBuild,
    deployment: &Deployment,
    site: &Site,
    mut server: Server,
) -> laravel::Result<Result<Next, (Of, End)>> {
    let release = Release::find_or_fail(deployment.release_id).await?;
    let not_sent = |code, text: String| Ok(Err((Of::Release(release.id), End::failed(code, text))));
    let connection = match remote.connect(&server).await {
        Ok(connection) => connection,
        Err(error) => {
            tracing::warn!(build_id = build.id, %error, "could not connect for a build");
            let text = format!("Could not connect to {}. Check the server and try again.", server.name);
            return not_sent(TroubleCode::Server, text);
        }
    };
    // Read after the deploy, so it is of its commit. Or a newer one took the place, and then this one is never sent.
    let now = SiteBuild::find_or_fail(build.id).await?;
    let code = match Box::pin(code_for(&connection, github, site, &mut server, &release.sha, &now)).await {
        Ok(code) => code,
        Err((code, text)) => return not_sent(code, text),
    };
    let Some((job, site, build)) = claim(build, &release, code.frontend.as_ref()).await? else {
        return Ok(Ok(Next::Ask));
    };
    let request = jobs::build(
        &job.to_string(),
        &site,
        deployment.build_commands.as_deref(),
        code.link.expose(),
        &build,
        highest_peak(site.id).await?.and_then(|peak| peak.try_into().ok()),
        build_frontends::request(&site, &build, deployment).await?,
    );
    let failed = |code, text: String| Ok(Err((Of::Job(job), End::failed(code, text))));
    let refused = |error: laravel::Error| {
        if error.to_string().contains(FOREIGN_USER) {
            let text = format!(
                "{} has a user sokmo-build that Sokmo did not make. Rename or remove it on the server, then build again.",
                server.name
            );
            return failed(TroubleCode::User, text);
        }
        if error.to_string().contains(NAME_TAKEN) {
            let text = format!(
                "A site on {} has the name sokmo-build for its user or its database, so nothing can be built there. \
                 Build with GitHub Actions instead.",
                server.name
            );
            return failed(TroubleCode::Server, text);
        }
        failed(
            TroubleCode::Server,
            format!("{} did not take the build. {error}", server.name),
        )
    };
    match jobs::start(&connection, &request).await {
        Ok(JobAnswer::Job(_)) => Ok(Ok(Next::Ask)),
        Ok(JobAnswer::Busy { .. }) => wait_again(&build, job).await,
        Ok(JobAnswer::Unknown) => refused(laravel::Error::msg("Try again.")),
        // The connection can break after the server took the job. Asking it tells.
        Err(error) => match jobs::build_status(&connection, &job.to_string()).await {
            Ok(JobAnswer::Unknown) if matches!(error.downcast_ref(), Some(JobProblem::SiteBusy)) => {
                wait_again(&build, job).await
            }
            Ok(JobAnswer::Unknown) if jobs::said_no(&error) => refused(error),
            // Also when it does not know the job yet: it writes that down only after its preparations.
            Ok(_) => Ok(Ok(Next::Ask)),
            Err(_) => Ok(Ok(Next::Silent)),
        },
    }
}

/// Takes the build for this worker. Its job is saved before it is sent: after a lost connection, the ID is
/// how the panel finds it. `None` when it is no longer this build's turn, or its commit has a successor. Returns the site
/// and the build too, because a push that took its place can have changed them, and what the code says about its
/// frontend. The server's row is locked, as for a change of Composer: only one of the two can begin.
async fn claim(
    build: &SiteBuild,
    release: &Release,
    frontend: Option<&FoundFrontend>,
) -> laravel::Result<Option<(Uuid, Site, Box<SiteBuild>)>> {
    let job: Uuid = laravel::str::uuid7();
    let mine = || SiteBuild::query().filter(SiteBuild::id.eq(build.id) & SiteBuild::job_id.eq(job));
    let claimed = db::transaction(async |_| {
        Server::query().lock_for_update().find_or_fail(build.server_id).await?;
        let mut site = Site::query().lock_for_update().find_or_fail(build.site_id).await?;
        let mut deployment = Deployment::find_or_fail(build.deployment_id).await?;
        let overtaken = site.next_push.is_some() && of_a_push(&deployment);
        if deployment.release_id != release.id || overtaken || site.removing() || !its_turn(build).await? {
            return Ok(None);
        }
        let now = laravel::now().timestamp();
        let waiting = SiteBuild::query()
            .filter(SiteBuild::id.eq(build.id) & SiteBuild::state.eq(BuildState::Waiting))
            .filter(SiteBuild::job_id.is_null());
        let changed = update!(waiting {
            state: BuildState::Running,
            job_id: Some(job),
            sent_at: Some(now),
            silent_since: None::<Timestamp>,
            log_next: 0,
        })
        .await?;
        if !won(changed, mine()).await? {
            return Ok(None);
        }
        update!(deployment {
            status: DeploymentStatus::Running,
            started_at: Some(now),
        })
        .await?;
        let mut build = Box::new(SiteBuild::find_or_fail(build.id).await?);
        Box::pin(build_frontends::learn(
            &mut site,
            &mut build,
            &deployment,
            release,
            frontend,
        ))
        .await?;
        Ok(Some((job, site, build)))
    })
    .await;
    match claimed {
        // Another build of this server was a moment faster.
        Err(error) if db::is_unique_violation(&error) => Ok(None),
        claimed => claimed,
    }
}

/// The server is busy with something that the panel does not know of. The build goes back in line, except a push when
/// somebody chose another branch or another place for the builds since it was sent.
async fn wait_again(build: &SiteBuild, job: Uuid) -> laravel::Result<Result<Next, (Of, End)>> {
    if build.created_at < laravel::now().minus(WAIT_MINUTES.minutes()).timestamp() {
        let text = "The server was busy with other work for two hours. Try again when it is quieter.";
        return Ok(Err((Of::Job(job), End::failed(TroubleCode::Server, text))));
    }
    let ended = db::transaction(async |_| {
        let site = Site::query().lock_for_update().find_or_fail(build.site_id).await?;
        let deployment = Deployment::find_or_fail(build.deployment_id).await?;
        let sent_at = SiteBuild::find_or_fail(build.id).await?.sent_at;
        if of_a_push(&deployment) && sent_at.is_some_and(|sent_at| sent_at < site.builds_since) {
            return close(build.id, Of::Job(job), End::Stopped("Sokmo".to_owned())).await;
        }
        let sent = SiteBuild::query()
            .filter(SiteBuild::id.eq(build.id) & SiteBuild::state.eq(BuildState::Running))
            .filter(SiteBuild::job_id.eq(job));
        let changed = update!(sent {
            state: BuildState::Waiting,
            job_id: None::<Uuid>,
            sent_at: None::<Timestamp>,
        })
        .await?;
        if changed > 0 {
            update!(Deployment::query().filter(Deployment::id.eq(build.deployment_id)) {
                status: DeploymentStatus::Queued,
                started_at: None::<Timestamp>,
            })
            .await?;
            build_frontends::take_back(build.deployment_id).await?;
        }
        Ok(None)
    })
    .await?;
    if let Some(ended) = &ended {
        Box::pin(tell(ended)).await;
        return Ok(Ok(Next::Over));
    }
    Ok(Ok(Next::Later))
}

async fn follow(remote: &dyn Remote, build: SiteBuild, site: &Site, server: &Server) -> laravel::Result<Next> {
    let Some(job) = build.job_id else {
        return Ok(Next::Over);
    };
    let sent = build.sent_at.unwrap_or(build.updated_at);
    let news = php_versions::ask_build(remote, server, job, sent, build.silent_since);
    let (connection, news) = Box::pin(news).await;
    let status = match news {
        News::Job(status) => status,
        News::NotYet => return Ok(Next::Ask),
        News::Silent(_) => {
            if build.silent_since.is_none() {
                let now = laravel::now().timestamp();
                update!(SiteBuild::query().filter(SiteBuild::id.eq(build.id)) { silent_since: Some(now) }).await?;
            }
            return Ok(Next::Silent);
        }
        News::Newer(note) => {
            if build.silent_since.is_some() {
                update!(SiteBuild::query().filter(SiteBuild::id.eq(build.id)) { silent_since: None::<Timestamp> })
                    .await?;
            }
            say_once(build.deployment_id, &note).await?;
            return Ok(Next::Silent);
        }
        News::NeverStarted(reason) => {
            Box::pin(settle(
                build.id,
                Of::Job(job),
                End::failed(TroubleCode::Interrupted, reason),
            ))
            .await?;
            return Ok(Next::Over);
        }
        News::Lost => {
            let reason = format!(
                "Sokmo could not reach {} for two hours, so it does not know how the build ended.",
                server.name
            );
            Box::pin(settle(
                build.id,
                Of::Job(job),
                End::failed(TroubleCode::Interrupted, reason),
            ))
            .await?;
            return Ok(Next::Over);
        }
    };
    Box::pin(note(remote, connection, &build, job, &status, site, server)).await
}

/// Saves what the server said about the job: its output, its steps, and how it ended.
async fn note(
    remote: &dyn Remote,
    connection: Option<Connection>,
    build: &SiteBuild,
    job: Uuid,
    status: &JobStatus,
    site: &Site,
    server: &Server,
) -> laravel::Result<Next> {
    let ends = end_of(status, build, site, server).is_some();
    let mut connection = connection;
    let mut read = false;
    // While the build goes on, the next look reads what this one could not.
    for look in 0..if ends { LOG_LOOKS } else { 1 } {
        if look > 0 {
            tokio::time::sleep(LOG_PAUSE).await;
            connection = remote.connect_for_poll(server).await.ok();
        }
        let Some(connection) = &connection else {
            continue;
        };
        match Box::pin(read_log(connection, build, job, site)).await {
            Ok(()) => {
                read = true;
                break;
            }
            Err(error) => tracing::warn!(build_id = build.id, %error, "could not read the output of a build"),
        }
    }
    let Some(build) = Box::pin(note_progress(build, job, status)).await? else {
        return Ok(Next::Over);
    };
    let Some(mut end) = end_of(status, &build, site, server) else {
        return Ok(Next::Ask);
    };
    let mut told = read;
    if !read && let End::Failed { trouble, .. } = &mut end {
        trouble.text = format!("{} {NO_LOG_END}", trouble.text);
        told = true;
    }
    let ended = Box::pin(settle(build.id, Of::Job(job), end)).await?;
    if ended {
        build_frontends::tell_of_no_lock_file(&build, status.build.as_ref()).await?;
    }
    if ended && !told {
        let at = step_key(status.step).filter(|_| status.state != JobState::Succeeded);
        let last = at.unwrap_or(BUILD_STEPS[3].0);
        add_output(build.deployment_id, last, &format!("{NO_LOG_END}\n")).await?;
    }
    Ok(Next::Over)
}

/// Adds what the build printed since the last look to its steps. The place where it goes on is saved
/// with it, so two workers never add the same lines, and each goes on where the other one is.
async fn read_log(connection: &Connection, build: &SiteBuild, job: Uuid, site: &Site) -> laravel::Result<()> {
    let deployment = Deployment::find_or_fail(build.deployment_id).await?;
    let redactor = Redactor::for_deploy(site, &deployment);
    let place = async || SiteBuild::find_or_fail(build.id).await.map(|build| build.log_next);
    let mut from = place().await?;
    loop {
        let part = jobs::build_log(connection, &job.to_string(), from.cast_unsigned()).await?;
        let next = i64::try_from(part.next)?;
        if next > from {
            let mut lines = part.lines;
            for line in &mut lines {
                line.text = redactor.redact(&line.text);
            }
            if !add_lines(build, job, from, next, &lines).await? {
                let now = place().await?;
                if now <= from {
                    return Ok(());
                }
                from = now;
                continue;
            }
        }
        if !part.more || next <= from {
            return Ok(());
        }
        from = next;
    }
}

async fn add_lines(build: &SiteBuild, job: Uuid, from: i64, next: i64, lines: &[LogLine]) -> laravel::Result<bool> {
    db::transaction(async |_| {
        let read = SiteBuild::query()
            .filter(SiteBuild::id.eq(build.id) & SiteBuild::job_id.eq(job))
            .filter(SiteBuild::state.eq(BuildState::Running) & SiteBuild::log_next.eq(from));
        if update!(read { log_next: next }).await? == 0 {
            return Ok(false);
        }
        for (key, _) in BUILD_STEPS.into_iter().chain(FRONTEND_STEPS) {
            let text: String = lines
                .iter()
                .filter(|line| step_key(line.step) == Some(key))
                .flat_map(|line| [line.text.as_str(), "\n"])
                .collect();
            if text.is_empty() {
                continue;
            }
            add_output(build.deployment_id, key, &text).await?;
        }
        Ok(true)
    })
    .await
}

/// Adds a line to one step, when it does not have it yet.
pub(super) async fn say_in(deployment_id: u64, key: &str, line: &str) -> laravel::Result<()> {
    let steps = build_steps(deployment_id).await?;
    match steps.iter().find(|step| step.key == key) {
        Some(step) if !step.output.contains(line) => add_output(deployment_id, key, &format!("{line}\n")).await,
        _ => Ok(()),
    }
}

async fn add_output(deployment_id: u64, key: &str, text: &str) -> laravel::Result<()> {
    let id = i64::try_from(deployment_id)?;
    db::query!("UPDATE deployment_steps SET output = output || {text} WHERE deployment_id = {id} AND key = {key}")
        .statement()
        .await?;
    Ok(())
}

/// Adds a line to the step that runs, or to the first one, when no step has it yet.
async fn say_once(deployment_id: u64, line: &str) -> laravel::Result<()> {
    let steps = build_steps(deployment_id).await?;
    if steps.iter().any(|step| step.output.contains(line)) {
        return Ok(());
    }
    let running = steps.iter().find(|step| step.status == StepStatus::Running);
    let Some(step) = running.or(steps.first()) else {
        return Ok(());
    };
    add_output(deployment_id, &step.key, &format!("{line}\n")).await
}

/// Where each step of the agent shows on the page.
fn step_key(step: JobStep) -> Option<&'static str> {
    Some(match step {
        JobStep::Starting | JobStep::GettingCode => "build_code",
        JobStep::InstallingPackages | JobStep::GettingComposer => "build_packages",
        JobStep::PreparingApp => "build_prepare",
        JobStep::InstallingFrontend => "build_node",
        JobStep::BuildingFrontend => "build_frontend",
        JobStep::PackingRelease => "build_pack",
        _ => return None,
    })
}

/// Writes which steps are done and which one runs. Returns the build as it is now, or `None` when it is over.
async fn note_progress(build: &SiteBuild, job: Uuid, status: &JobStatus) -> laravel::Result<Option<SiteBuild>> {
    let report = status.build.clone().unwrap_or_default();
    db::transaction(async |_| {
        Site::query().lock_for_update().find_or_fail(build.site_id).await?;
        let Some(mut build) = SiteBuild::query()
            .filter(SiteBuild::id.eq(build.id) & SiteBuild::state.eq(BuildState::Running))
            .filter(SiteBuild::job_id.eq(job))
            .lock_for_update()
            .first()
            .await?
        else {
            return Ok(None);
        };
        let peak = i32::try_from(report.peak_mib).ok().filter(|peak| *peak > 0);
        if build.silent_since.is_some() || (peak.is_some() && build.peak_mib != peak) {
            update!(build {
                peak_mib: peak.or(build.peak_mib),
                silent_since: None::<Timestamp>,
            })
            .await?;
        }
        kept_packages::note(&mut build, &report).await?;
        if let Some(composer) = &status.composer {
            super::server_composers::remember(build.server_id, composer).await?;
        }
        let now = laravel::now().timestamp();
        for mut step in build_steps(build.deployment_id).await? {
            // The agent also says how long a step took that went wrong, before it says so.
            let is_now = status.state != JobState::Succeeded && step_key(status.step) == Some(step.key.as_str());
            let took = report
                .steps
                .iter()
                .find(|took| step_key(took.step) == Some(step.key.as_str()));
            match took {
                Some(took) if step.status != StepStatus::Ok && !is_now => {
                    let ms = i32::try_from(took.ms).unwrap_or(i32::MAX);
                    let began = now.minus(i64::from(ms).milliseconds());
                    update!(step {
                        status: StepStatus::Ok,
                        duration_ms: Some(ms),
                        started_at: Some(step.started_at.unwrap_or(began)),
                        finished_at: Some(now),
                    })
                    .await?;
                }
                _ if is_now && step.status == StepStatus::Pending => {
                    update!(step {
                        status: StepStatus::Running,
                        started_at: Some(now),
                    })
                    .await?;
                }
                _ => {}
            }
        }
        Ok(Some(build))
    })
    .await
}

pub(super) async fn build_steps(deployment_id: u64) -> laravel::Result<Vec<DeploymentStep>> {
    DeploymentStep::query()
        .filter(DeploymentStep::deployment_id.eq(deployment_id) & DeploymentStep::position.le(0))
        .order_by(DeploymentStep::position)
        .get()
        .await
}

/// `None` while it goes on.
fn end_of(status: &JobStatus, build: &SiteBuild, site: &Site, server: &Server) -> Option<End> {
    match status.state {
        JobState::Running => None,
        JobState::Unknown if status.finished_at.is_none() => None,
        JobState::Succeeded => {
            let report = status.build.clone().unwrap_or_default();
            Some(if report.release.is_some() {
                End::Built { report }
            } else {
                End::failed(
                    TroubleCode::Interrupted,
                    "The server did not say where the release is. Try again.",
                )
            })
        }
        JobState::Stopped => Some(match &build.stopped_by {
            Some(person) => End::Stopped(person.clone()),
            None => End::failed(TroubleCode::Interrupted, "The build was stopped on the server."),
        }),
        JobState::Failed | JobState::Unknown => Some(End::Failed {
            trouble: explain(status, build, site, server),
            step: step_key(status.step),
        }),
    }
}

/// Why it failed, in one sentence and only with what is certain.
fn explain(status: &JobStatus, build: &SiteBuild, site: &Site, server: &Server) -> BuildTrouble {
    let name = &server.name;
    let report = status.build.as_ref();
    let Some(problem) = status.problem else {
        return trouble(
            TroubleCode::Interrupted,
            "The build ended, and the server did not say why.",
        );
    };
    if let Some(trouble) = build_frontends::trouble(problem, report) {
        return trouble;
    }
    let (code, text) = match problem {
        JobProblem::MemoryLimit => (
            TroubleCode::Memory,
            format!(
                "This build needed more memory than the {} MB it may use.",
                build.memory_mib
            ),
        ),
        JobProblem::ServerMemory => {
            let free = report.and_then(|report| report.free_mib).unwrap_or_default();
            let needed = report.and_then(|report| report.needed_mib).unwrap_or_default();
            let text = format!(
                "{name} has {free} MB of free memory, and a build of this site needs {needed} MB. Try again when it is \
                 quieter, or build with GitHub Actions."
            );
            return BuildTrouble {
                needed_mib: Some(needed),
                free_mib: Some(free),
                ..trouble(TroubleCode::ServerMemory, text)
            };
        }
        JobProblem::DiskSpace => (
            TroubleCode::Disk,
            format!(
                "{name} has too little free disk space for a build. Sites and databases keep theirs. Free some space \
                 and try again, or build with GitHub Actions."
            ),
        ),
        JobProblem::DiskFiles => (
            TroubleCode::Disk,
            format!(
                "The disk of {name} cannot take enough new files for a build: it has too few free inodes. Remove files \
                 that nobody needs and try again, or build with GitHub Actions."
            ),
        ),
        JobProblem::TimeLimit => (
            TroubleCode::Time,
            "The build reached its limit of 15 minutes. Try again, or build with GitHub Actions.".to_owned(),
        ),
        JobProblem::MissingExtensions => {
            let missing = status.missing.clone();
            let text = match missing.as_slice() {
                [] => JobProblem::MissingExtensions.message_for_build().to_owned(),
                missing => format!(
                    "The new release needs ext-{}, and this site does not have {}.",
                    missing.join(", ext-"),
                    if missing.len() == 1 { "it" } else { "them" }
                ),
            };
            return BuildTrouble {
                missing,
                ..trouble(TroubleCode::Extension, text)
            };
        }
        JobProblem::PackagesNeedOtherPhp => (
            TroubleCode::Php,
            "The app or one of its packages does not work with the PHP version of this site. The log says which."
                .to_owned(),
        ),
        JobProblem::PackageSignIn => (
            TroubleCode::Token,
            if site.composer_auth.is_some() {
                "A package needs a sign-in, and the one of this site does not open it.".to_owned()
            } else {
                "A package needs a sign-in that this site does not have.".to_owned()
            },
        ),
        JobProblem::LockMismatch => (
            TroubleCode::Lock,
            "composer.lock does not fit composer.json. Run composer update on your computer and push both files."
                .to_owned(),
        ),
        JobProblem::NotLaravel => (
            TroubleCode::App,
            "The code is not a Laravel app with its files at the top.".to_owned(),
        ),
        JobProblem::CodeUsesLfs | JobProblem::CodeUsesSubmodules => {
            let what = if problem == JobProblem::CodeUsesLfs {
                "Git LFS"
            } else {
                "submodules"
            };
            (
                TroubleCode::CodeParts,
                format!(
                    "The repository uses {what}, and GitHub leaves those files out of its copy. Build with GitHub \
                     Actions instead."
                ),
            )
        }
        JobProblem::BuildCommandFailed | JobProblem::ComposerFailed | JobProblem::ReleaseIncomplete => (
            TroubleCode::Command,
            "A command of the build failed. The log says why.".to_owned(),
        ),
        JobProblem::CodeRefused => (TroubleCode::Code, problem.message_for_build().to_owned()),
        JobProblem::PackagesUnreachable | JobProblem::ComposerSource | JobProblem::CodeFailed => {
            (TroubleCode::Network, problem.message_for_build().to_owned())
        }
        JobProblem::Interrupted => (
            TroubleCode::Interrupted,
            "The build was cut off, for example by a restart of the server.".to_owned(),
        ),
        other => (TroubleCode::Server, other.message_for_build().to_owned()),
    };
    trouble(code, text)
}

/// What a build has to be still, so that its end counts. Before a worker has claimed it, only what still waits
/// can end; after that, only the one with this job.
#[derive(Clone, Copy)]
enum Of {
    /// It waits, and no server has it.
    Waiting,
    /// It waits with this release. A newer push can have taken its place, or another worker can have sent it.
    Release(u64),
    Job(Uuid),
}

/// Saves how it ended, tells it, and lets the next one begin.
async fn settle(id: u64, of: Of, end: End) -> laravel::Result<bool> {
    let Some(ended) = Box::pin(close(id, of, end)).await? else {
        return Ok(false);
    };
    Box::pin(tell(&ended)).await;
    Box::pin(go_on(ended.site_id)).await;
    Ok(true)
}

/// A build that [`close`] ended.
pub struct Ended {
    site_id: u64,
    server_id: u64,
    deployment_id: u64,
    /// Why, when it failed.
    reason: Option<String>,
}

/// The build, its steps and its deploy together. A deploy whose release is ready goes on.
async fn close(id: u64, of: Of, end: End) -> laravel::Result<Option<Ended>> {
    let reason = match &end {
        End::Failed { trouble, .. } => Some(trouble.text.clone()),
        _ => None,
    };
    // Boxed: with the transaction around it, this overflows a worker's stack in debug builds.
    let work = Box::pin(async {
        let known = SiteBuild::find_or_fail(id).await?;
        let site = Site::query().lock_for_update().find_or_fail(known.site_id).await?;
        let mut build = SiteBuild::query().lock_for_update().find_or_fail(id).await?;
        let mut deployment = Deployment::find_or_fail(build.deployment_id).await?;
        let the_same = match of {
            Of::Waiting => build.job_id.is_none(),
            Of::Release(release_id) => build.job_id.is_none() && deployment.release_id == release_id,
            Of::Job(job) => build.job_id == Some(job),
        };
        if !build.is_open() || !the_same {
            return Ok(None);
        }
        let now = laravel::now().timestamp();
        // The site goes away, and the release with it.
        let end = match end {
            End::Built { .. } if site.removing() => End::Stopped("Sokmo".to_owned()),
            end => end,
        };
        let state = match &end {
            End::Built { report } => {
                let made = report.release.as_ref().or_abort(500)?;
                update!(Release::query().filter(Release::id.eq(deployment.release_id)) {
                    artifact_digest: Some(made.sha256.as_str()),
                    artifact_size_bytes: i64::try_from(made.bytes).ok(),
                })
                .await?;
                update!(deployment {
                    status: DeploymentStatus::Queued
                })
                .await?;
                RunDeployment {
                    deployment: deployment.clone(),
                }
                .dispatch()
                .await?;
                BuildState::Built
            }
            End::Failed { trouble, step } => {
                let step = close_steps(build.deployment_id, *step, &trouble.text).await?;
                update!(deployment {
                    status: DeploymentStatus::Failed,
                    started_at: Some(deployment.started_at.unwrap_or(now)),
                    finished_at: Some(now),
                })
                .await?;
                update!(build {
                    problem: Some(Json(trouble.clone()))
                })
                .await?;
                tracing::info!(build_id = id, step, code = ?trouble.code, "a build failed");
                BuildState::Failed
            }
            End::Stopped(person) => {
                stop_steps(build.deployment_id, person).await?;
                update!(deployment {
                    status: DeploymentStatus::Failed,
                    started_at: Some(deployment.started_at.unwrap_or(now)),
                    finished_at: Some(now),
                    build_stopped: true,
                    // A person did it, so nobody needs a message.
                    told_at: Some(now),
                })
                .await?;
                update!(build {
                    stopped_by: Some(person.as_str())
                })
                .await?;
                BuildState::Stopped
            }
        };
        update!(build {
            state,
            finished_at: Some(now),
            silent_since: None::<Timestamp>,
        })
        .await?;
        Ok(Some(Ended {
            site_id: site.id,
            server_id: build.server_id,
            deployment_id: deployment.id,
            reason,
        }))
    });
    db::transaction(async move |_| work.await).await
}

pub async fn tell(ended: &Ended) {
    let deployment_id = ended.deployment_id;
    if let Some(reason) = &ended.reason {
        let step = DeploymentStep::query()
            .filter(DeploymentStep::deployment_id.eq(deployment_id) & DeploymentStep::status.eq(StepStatus::Failed))
            .value(DeploymentStep::key)
            .await;
        let stopped = Stopped {
            step: step.ok().flatten(),
            reason: Some(reason.clone()),
        };
        // The minute's check tries it again.
        if let Err(error) = Box::pin(deploy_news::tell(deployment_id, Some(stopped))).await {
            tracing::error!(deployment_id, %error, "could not tell how a build ended");
        }
    }
    next_on(ended.server_id).await;
}

/// Fails the step where it stopped, or the first that is not done, and skips the rest.
async fn close_steps(deployment_id: u64, failed: Option<&str>, reason: &str) -> laravel::Result<String> {
    let now = laravel::now().timestamp();
    let steps = DeploymentStep::query()
        .filter(DeploymentStep::deployment_id.eq(deployment_id))
        .order_by(DeploymentStep::position)
        .get()
        .await?;
    let at = steps
        .iter()
        .find(|step| Some(step.key.as_str()) == failed)
        .or_else(|| steps.iter().find(|step| step.status != StepStatus::Ok))
        .map(|step| step.id);
    let mut key = String::new();
    for mut step in steps {
        if Some(step.id) == at {
            key.clone_from(&step.key);
            let output = format!("{}{}\n", step.output, failure_message(reason));
            let began = step.started_at.unwrap_or(now);
            update!(step {
                status: StepStatus::Failed,
                output,
                started_at: Some(began),
                finished_at: Some(now),
                duration_ms: i32::try_from(now.duration_since(began).as_millis()).ok(),
            })
            .await?;
        } else if step.status != StepStatus::Ok {
            update!(step {
                status: StepStatus::Skipped,
                output: "An earlier step failed.\n",
                duration_ms: 0,
            })
            .await?;
        }
    }
    Ok(key)
}

async fn stop_steps(deployment_id: u64, person: &str) -> laravel::Result<()> {
    let steps = DeploymentStep::query()
        .filter(DeploymentStep::deployment_id.eq(deployment_id) & DeploymentStep::status.ne(StepStatus::Ok))
        .get()
        .await?;
    let now = laravel::now().timestamp();
    for mut step in steps {
        let (output, took) = match step.started_at {
            Some(began) => (
                format!(
                    "{}Stopped by {person}. The live release was not touched.\n",
                    step.output
                ),
                i32::try_from(now.duration_since(began).as_millis()).ok(),
            ),
            None => ("The build was stopped before.\n".to_owned(), Some(0)),
        };
        update!(step {
            status: StepStatus::Skipped,
            output,
            duration_ms: took,
        })
        .await?;
    }
    Ok(())
}

// A person stops it.

/// How often a stop looks again, when a worker sent the build in between.
const LOOKS: usize = 3;

/// Stops a build that waits or runs. The inner error is what the person reads.
pub async fn stop(remote: &dyn Remote, user: &User, deployment: &Deployment) -> laravel::Result<Result<(), String>> {
    for _ in 0..LOOKS {
        let Some(build) = SiteBuild::of(deployment.id).await?.filter(SiteBuild::is_open) else {
            break;
        };
        let site = Site::find_or_fail(build.site_id).await?;
        let mut packed = None;
        if let Some(job) = build.job_id {
            let server = Server::find_or_fail(build.server_id).await?;
            let stopped = match remote.connect(&server).await {
                Ok(connection) => stop_there(&connection, &build, &user.name)
                    .await
                    .map(|answer| (connection, answer)),
                Err(error) => Err(error),
            };
            let (connection, answer) = match stopped {
                Ok(stopped) => stopped,
                Err(error) => {
                    tracing::warn!(build_id = build.id, %error, "could not stop a build");
                    if jobs::newer(&error) {
                        return Ok(Err(jobs::newer_note(&server.name)));
                    }
                    return Ok(Err(format!(
                        "{} does not answer now, so the build goes on there. Try again in a minute.",
                        server.name
                    )));
                }
            };
            if let Some(JobAnswer::Job(status)) = answer {
                // It had failed before anybody stopped it, and what it lacked is worth more than who pressed Stop.
                if matches!(status.state, JobState::Failed | JobState::Unknown) && status.finished_at.is_some() {
                    Box::pin(note(remote, Some(connection), &build, job, &status, &site, &server)).await?;
                    break;
                }
                // Nobody asks the server again.
                Box::pin(note_progress(&build, job, &status)).await?;
                packed = (status.state == JobState::Succeeded).then_some((connection, job));
            }
        }
        let of = build.job_id.map_or(Of::Waiting, Of::Job);
        if Box::pin(settle(build.id, of, End::Stopped(user.name.clone()))).await?
            || (build.job_id.is_some() && stopped_by(build.id, &user.name).await?)
        {
            // Its release was ready a moment before, and no deploy takes it now.
            if let Some((connection, job)) = packed {
                discard(&connection, &build, job).await;
            }
            AuditLog::for_team(user, site.team_id, "site.build", &site.domain, "stopped", None).await?;
            return Ok(Ok(()));
        }
    }
    Ok(Err("This build has ended already.".to_owned()))
}

/// What stays after the last try goes with the next build of the server, or with the site.
async fn discard(connection: &Connection, build: &SiteBuild, job: Uuid) {
    for look in 1..=LOOKS {
        match jobs::discard_build(connection, &job.to_string()).await {
            Ok(()) => return,
            Err(error) => tracing::warn!(build_id = build.id, look, %error, "could not remove a stopped release"),
        }
    }
}

/// Whether a worker has seen this stop on the server and saved it, before the person's request did.
async fn stopped_by(build_id: u64, person: &str) -> laravel::Result<bool> {
    SiteBuild::query()
        .filter(SiteBuild::id.eq(build_id) & SiteBuild::state.eq(BuildState::Stopped))
        .filter(SiteBuild::stopped_by.eq(person))
        .exists()
        .await
}

/// Ends the job of the build on its server. One that still waits has none. Who wants it is saved before, because
/// a worker can see the end first.
async fn stop_there(connection: &Connection, build: &SiteBuild, person: &str) -> laravel::Result<Option<JobAnswer>> {
    if let Some(job) = build.job_id {
        let runs = SiteBuild::query()
            .filter(SiteBuild::id.eq(build.id) & SiteBuild::state.eq(BuildState::Running))
            .filter(SiteBuild::job_id.eq(job));
        update!(runs {
            stopped_by: Some(person)
        })
        .await?;
        let sent = build.sent_at.unwrap_or(build.updated_at);
        return jobs::stop_build_sent(connection, &job.to_string(), sent)
            .await
            .map(Some);
    }
    Ok(None)
}

// The deploy and the removal of the site ask.

/// The job that packed the release of this deploy on its server.
pub async fn packed(deployment_id: u64) -> laravel::Result<Option<String>> {
    let build = SiteBuild::of(deployment_id).await?;
    let build = build.filter(|build| build.state == BuildState::Built);
    Ok(build.and_then(|build| Some(build.job_id?.to_string())))
}

/// Whether no deploy works on the site, or only a build that has not become one yet.
pub(super) async fn only_building(site: &Site) -> laravel::Result<bool> {
    let open = SiteBuild::open().filter(SiteBuild::site_id.eq(site.id));
    let building = open.select_column(SiteBuild::deployment_id);
    let others = site
        .deployments()
        .filter(Deployment::status.is_in([DeploymentStatus::Queued, DeploymentStatus::Running]))
        .filter(Deployment::id.is_not_in(building));
    Ok(!others.exists().await?)
}

/// Before the removal of a site: ends its build, and removes a packed release that no deploy took.
pub(crate) async fn clear_for_removal(connection: &Connection, site: &Site) -> laravel::Result<()> {
    for look in 0.. {
        let open = SiteBuild::open().filter(SiteBuild::site_id.eq(site.id));
        let Some(build) = open.first().await? else {
            break;
        };
        if look == LOOKS {
            return Err(laravel::Error::msg("The build of this site did not end."));
        }
        stop_there(connection, &build, "Sokmo").await?;
        let of = build.job_id.map_or(Of::Waiting, Of::Job);
        Box::pin(settle(build.id, of, End::Stopped("Sokmo".to_owned()))).await?;
    }
    let last = SiteBuild::query()
        .filter(SiteBuild::site_id.eq(site.id) & SiteBuild::job_id.is_not_null())
        .order_by(SiteBuild::id.desc())
        .first()
        .await?;
    match last.and_then(|build| build.job_id) {
        Some(job) => jobs::discard_build(connection, &job.to_string()).await,
        None => Ok(()),
    }
}

/// The first extension that a build asked for and that Sokmo can add.
pub fn offered_extension(trouble: &BuildTrouble) -> Option<&'static Extension> {
    trouble
        .missing
        .iter()
        .filter_map(|name| Extension::of_composer(name))
        .find(|extension| extension.kind == ExtensionKind::Optional)
}
