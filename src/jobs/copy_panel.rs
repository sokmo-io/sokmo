use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::{claims, panel_copies};
use crate::services::{panel_dump::PanelDumper, public_http::Resolver};

/// Makes one copy of the panel's own database. An update of the panel waits for this queue, so no migration
/// runs into a dump.
#[derive(Queueable)]
pub struct CopyPanel {
    pub copy_id: u64,
}

impl CopyPanel {
    const TIMEOUT_MINUTES: i64 = 120;
}

#[job(
    name = "panel.copy",
    queue = "maintenance",
    tries = 1,
    timeout = CopyPanel::TIMEOUT_MINUTES.minutes(),
    unique_for = super::BACKUP_UNIQUE_MINUTES.minutes()
)]
impl CopyPanel {
    fn unique_id(&self) -> u64 {
        self.copy_id
    }

    async fn handle(self, dumper: Inject<PanelDumper>, resolver: Inject<Resolver>) -> laravel::Result<()> {
        let name = format!("panel:copy:{}", self.copy_id);
        let work = Box::pin(panel_copies::run(&dumper, &resolver, self.copy_id));
        claims::alone(&name, work).await
    }
}
