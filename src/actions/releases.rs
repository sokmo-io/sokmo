use std::sync::Arc;
use std::time::Duration;

use laravel::model::update;
use laravel::time::ToSpan;
use laravel::{cache, db};

use crate::models::{DaemonKind, Deployment, DeploymentStatus, Release, Server, Site};
use crate::services::{
    commands,
    remote::{Connection, Remote},
};

/// What a server says about the live release of a site.
pub(crate) struct Live {
    /// `None` when nothing is live yet.
    pub release_id: Option<u64>,
    /// The parts of the app that run another release, each once, with the folder of that release.
    pub behind: Vec<(DaemonKind, String)>,
    /// The server could not say what every part runs.
    pub unsure: bool,
}

impl Live {
    pub fn running(&self) -> Option<String> {
        self.behind.first().map(|(_, folder)| folder.clone())
    }

    /// Nothing was seen that runs another release, and not everything was seen.
    pub fn says_nothing(&self) -> bool {
        self.unsure && self.behind.is_empty()
    }
}

/// `None` when the server does not answer in time, or names a release that this site does not have.
pub(crate) async fn live(remote: &dyn Remote, site: &Site) -> laravel::Result<Option<Live>> {
    let server = Server::query()
        .filter(Server::id.eq(site.server_id) & Server::team_id.eq(site.team_id))
        .first_or_fail()
        .await?;
    let read = async {
        let connection = remote.connect_for_poll(&server).await?;
        let command = commands::read_current(&site.target()?, connection.agent());
        commands::capture_data(&*connection.runner, &command).await
    };
    let Ok(Ok(output)) = tokio::time::timeout(Duration::from_secs(8), read).await else {
        return Ok(None);
    };
    let Some((current, processes)) = output.lines.split_first().filter(|_| output.succeeded) else {
        return Ok(None);
    };
    if current == "absent" {
        return Ok(Some(Live {
            release_id: None,
            behind: Vec::new(),
            unsure: false,
        }));
    }
    let releases = format!("{}/releases/", site.base_dir());
    let Some(folder) = current
        .strip_prefix("releases/")
        .or_else(|| current.strip_prefix(&releases))
    else {
        return Ok(None);
    };
    let mut behind: Vec<(DaemonKind, String)> = Vec::new();
    let mut unsure = false;
    for line in processes {
        let Some((part, path)) = line.split_once(' ') else {
            continue;
        };
        let kind = if part == "web" {
            DaemonKind::Web
        } else {
            DaemonKind::Worker
        };
        unsure |= path == "?";
        // Linux says so when the folder of a process is gone.
        let path = path.strip_suffix(" (deleted)").unwrap_or(path);
        if let Some(runs) = path.strip_prefix(&releases)
            && runs != folder
            && sokmo_engine::target::parse_release_folder(runs).is_ok()
            && behind.iter().all(|(known, _)| *known != kind)
        {
            behind.push((kind, runs.to_owned()));
        }
    }
    let id = id_for_folder(site, folder).await?;
    Ok(id.map(|id| Live {
        release_id: Some(id),
        behind,
        unsure,
    }))
}

/// Looks again after a restart whether the app still runs an old release.
pub(crate) async fn refresh_running(remote: &dyn Remote, site: &Site) -> laravel::Result<()> {
    if let Some(live) = live(remote, site).await?.filter(|live| !live.says_nothing()) {
        update!(Site::query().filter(Site::id.eq(site.id) & Site::current_release_id.eq(live.release_id)) {
            running_release: live.running(),
        })
        .await?;
    }
    Ok(())
}

pub async fn kept(site: &Site) -> laravel::Result<Vec<Release>> {
    kept_by(site.id).await
}

/// [`kept`] for a page, which reads them once for all that it shows.
#[laravel::once]
pub async fn kept_on_page(site_id: u64) -> laravel::Result<Arc<Vec<Release>>> {
    Ok(Arc::new(kept_by(site_id).await?))
}

async fn kept_by(site_id: u64) -> laravel::Result<Vec<Release>> {
    Release::query()
        .filter(Release::site_id.eq(site_id) & Release::kept_position.is_not_null())
        .order_by(Release::kept_position)
        .order_by(Release::id.desc())
        .get()
        .await
}

async fn read(connection: &Connection, site: &Site) -> laravel::Result<Vec<String>> {
    let command = sokmo_engine::deploy::list_releases(&connection.target, site.target()?)?;
    let report = commands::capture_data(&*connection.runner, &command).await?;
    whole(&report.lines)
        .filter(|_| report.succeeded)
        .ok_or_else(|| laravel::Error::msg("Incomplete release list."))
}

/// The names in a list that is there to its end.
fn whole(lines: &[String]) -> Option<Vec<String>> {
    let (end, names) = lines.split_last()?;
    let valid = |name: &String| sokmo_engine::target::parse_release_folder(name).is_ok();
    (end == "end" && names.iter().all(valid)).then(|| names.to_vec())
}

async fn save(site: &Site, names: &[String]) -> laravel::Result<()> {
    let site_id = i64::try_from(site.id)?;
    let names = serde_json::to_string(names)?;
    db::query!(
        "WITH kept AS (
            SELECT name, position::integer FROM jsonb_array_elements_text({names}::jsonb)
            WITH ORDINALITY AS folders(name, position)
        ), positions AS (
            SELECT r.id, kept.position FROM releases r
            LEFT JOIN kept ON kept.name = concat_ws('-', r.sha, r.build_id)
            WHERE r.site_id = {site_id}
              AND (r.kept_position IS NOT NULL OR r.sha IN (SELECT split_part(name, '-', 1) FROM kept))
        )
        UPDATE releases SET kept_position = positions.position FROM positions
        WHERE releases.id = positions.id AND releases.kept_position IS DISTINCT FROM positions.position"
    )
    .update()
    .await?;
    Ok(())
}

