//! The changes of a site that take a while, on its server or in its settings.

use laravel::db;
use laravel::prelude::*;

/// Whether the PHP or the Redis of the site is being changed. Nothing else may touch the site meanwhile. A Redis that
/// waits for the setup of a new site has not begun, and the setup would wait for it forever.
pub async fn running(site_id: u64) -> laravel::Result<bool> {
    let site = i64::try_from(site_id)?;
    let (found,): (bool,) = db::query!(
        "SELECT EXISTS (
            SELECT FROM site_php_changes WHERE site_id = {site} AND state IN ('queued', 'running')
        ) OR EXISTS (
            SELECT FROM site_redis_changes WHERE site_id = {site} AND finished_at IS NULL AND step <> 'setup'
        )"
    )
    .select_one_as()
    .await?
    .or_abort(500)?;
    Ok(found)
}
