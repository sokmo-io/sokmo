use std::sync::Arc;
use std::time::Duration;

use laravel::db;
use laravel::model::update;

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
    let mut report = commands::capture_data(&*connection.runner, &command).await?;
    if !report.succeeded
        || report.lines.pop().as_deref() != Some("end")
        || report
            .lines
            .iter()
            .any(|name| sokmo_engine::target::parse_release_folder(name).is_err())
    {
        return Err(laravel::Error::msg("Incomplete release list."));
    }
    Ok(report.lines)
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

/// A poll can overlap a whole deployment. Discard its snapshot if a newer run started.
pub async fn poll(connection: &Connection, site: &Site) -> laravel::Result<()> {
    if site.removing() || !site.releases().exists().await? {
        return Ok(());
    }
    let before = latest(site).await?;
    if super::deployments::active(site).await? {
        return Ok(());
    }
    let names = read(connection, site).await?;
    db::transaction(async |_| {
        if let Some(locked) = Site::query().lock_for_update().find(site.id).await?
            && locked.server_id == site.server_id
            && locked.base_dir() == site.base_dir()
            && latest(&locked).await? == before
            && !super::deployments::active(&locked).await?
        {
            save(&locked, &names).await?;
        }
        Ok(())
    })
    .await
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
