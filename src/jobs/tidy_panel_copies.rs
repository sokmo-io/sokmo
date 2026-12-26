use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::panel_copies;
use crate::services::public_http::Resolver;

/// Removes old copies of the panel from storage, and what failed ones left there.
#[derive(Queueable)]
pub struct TidyPanelCopies;

#[job(
    name = "panel.tidy-copies",
    queue = "background",
    tries = 1,
    timeout = 30.minutes(),
    unique_for = 31.minutes()
)]
impl TidyPanelCopies {
    async fn handle(self, resolver: Inject<Resolver>) -> laravel::Result<()> {
        Box::pin(panel_copies::tidy(&resolver)).await
    }
}
