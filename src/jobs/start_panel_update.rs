use laravel::container::Inject;
use laravel::queue::{Attempt, Queueable, job};
use laravel::time::ToSpan;

use crate::actions::panel_updates;
use crate::models::{PanelUpdate, PanelUpdateStatus};
use crate::services::panel_updater::PanelUpdater;

/// Starts the waiting panel update as soon as no deploy or setup runs. Not on a queue that the
/// update holds back.
#[derive(Queueable)]
pub struct StartPanelUpdate;

#[job(name = "panel.start_update", queue = "background", timeout = 1.minutes(), retry_for = 5.hours(), backoff = 10.seconds(), unique_for = 5.hours())]
impl StartPanelUpdate {
    async fn handle(self, attempt: &Attempt, updater: Inject<PanelUpdater>) -> laravel::Result<()> {
        let Some(mut run) = PanelUpdate::active().await? else {
            return Ok(());
        };
        if run.status != PanelUpdateStatus::Waiting {
            return Ok(());
        }
        if panel_updates::ready(&mut run).await? {
            return panel_updates::hand_over(&mut run, &updater).await;
        }
        attempt.release(3.seconds());
        Ok(())
    }
}