pub async fn refresh(connection: &Connection, site: &Site) -> laravel::Result<()> {
    let names = read(connection, site).await?;
    save(site, &names).await
}

async fn latest(site: &Site) -> laravel::Result<Option<u64>> {
    site.deployments()
        .order_by(Deployment::id.desc())
        .value(Deployment::id)
        .await
}

/// One command for all of them. It can overlap a whole deployment, so the list of a site with a newer run
/// is thrown away, and that site is asked again in the next check. One that does not answer has its hour too:
/// it would take the time of the others.
pub async fn poll(connection: &Connection, sites: &[Site]) -> laravel::Result<()> {
    let mut asked = Vec::new();
    let mut targets = Vec::new();
    for site in sites {
        if site.removing() || !site.releases().exists().await? {
            continue;
        }
        let before = latest(site).await?;
        if super::deployments::active(site).await? {
            continue;
        }
        match site.target() {
            Ok(target) => {
                asked.push((site, before));
                targets.push(target);
            }
            Err(error) => tracing::warn!(site_id = site.id, %error, "could not ask for the kept releases"),
        }
    }
    if asked.is_empty() {
        return Ok(());
    }
    let command = sokmo_engine::deploy::list_releases_of(&connection.target, targets)?;
    let report = commands::capture_data(&*connection.runner, &command).await?;
    for (site, before) in asked {
        let begin = format!("site {}", site.id);
        let Some(at) = report.lines.iter().position(|line| *line == begin) else {
            continue;
        };
        let rest = &report.lines[at + 1..];
        let next = rest.iter().position(|line| line.starts_with("site "));
        let names = whole(&rest[..next.unwrap_or(rest.len())]);
        if names.is_none() {
            tracing::warn!(site_id = site.id, "the list of kept releases is not whole");
        }
        let saved = db::transaction(async |_| {
            if let Some(locked) = Site::query().lock_for_update().find(site.id).await?
                && locked.server_id == site.server_id
                && locked.base_dir() == site.base_dir()
                && latest(&locked).await? == before
                && !super::deployments::active(&locked).await?
            {
                if let Some(names) = &names {
                    save(&locked, names).await?;
                }
                // Still under the lock: a deploy that begins after it can ask for the next check.
                note_read(site.id).await;
            }
            Ok(())
        })
        .await;
        if let Err(error) = saved {
            tracing::warn!(site_id = site.id, %error, "could not save the kept releases");
        }
    }
    if !report.succeeded {
        return Err(laravel::Error::msg(format!("The list ended early ({}).", report.exit)));
    }
    Ok(())
}

fn read_key(site_id: u64) -> String {
    format!("site:{site_id}:releases-read")
}

/// In a transaction of its own: the cache may be in the same database, and an error there must not undo the rest.
async fn note_read(site_id: u64) {
    let noted = db::transaction(async |_| {
        cache::put(&read_key(site_id), true, 55.minutes()).await?;
        Ok(())
    })
    .await;
    if let Err(error) = noted {
        tracing::warn!(site_id, %error, "could not note when the kept releases were read");
    }
}

/// Without the cache, all of them.
pub(super) async fn not_read_lately(sites: Vec<Site>) -> Vec<Site> {
    let read = cache::many::<bool>(sites.iter().map(|site| read_key(site.id))).await;
    let read = read.unwrap_or_default();
    let mut read = read.into_iter().map(|read| read.is_some());
    sites.into_iter().filter(|_| !read.next().unwrap_or(false)).collect()
}

/// The next regular check asks for this site again, and does not wait for the hour.
pub async fn read_soon(site_id: u64) {
    if let Err(error) = cache::forget(&read_key(site_id)).await {
        tracing::warn!(site_id, %error, "could not ask for the kept releases soon");
    }
}

/// The releases on the server whose commit is there more than once, for a page.
pub async fn repeated(site: &Site) -> laravel::Result<Vec<u64>> {
    let kept = kept_on_page(site.id).await?;
    Ok(kept
        .iter()
        .filter(|r| kept.iter().any(|other| other.id != r.id && other.sha == r.sha))
        .map(|r| r.id)
        .collect())
}

/// The folders on the server of releases that were deployed here and never worked.
pub(crate) async fn never_worked(site: &Site) -> laravel::Result<Vec<String>> {
    let deployed = |statuses: Vec<DeploymentStatus>| {
        site.deployments()
            .filter(Deployment::status.is_in(statuses))
            .select_column(Deployment::release_id)
    };
    let releases = site
        .releases()
        .filter(Release::kept_position.is_not_null())
        .filter(Release::id.is_in(deployed(vec![DeploymentStatus::Failed, DeploymentStatus::RolledBack])))
        .filter(Release::id.is_not_in(deployed(vec![DeploymentStatus::Succeeded])))
        .get()
        .await?;
    Ok(releases.iter().map(Release::folder).collect())
}

pub async fn id_for_folder(site: &Site, folder: &str) -> laravel::Result<Option<u64>> {
    let Ok((sha, build_id)) = sokmo_engine::target::parse_release_folder(folder) else {
        return Ok(None);
    };
    let releases = site.releases().filter(Release::sha.eq(sha));
    match build_id {
        Some(id) => releases.filter(Release::build_id.eq(id)),
        None => releases.filter(Release::build_id.is_null()),
    }
    .value(Release::id)
    .await
}
