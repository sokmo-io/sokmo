//! What the server has after a change that did not end well: it can have done it all the same, so the panel asks it.
//! Until it answers, a Redis that may be there counts with the larger limit, and nobody changes it.

use laravel::db;
use laravel::model::update;

use super::super::php_versions::away;
use super::{old_agent, status};
use crate::models::{RedisStep, Server, Site, SiteRedis, SiteRedisChange};
use crate::services::remote::Remote;

const MIB: u64 = 1024 * 1024;

/// Notes that nobody knows now what is there. A job that was never sent changed nothing.
pub(super) async fn note(change: &SiteRedisChange) -> laravel::Result<()> {
    if change.step != RedisStep::Server || change.job_id.is_none() {
        return Ok(());
    }
    let site = i64::try_from(change.site_id)?;
    let Some(asked) = change.limit_mb else {
        update!(SiteRedis::query().filter(SiteRedis::site_id.eq(change.site_id)) { unsure: true }).await?;
        return Ok(());
    };
    db::query!(
        "INSERT INTO site_redis (site_id, limit_mb, unsure, created_at, updated_at)
         VALUES ({site}, {asked}, true, now(), now())
         ON CONFLICT (site_id) DO UPDATE SET limit_mb = greatest(site_redis.limit_mb, excluded.limit_mb),
            unsure = true, updated_at = now()"
    )
    .insert()
    .await?;
    Ok(())
}

/// The same for all of them, when the panel is an older copy of itself. A change that was open can have ended since.
pub async fn note_all() -> laravel::Result<()> {
    db::query!(
        "INSERT INTO site_redis (site_id, limit_mb, created_at, updated_at)
         SELECT site_id, limit_mb, now(), now() FROM site_redis_changes
         WHERE finished_at IS NULL AND kind = 'add' AND step <> 'setup' AND limit_mb IS NOT NULL
         ON CONFLICT (site_id) DO NOTHING"
    )
    .insert()
    .await?;
    update!(SiteRedis::query() { unsure: true }).await?;
    Ok(())
}

/// Asks the server which Redis it has, when that is not sure. Without an answer it stays so.
pub(super) async fn settle(remote: &dyn Remote, site: &Site, server: &Server) -> laravel::Result<()> {
    let unsure = SiteRedis::query().filter(SiteRedis::site_id.eq(site.id) & SiteRedis::unsure.eq(true));
    let Some(known) = unsure.clone().first().await? else {
        return Ok(());
    };
    if old_agent(server).is_some() || away(server).is_some() {
        return Ok(());
    }
    let has = match status(remote, site, server).await {
        Ok(has) => has,
        Err(error) => {
            tracing::warn!(site_id = site.id, %error, "could not ask which Redis a site has");
            return Ok(());
        }
    };
    let Some(limit) = has.limit_bytes else {
        unsure.delete().await?;
        return Ok(());
    };
    if let Ok(limit) = i32::try_from(limit / MIB)
        && limit > 0
    {
        update!(unsure {
            limit_mb: limit,
            unsure: false,
            version: has.version.or(known.version),
        })
        .await?;
    }
    Ok(())
}

/// The same for every site, a few at a time. Each one that was asked goes to the end of the line.
pub(super) async fn settle_all(remote: &dyn Remote) -> laravel::Result<()> {
    let next = SiteRedis::query()
        .filter(SiteRedis::unsure.eq(true))
        .order_by(SiteRedis::updated_at)
        .limit(20)
        .get()
        .await?;
    for mut redis in next {
        update!(redis {
            updated_at: laravel::now()
        })
        .await?;
        let site = Site::find_or_fail(redis.site_id).await?;
        let server = Server::find_or_fail(site.server_id).await?;
        settle(remote, &site, &server).await?;
    }
    Ok(())
}
