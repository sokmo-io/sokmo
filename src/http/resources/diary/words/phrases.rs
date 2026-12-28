//! Actions whose sentence is the action and its target, without more.

use super::Told;

pub(super) fn words(told: &Told) -> Option<String> {
    let (_, done, tried) = PHRASES.iter().find(|(action, ..)| *action == told.action)?;
    let words = if matches!(told.result, "denied" | "failed") {
        format!("tried to {tried}")
    } else {
        (*done).to_owned()
    };
    let target = readable_target(told.target);
    let space = if target.is_empty() { "" } else { " " };
    Some(format!("{words}{space}{target}{}.", told.over_mcp))
}

/// A call can name a site the team does not have. The log then keeps its raw id, such as `site:4`.
fn readable_target(target: &str) -> String {
    match target.split_once(':') {
        Some((kind @ ("site" | "server"), id)) => format!("an unknown {kind} (#{id})"),
        _ => target.to_owned(),
    }
}

/// An action, what was done and what was tried. Its target follows both.
const PHRASES: &[(&str, &str, &str)] = &[
    ("agent.configure", "configured the agent on", "configure the agent on"),
    ("agent.update", "updated the agent on", "update the agent on"),
    ("app_log", "read the app log of", "read the app log of"),
    (
        "create_database",
        "queued database setup for",
        "queue database setup for",
    ),
    ("create_site", "created the site", "create the site"),
    ("deploy_log", "read the deploy log of", "read the deploy log of"),
    ("deploy_site", "started a deploy of", "deploy"),
    ("dns_status", "checked the DNS of", "check the DNS of"),
    ("get_env", "revealed a Config value on", "reveal a Config value on"),
    (
        "environment.reveal",
        "revealed a Config value on",
        "reveal a Config value on",
    ),
    (
        "inspect_repository",
        "looked into a repository",
        "look into a repository",
    ),
    ("list_branches", "listed the branches of", "list the branches of"),
    (
        "list_env",
        "listed the environment keys on",
        "list the environment keys on",
    ),
    (
        "list_repositories",
        "listed the GitHub repositories",
        "list the GitHub repositories",
    ),
    (
        "notification_channel.create",
        "added the notification channel",
        "add the notification channel",
    ),
    (
        "notification_channel.delete",
        "removed the notification channel",
        "remove the notification channel",
    ),
    (
        "notification_channel.test",
        "asked for a test message to",
        "ask for a test message to",
    ),
    (
        "notification_channel.update",
        "changed the notification channel",
        "change the notification channel",
    ),
    (
        "outage.react",
        "said \u{201c}I am on it\u{201d} for",
        "say \u{201c}I am on it\u{201d} for",
    ),
    (
        "outage.withdraw",
        "is no longer on the outage of",
        "take back \u{201c}I am on it\u{201d} for",
    ),
    (
        "panel.heartbeat.remove",
        "turned off the ping to",
        "turn off the ping to",
    ),
    ("panel.heartbeat.set", "set up the ping to", "set up the ping to"),
    ("queue_status", "checked the queue on", "check the queue on"),
    ("restart_daemon", "restarted a process of", "restart a process of"),
    ("retry_failed_job", "retried failed jobs on", "retry failed jobs on"),
    ("site.queue.retry", "retried failed jobs on", "retry failed jobs on"),
    ("rollback_site", "asked for a rollback of", "roll back"),
    ("run_command", "ran an app command on", "run an app command on"),
    ("server_metrics", "checked the metrics for", "check the metrics for"),
    (
        "server.database_install",
        "installed a database on",
        "install a database on",
    ),
    (
        "server.database_restart",
        "restarted a database program on",
        "restart a database program on",
    ),
    (
        "server.database_start",
        "started a database program on",
        "start a database program on",
    ),
    ("server.delete", "removed the server", "remove the server"),
    (
        "server.host_key.pin",
        "verified the host key of",
        "verify the host key of",
    ),
    (
        "server.host_key.reset",
        "removed the host key of",
        "remove the host key of",
    ),
    (
        "server.postgres_restart",
        "restarted PostgreSQL on",
        "restart PostgreSQL on",
    ),
    (
        "server.reboot_window",
        "changed the reboot window of",
        "change the reboot window of",
    ),
    (
        "server.root_key.add",
        "added an SSH key to root on",
        "add an SSH key to root on",
    ),
    (
        "server.root_key.claim",
        "picked their own SSH key on root of",
        "pick their own SSH key on root of",
    ),
    ("server.update", "changed the settings of", "change the settings of"),
    (
        "server.visitors",
        "changed what visitors without a site get on",
        "change what visitors without a site get on",
    ),
    (
        "set_visitors",
        "changed what visitors without a site get on",
        "change what visitors without a site get on",
    ),
    (
        "set_arrival",
        "changed how visitors arrive at",
        "change how visitors arrive at",
    ),
    (
        "get_build",
        "checked the build settings of",
        "check the build settings of",
    ),
    (
        "set_build",
        "changed the build settings of",
        "change the build settings of",
    ),
    ("get_protection", "checked the protection of", "check the protection of"),
    (
        "set_protection",
        "changed the protection of",
        "change the protection of",
    ),
    (
        "server.risk_accept",
        "accepted a security risk on",
        "accept a security risk on",
    ),
    (
        "server.risk_change",
        "changed an accepted security risk on",
        "change an accepted security risk on",
    ),
    (
        "server.risk_end",
        "took back an accepted security risk on",
        "take back an accepted security risk on",
    ),
    ("server_security", "checked the security of", "check the security of"),
    ("server_tuning", "checked the tuning of", "check the tuning of"),
    ("apply_server_tuning", "changed the tuning of", "change the tuning of"),
    ("set_env", "changed the environment of", "change the environment of"),
    (
        "site.queue.flush",
        "deleted all failed jobs on",
        "delete all failed jobs on",
    ),
    ("site.queue.forget", "deleted a failed job on", "delete a failed job on"),
    ("site.update", "changed the settings of", "change the settings of"),
    ("backup.start", "asked for a backup of", "ask for a backup of"),
    ("backup.finish", "backed up", "back up"),
    ("backup.download", "downloaded a backup of", "download a backup of"),
    ("backup.delete", "deleted a backup of", "delete a backup of"),
    (
        "restore.start",
        "asked to restore a backup of",
        "ask to restore a backup of",
    ),
    ("restore.finish", "restored a backup of", "restore a backup of"),
    (
        "restore.test",
        "asked for a restore test of",
        "ask for a restore test of",
    ),
    (
        "restore.stop",
        "stopped the restore of a backup of",
        "stop the restore of a backup of",
    ),
    (
        "restore.switch",
        "asked to switch to the restored database of",
        "switch to the restored database of",
    ),
    (
        "restore.switched",
        "switched to the restored database of",
        "switch to the restored database of",
    ),
    (
        "restore.back",
        "asked to go back to the database from before on",
        "go back to the database from before on",
    ),
    (
        "restore.returned",
        "went back to the database from before on",
        "go back to the database from before on",
    ),
    (
        "restore.remove",
        "removed the second database of",
        "remove the second database of",
    ),
    (
        "restore.removed",
        "removed the second database of",
        "remove the second database of",
    ),
    (
        "site.app_key.download",
        "downloaded the app key of",
        "download the app key of",
    ),
    (
        "backup_key.download",
        "downloaded the backup key of",
        "download the backup key of",
    ),
    (
        "panel_copy.plan",
        "set up the nightly copy of",
        "set up the nightly copy of",
    ),
    ("panel_copy.start", "asked for a copy of", "ask for a copy of"),
    ("panel_copy.finish", "copied", "copy"),
    (
        "recovery_file.download",
        "downloaded the recovery file of",
        "download the recovery file of",
    ),
    ("site_status", "checked", "check"),
    ("incident.close", "resolved an incident on", "resolve an incident on"),
    ("incident.delete", "deleted an incident on", "delete an incident on"),
    ("incident.edit", "renamed an incident on", "rename an incident on"),
    (
        "incident.note",
        "added a note to an incident on",
        "add a note to an incident on",
    ),
    (
        "incident.note.edit",
        "changed a note on an incident on",
        "change a note on an incident on",
    ),
    ("incident.open", "opened an incident on", "open an incident on"),
    ("site.php", "changed the PHP version of", "change the PHP version of"),
    (
        "site.php_extensions",
        "changed the PHP extensions of",
        "change the PHP extensions of",
    ),
    (
        "site.php_settings",
        "changed the PHP settings of",
        "change the PHP settings of",
    ),
    ("site.redis.add", "added Redis to", "add Redis to"),
    (
        "site.redis.limit",
        "changed the memory limit of Redis for",
        "change the memory limit of Redis for",
    ),
    (
        "site.redis.move",
        "changed what is in Redis for",
        "change what is in Redis for",
    ),
    ("site.redis.remove", "removed Redis from", "remove Redis from"),
    (
        "status_page.create",
        "created the status page",
        "create the status page",
    ),
    (
        "status_page.delete",
        "deleted the status page",
        "delete the status page",
    ),
    (
        "status_page.domain.remove",
        "removed the domain of the status page",
        "remove the domain of the status page",
    ),
    (
        "status_page.domain.set",
        "set the domain of the status page",
        "set the domain of the status page",
    ),
    (
        "status_page.publish",
        "published the status page",
        "publish the status page",
    ),
    (
        "status_page.unpublish",
        "unpublished the status page",
        "unpublish the status page",
    ),
    (
        "status_page.update",
        "changed the status page",
        "change the status page",
    ),
    (
        "storage.create",
        "added the storage connection",
        "add the storage connection",
    ),
    (
        "storage.delete",
        "removed the storage connection",
        "remove the storage connection",
    ),
    (
        "storage.test",
        "tested the storage connection",
        "use the storage connection",
    ),
    (
        "storage.update",
        "changed the storage connection",
        "change the storage connection",
    ),
    ("ssh_access.grant", "granted SSH access to", "grant SSH access to"),
    (
        "ssh_access.revoke",
        "asked to revoke SSH access to",
        "revoke SSH access to",
    ),
    ("ssh_key.claim", "saved an SSH key found on", "save an SSH key found on"),
    ("ssh_key.create", "added the SSH key", "add the SSH key"),
    ("ssh_key.delete", "removed the SSH key", "remove the SSH key"),
];
