//! What the page of a site says before its first deploy: which settings of the app are done already.

use serde::Serialize;

use crate::actions::{baseline, environments, site_redis};
use crate::models::{RedisPlaces, Site};

#[derive(Debug, Serialize)]
pub struct BeforeFirstDeploy {
    /// The keys that have the value from Sokmo. One that a person changed is not among them.
    filled: Vec<&'static str>,
    /// The app has a key of its own. Without one the first deploy makes it.
    app_key: bool,
    /// The cache, the queue and the sessions that Sokmo chose are in the site's database.
    in_database: bool,
    /// What is in the Redis of the site instead.
    in_redis: RedisPlaces,
    /// Nothing of this team is live yet, so somebody sees these steps for the first time.
    first_site: bool,
}

impl BeforeFirstDeploy {
    pub async fn load(site: &Site) -> laravel::Result<Option<Self>> {
        if site.current_release_id.is_some() {
            return Ok(None);
        }
        let live = Site::query()
            .filter(Site::team_id.eq(site.team_id))
            .filter(Site::current_release_id.is_not_null())
            .exists()
            .await?;
        Ok(Some(Self {
            filled: baseline::kept(site).await?,
            app_key: environments::has_app_key(site),
            in_database: site.database != "none",
            in_redis: if site_redis::is_connected(site) {
                site_redis::places(site)
            } else {
                RedisPlaces::default()
            },
            first_site: !live,
        }))
    }
}
