use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::favicons;
use crate::models::Site;
use crate::services::public_http::Resolver;

#[derive(Queueable)]
pub struct FetchFavicon {
    #[serde(rename = "site")]
    pub site_id: u64,
}

// Longer than the 4-minute checks that may run first on this queue, plus its own 30 seconds.
#[job(name = "sites.fetch-favicon", queue = "background", tries = 1, timeout = 30.seconds(), unique_for = 15.minutes())]
impl FetchFavicon {
    fn unique_id(&self) -> u64 {
        self.site_id
    }

    async fn handle(self, resolver: Inject<Resolver>) -> laravel::Result<()> {
        let Some(site) = Site::for_job(self.site_id).await? else {
            return Ok(());
        };
        favicons::fetch(&site, &resolver).await
    }
}
