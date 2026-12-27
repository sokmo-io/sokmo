//! Sites: how they are set up, reached and removed.

use super::Told;

pub(super) fn words(told: &Told) -> Option<String> {
    let target = told.target;
    let over_mcp = told.over_mcp;
    Some(match (told.action, told.result) {
        (_, _) if let Some(names) = extended(told, "ended") => {
            format!("turned off {names} on {target}, because the time was over.")
        }
        (_, "started") if let Some(names) = extended(told, "again") => {
            format!("asked to try {names} again on {target}.")
        }
        (_, "failed") if let Some(names) = extended(told, "again") => {
            format!("couldn’t bring {names} back on {target}.")
        }
        (_, _) if let Some(names) = extended(told, "again") => format!("brought {names} back on {target}."),
        (_, "started") if let Some(names) = extended(told, "longer") => format!("asked to keep {names} on {target}."),
        (_, "failed") if let Some(names) = extended(told, "longer") => format!("couldn’t keep {names} on {target}."),
        (_, _) if let Some(names) = extended(told, "longer") => format!("keeps {names} on {target}."),
        ("site.delete", "started") => format!("started removing the site {target}."),
        ("site.delete", "failed") => format!("couldn't remove the site {target}."),
        ("site.delete", "succeeded") if told.is("panel_only", true) => {
            format!("removed the site {target} from the panel only.")
        }
        ("site.delete", "succeeded") if told.is("number_taken", true) => {
            let left = told.is("database", "left");
            format!(
                "removed the site {target} from the panel. It was not on its server, so nothing was removed there.{}",
                if left {
                    " Its database on another server was not deleted."
                } else {
                    ""
                }
            )
        }
        ("site.delete", "succeeded") => format!("removed the site {target}."),
        ("site.rename", _) => format!("renamed the site {target}."),
        ("site.arrival", _) => {
            let how = told.text("to");
            format!(
                "chose that visitors of {target} arrive {}.",
                how.unwrap_or("another way")
            )
        }
        ("site.main_domain" | "site.branch" | "site.health_path", result) => {
            let word = |key: &str| told.text(key).unwrap_or("another one").to_owned();
            let (from, to) = (word("from"), word("to"));
            match (told.action, result) {
                ("site.main_domain", "queued") => format!("asked to make {to} the main domain instead of {from}."),
                ("site.main_domain", "succeeded") => format!("changed the main domain from {from} to {to}."),
                ("site.main_domain", _) => format!("couldn’t make {to} the main domain instead of {from}."),
                ("site.branch", _) => format!("changed the branch of {target} from {from} to {to}."),
                _ => format!("changed the health path of {target} from {from} to {to}."),
            }
        }
        (action, _) if action.starts_with("site.domain.") => {
            let domain = told.text("domain").unwrap_or("a domain");
            match action {
                "site.domain.add" => format!("added the domain {domain} to {target}."),
                "site.domain.remove" => format!("removed the domain {domain} from {target}."),
                _ => format!("changed what the domain {domain} of {target} does."),
            }
        }
        ("site.create", _) => format!("created the site {target}."),
        ("site.setup", "queued") => format!("asked to set up {target} again."),
        ("site.setup", "succeeded") => format!("set up {target} on its server."),
        ("site.setup", "failed") => format!("couldn't set up {target} on its server."),
        ("site.setup", _) => format!("is setting up {target} on its server."),
        ("daemon.restart", "succeeded") => format!("restarted a process of {target}{over_mcp}."),
        ("daemon.restart", _) => format!("couldn't restart a process of {target}{over_mcp}."),
        _ => return None,
    })
}

/// The extensions under `key`, when the entry is about the PHP extensions of a site.
fn extended<'a>(told: &'a Told, key: &str) -> Option<&'a str> {
    told.text(key).filter(|_| told.action == "site.php_extensions")
}
