//! Tool calls over MCP, which are logged by tool name, and the queue of a site.

use super::Told;

pub(super) fn words(told: &Told) -> Option<String> {
    let target = told.target;
    let over_mcp = told.over_mcp;
    Some(match (told.action, told.result) {
        ("list_members", _) => format!("listed the team members{over_mcp}."),
        ("list_servers", _) => format!("listed the servers{over_mcp}."),
        ("list_sites", _) => format!("listed the sites{over_mcp}."),
        ("site_status", "succeeded") => format!("checked {target}{over_mcp}."),
        ("deploy_log", "succeeded") => format!("read the deploy log of {target}{over_mcp}."),
        ("app_log", "succeeded") => format!("read the app log of {target}{over_mcp}."),
        ("deploy_site", "succeeded") => format!("started a deploy of {target}{over_mcp}."),
        ("rollback_site", "succeeded") => format!("asked to roll {target} back{over_mcp}."),
        ("run_command", "succeeded") => {
            let command = told.text("command").unwrap_or("an app command");
            format!("ran {command} on {target}{over_mcp}.")
        }
        ("queue_status", "succeeded") => format!("checked the queue on {target}{over_mcp}."),
        ("retry_failed_job" | "site.queue.retry", "succeeded") => format!("retried failed jobs on {target}{over_mcp}."),
        ("site.queue.forget", "succeeded") => format!("deleted a failed job on {target}."),
        ("site.queue.flush", "succeeded") => format!("deleted all failed jobs on {target}."),
        ("restart_daemon", "succeeded") => format!("restarted a process of {target}{over_mcp}."),
        ("deploy_site" | "rollback_site" | "restart_daemon" | "retry_failed_job", "denied") => {
            format!("tried to change {target}{over_mcp}, but its token may only read.")
        }
        _ => return None,
    })
}
