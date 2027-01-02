use laravel::db;

use super::status_report::array;
use crate::models::{Site, SiteMove};

/// The server a site's database is on.
pub(crate) fn database_server(site: &Site) -> u64 {
    site.database_server_id.unwrap_or(site.server_id)
}

/// Locks sites that get a backup or a restore. Their servers come first, as for a deploy: a new row holds
/// its server, so the other way round this and a deploy could wait for each other.
pub(super) async fn lock_sites(ids: &[u64]) -> laravel::Result<Vec<Site>> {
    lock_in(ids, Site::query()).await
}

pub(super) async fn lock_for_backup(ids: &[u64]) -> laravel::Result<Vec<Site>> {
    lock_in(ids, Site::for_work()).await
}

pub(super) async fn lock_for_schedule(site_id: u64) -> laravel::Result<Option<Site>> {
    let eligible = Site::for_work().filter(Site::id.is_not_in(SiteMove::sites()));
    Ok(lock_in(&[site_id], eligible)
        .await?
        .pop()
        .filter(|site| !site.removing()))
}

async fn lock_in(ids: &[u64], sites: db::Builder<Site>) -> laravel::Result<Vec<Site>> {
    let listed = array(ids);
    let servers: Vec<(i64,)> = db::query!(
        "SELECT id FROM servers WHERE id IN (
            SELECT COALESCE(database_server_id, server_id) FROM sites WHERE id = ANY({listed}::bigint[])
         ) ORDER BY id FOR KEY SHARE"
    )
    .select_as()
    .await?;
    let sites = sites
        .filter(Site::id.is_in(ids))
        .order_by(Site::id)
        .lock_for_update()
        .get()
        .await?;
    let held = |site: &Site| {
        servers
            .iter()
            .any(|(id,)| u64::try_from(*id) == Ok(database_server(site)))
    };
    if !sites.iter().all(held) {
        // Its database went to another server a moment ago. The next try sees that.
        return Err(laravel::abort(409));
    }
    Ok(sites)
}
