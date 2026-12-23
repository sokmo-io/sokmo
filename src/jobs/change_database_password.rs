use laravel::config::Section;
use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::database_passwords;
use crate::config::sokmo::Sokmo;
use crate::services::remote::Remote;

/// Gives an app a new password for its database, or puts the old one back. When it stops halfway, the
/// minute's check sends it again.
#[derive(Queueable)]
pub struct ChangeDatabasePassword {
    pub change_id: u64,
}

#[job(name = "sites.change_database_password", queue = "high", tries = 1, timeout = 30.minutes())]
impl ChangeDatabasePassword {
    async fn handle(self, remote: Inject<dyn Remote>, config: Section<Sokmo>) -> laravel::Result<()> {
        Box::pin(database_passwords::advance(
            &*remote,
            &config.deploy_options(),
            self.change_id,
        ))
        .await
    }
}
