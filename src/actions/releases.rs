use laravel::db;

use crate::models::{Deployment, Release, Site};
use crate::services::{commands, remote::Connection};

pub async fn kept(site: &Site) -> laravel::Result<Vec<Release>> {
    site.releases()
        .filter(Release::kept_position.is_not_null())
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

pub async fn repeated(site: &Site) -> laravel::Result<Vec<u64>> {
    let kept = kept(site).await?;
    Ok(kept
        .iter()
        .filter(|r| kept.iter().any(|other| other.id != r.id && other.sha == r.sha))
        .map(|r| r.id)
        .collect())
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
