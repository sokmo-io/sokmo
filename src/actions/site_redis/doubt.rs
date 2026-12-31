//! What the server has after a change that did not end well: it can have done it all the same, so the panel asks it.
//! Until it answers, a Redis that may be there counts with the larger limit, and nobody changes it.

use laravel::db::{self, Builder};
use laravel::model::update;

use super::super::php_versions::away;
use super::{old_agent, status};
use crate::models::{RedisStep, Server, SetupStatus, Site, SiteRedis, SiteRedisChange};
use crate::services::jobs;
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

/// The same for all of them, when the panel is an older copy of itself. A change that was open can have ended since,
/// also one that still waited for the setup of its site.
pub async fn note_all() -> laravel::Result<()> {
    db::query!(
        "INSERT INTO site_redis (site_id, limit_mb, created_at, updated_at)
         SELECT site_id, limit_mb, now(), now() FROM site_redis_changes
         WHERE finished_at IS NULL AND kind IN ('add', 'limit') AND limit_mb IS NOT NULL
         ON CONFLICT (site_id) DO UPDATE SET limit_mb = greatest(site_redis.limit_mb, excluded.limit_mb)"
    )
    .insert()
    .await?;
    update!(SiteRedis::query() { unsure: true }).await?;
    Ok(())
}

/// Those that the server has to be asked about. One without a version ran perhaps, and did not answer just then.
fn open() -> Builder<SiteRedis> {
    SiteRedis::query().filter(SiteRedis::unsure.eq(true) | SiteRedis::version.is_null())
}

/// Asks the server which Redis it has, when that is not sure. Without an answer it stays so.
pub(super) async fn settle(remote: &dyn Remote, site: &Site, server: &Server) -> laravel::Result<()> {
    let unsure = open().filter(SiteRedis::site_id.eq(site.id));
    let Some(known) = unsure.clone().first().await? else {
        return Ok(());
    };
    // The answer takes a while, and it says nothing about a change that was lost meanwhile.
    let unsure = unsure.filter(SiteRedis::id.eq(known.id) & SiteRedis::updated_at.eq(known.updated_at));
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
    if has.horizon.is_some() {
        unknown_horizon(site).await?;
    }
    if has.removing {
        // Another look can have seen the end of it meanwhile.
        if !unsure.exists().await? {
            return Ok(());
        }
        if let Err(error) = remove_again(remote, site, server).await {
            tracing::warn!(site_id = site.id, %error, "could not finish the removal of a Redis");
        }
        return Ok(());
    }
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

/// A panel that is an older copy of itself does not know that Horizon was chosen since. The queue has to stay until a
/// setup has brought the usual workers back.
async fn unknown_horizon(site: &Site) -> laravel::Result<()> {
    let missed = Site::id.eq(site.id) & Site::horizon.eq(false) & Site::horizon_there.eq(false);
    let missed = Site::query().filter(missed & Site::setup_status.is_in(SetupStatus::RESTING));
    update!(missed {
        horizon_there: true,
        setup_waiting_at: laravel::now(),
    })
    .await?;
    Ok(())
}

/// The server was cut off while it deleted a Redis. It goes on with that, and the next look sees the end. Until then the
/// room is not free there, so the row stays. This can arrive late, so it never takes a Redis that came after it.
async fn remove_again(remote: &dyn Remote, site: &Site, server: &Server) -> laravel::Result<()> {
    let connection = remote.connect(server).await?;
    let id = laravel::str::uuid7().to_string();
    jobs::start(&connection, &jobs::remove_redis(&id, site, true)).await?;
    Ok(())
}

/// The same for every site, a few at a time. Each one that was asked goes to the end of the line. A change that is open
/// asks at its own end.
pub(super) async fn settle_all(remote: &dyn Remote) -> laravel::Result<()> {
    let changing = SiteRedisChange::open().pluck(SiteRedisChange::site_id).await?;
    let next = open()
        .filter(SiteRedis::site_id.is_in(Server::site_ids()))
        .filter(SiteRedis::site_id.is_in(Site::work_ids()))
        .filter(SiteRedis::site_id.is_not_in(changing))
        .order_by(SiteRedis::updated_at)
        .limit(20)
        .get()
        .await?;
    for mut redis in next {
        let Some(site) = Site::for_job(redis.site_id).await? else {
            continue;
        };
        update!(redis {
            updated_at: laravel::now()
        })
        .await?;
        let server = Server::find_or_fail(site.server_id).await?;
        settle(remote, &site, &server).await?;
    }
    Ok(())
}
