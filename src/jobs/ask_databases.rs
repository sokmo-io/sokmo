use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::database_answers;
use crate::services::remote::Remote;

/// Asks each server whether the database programs of its sites take connections.
#[derive(Queueable)]
pub struct AskDatabases;

#[job(name = "servers.ask-databases", queue = "background", tries = 1, timeout = 4.minutes(), unique_for = 5.minutes())]
impl AskDatabases {
    async fn handle(self, remote: Inject<dyn Remote>) -> laravel::Result<()> {
        Box::pin(database_answers::ask_all(&*remote)).await
    }
}
