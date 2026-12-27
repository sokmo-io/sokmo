//! Backups, restores and their storage.

use super::Told;
use crate::models::BackupEvery;

pub(super) fn words(told: &Told) -> Option<String> {
    let target = told.target;
    let over_mcp = told.over_mcp;
    Some(match (told.action, told.result) {
        ("backup.delete", "started") => format!("asked to delete a backup of {target}."),
        ("storage.attach", "succeeded") => {
            let site = told.text("site");
            format!(
                "attached the storage connection {target} to {}.",
                site.unwrap_or("a site")
            )
        }
        ("backup.plan", _) => {
            let every = told.read::<BackupEvery>("every").unwrap_or_default();
            match every {
                BackupEvery::Off => format!("turned off the backups of {target}{over_mcp}."),
                _ => format!("set the backups of {target} to {}{over_mcp}.", every.words()),
            }
        }
        ("backup.expire", _) => format!("deleted {target}."),
        ("backup.check", _) => format!("couldn’t open {target}."),
        ("backup.finish", "stopped") => format!("stopped the backup of {target}."),
        ("restore.finish", "succeeded") => format!("restored a backup of {target} into a new database."),
        ("restore.finish", "stopped") => format!("stopped the restore of {target}."),
        ("restore.tested", "succeeded") => format!("tested the newest backup of {target}, and it restores."),
        ("restore.tested", "failed") => format!("tested the newest backup of {target}, and it does not restore."),
        ("restore.tested", _) => format!("did not finish the restore test of {target}."),
        _ => return None,
    })
}
