//! The changes of a site that take a while, on its server or in its settings.

use laravel::db;

use crate::models::{RedisStep, Site, SiteMove, SitePhpChange, SiteRedisChange};

/// Whether the site is moving or its PHP or Redis is changing. Nothing else may touch the site meanwhile. A Redis that
/// waits for the setup of a new site has not begun, and the setup would wait for it forever.
pub async fn running(site_id: u64) -> laravel::Result<bool> {
    let php = SitePhpChange::query().filter(SitePhpChange::site_id.eq(site_id) & SitePhpChange::busy());
    let redis = SiteRedisChange::open()
        .filter(SiteRedisChange::site_id.eq(site_id) & SiteRedisChange::step.ne(RedisStep::Setup));
    Site::query()
        .filter(Site::id.eq(site_id) & (db::exists(php) | db::exists(redis) | Site::id.is_in(SiteMove::sites())))
        .exists()
        .await
}
