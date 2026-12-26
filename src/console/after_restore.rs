use laravel::console::{Console, command};

use crate::actions::after_restore;

/// End what was unfinished in an older copy of the panel. The restore script runs this before the panel starts.
#[command("sokmo:after-restore")]
pub async fn close_unfinished(console: &mut Console) -> laravel::Result<()> {
    for (kind, count) in Box::pin(after_restore::close_unfinished()).await? {
        console.line(format!("{kind}: {count}"));
    }
    Ok(())
}
