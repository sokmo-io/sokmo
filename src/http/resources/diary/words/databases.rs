//! Databases, their logins and the way sites reach them.

use super::Told;

pub(super) fn words(told: &Told) -> Option<String> {
    let target = told.target;
    Some(match (told.action, told.result) {
        ("server.database_install", result) => {
            let what = match (told.text("program"), told.text("version")) {
                (Some(program), Some(version)) => format!("{program} {version} on {target}"),
                _ => format!("a database on {target}"),
            };
            match result {
                "started" => format!("asked for {what}."),
                "failed" => format!("couldn’t install {what}."),
                _ => format!("installed {what}."),
            }
        }
        ("database.revoke", result) => {
            let server = told.text("server").unwrap_or("its database server");
            if result == "failed" {
                format!(
                    "couldn’t close the database access of {target} on {server}. Its database user may still be there."
                )
            } else {
                format!("closed the database access of {target} on {server}.")
            }
        }
        ("site.database_login", "succeeded") => {
            let copied = told.is("how", "copied");
            if copied {
                format!("copied the database login of {target}.")
            } else {
                format!("looked at the database password of {target}.")
            }
        }
        ("site.database_login.check", result) => {
            let who = told.text("login").unwrap_or("a person or tool");
            let verb = if result == "succeeded" {
                "checked"
            } else {
                "couldn’t check"
            };
            format!("{verb} the database login for {who} on {target}.")
        }
        ("site.database_login.gone", _) => {
            let who = told.text("login").unwrap_or("a person or tool");
            format!("found that the database login for {who} on {target} was gone.")
        }
        ("site.database_login.add" | "site.database_login.remove", result) => {
            let who = told.text("login").unwrap_or("a person or tool");
            let may = match told.text("access") {
                Some("write") => "read and change",
                _ => "read",
            };
            match (told.action, result) {
                ("site.database_login.add", "succeeded") => {
                    format!("made a login for {who} to {may} the database of {target}.")
                }
                ("site.database_login.add", _) => format!("couldn’t make a database login for {who} on {target}."),
                (_, "succeeded") => format!("removed the database login of {who} from {target}."),
                _ => format!("couldn’t remove the database login of {who} from {target}."),
            }
        }
        ("site.database_password", result) => match result {
            "started" => format!("asked for a new database password for {target}."),
            "failed" => format!("couldn’t give the database of {target} a new password."),
            _ => format!("gave the database of {target} a new password."),
        },
        ("server.tuning", result) => {
            let back = told.is("direction", "back");
            match (result, back) {
                ("started", false) => format!("asked to let the sites of {target} reach PostgreSQL directly."),
                ("started", true) => format!("asked for the old way to PostgreSQL on {target}."),
                ("succeeded", false) => format!("let the sites of {target} reach PostgreSQL directly."),
                ("succeeded", true) => format!("brought the old way to PostgreSQL back on {target}."),
                (_, false) => format!("stopped before all sites of {target} reached PostgreSQL directly."),
                (_, true) => format!("stopped before all sites of {target} had the old way to PostgreSQL."),
            }
        }
        ("site.database_way", result) => {
            let network = told.is("to", "network");
            let way = if network { "over the network" } else { "directly" };
            let back = told.is("back", true);
            let before = if back { "back" } else { "not in use again" };
            match result {
                "failed" => {
                    format!("tried to let {target} reach its database {way}. Its address from before is {before}.")
                }
                _ => format!("let {target} reach its database {way}."),
            }
        }
        _ => return None,
    })
}
