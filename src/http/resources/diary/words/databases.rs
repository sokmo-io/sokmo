//! Databases, their logins and the way sites reach them.

use super::Told;

pub(super) fn words(told: &Told) -> Option<String> {
    let target = told.target;
    Some(match (told.action, told.result) {
        ("server.database_install", _) => installation(told),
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
                ("site.database_login.add", "started") => {
                    format!("asked to make a database login for {who} on {target}. The server did not confirm it.")
                }
                ("site.database_login.add", _) => format!("couldn’t make a database login for {who} on {target}."),
                (_, "succeeded") => format!("removed the database login of {who} from {target}."),
                (_, "started") => {
                    format!("asked to remove the database login of {who} from {target}. The server did not confirm it.")
                }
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

fn installation(told: &Told) -> String {
    let target = told.target;
    let what = match (told.text("program"), told.text("version")) {
        (Some(program), Some(version)) => format!("{program} {version} on {target}"),
        _ => format!("a database on {target}"),
    };
    if let Some(requested) = told.text("requested_version") {
        return format!("found {what} instead of the requested version {requested}.");
    }
    if let (Some(found), Some(version)) = (told.text("found_program"), told.text("found_version")) {
        if told.is("program", found)
            && let Some(asked) = told.text("version")
        {
            return format!(
                "found that {target} refused {found} {asked} because {found} {version} was already there. Use that version."
            );
        }
        return format!(
            "couldn’t install {what}. {found} {version} is already there. Use {found} or choose another server."
        );
    }
    match told.result {
        "started" => format!("asked for {what}."),
        "failed" => format!("couldn’t install {what}."),
        _ => format!("installed {what}."),
    }
}

#[cfg(test)]
mod tests {
    use crate::http::resources::AuditDetail;
    use crate::models::{ActorType, AuditLog};
    use laravel::time::Timestamp;
    use serde_json::json;

    fn installation(found: &str, version: &str) -> AuditLog {
        AuditLog {
            id: 1,
            team_id: 1,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo".into(),
            action: "server.database_install".into(),
            target: "app-1".into(),
            result: "failed".into(),
            meta: Some(json!({
                "program": "MariaDB", "version": "11.8", "found_program": found, "found_version": version,
                "reason": "MySQL is on this server already."
            })),
            created_at: Timestamp::UNIX_EPOCH,
            updated_at: Timestamp::UNIX_EPOCH,
            team: Default::default(),
            __connection: Default::default(),
        }
    }

    #[test]
    fn the_diary_names_the_other_program_on_the_server() {
        let entry = installation("MySQL", "9.7");
        let expected =
            "couldn’t install MariaDB 11.8 on app-1. MySQL 9.7 is already there. Use MySQL or choose another server.";
        assert_eq!(super::super::describe(&entry, true), expected);
        let detail = AuditDetail::of(&entry, true).unwrap();
        // The sentence says why already.
        assert_eq!((detail.words.as_deref(), detail.reason), (Some(expected), None));
    }

    #[test]
    fn the_diary_names_the_version_the_server_refused() {
        let entry = installation("MariaDB", "12.3");
        let expected =
            "found that app-1 refused MariaDB 11.8 because MariaDB 12.3 was already there. Use that version.";
        assert_eq!(super::super::describe(&entry, true), expected);
        assert_eq!(AuditDetail::of(&entry, true).unwrap().words.as_deref(), Some(expected));
    }

    #[test]
    fn an_unanswered_login_request_reads_the_same_in_the_overview_and_the_diary() {
        for (action, request) in [
            ("site.database_login.add", "make a database login for Jo on"),
            ("site.database_login.remove", "remove the database login of Jo from"),
        ] {
            let entry = AuditLog {
                id: 1,
                team_id: 1,
                actor_type: ActorType::User,
                actor_name: "Alex".into(),
                action: action.into(),
                target: "shop.example.com".into(),
                result: "started".into(),
                meta: Some(json!({"login": "Jo", "access": "read"})),
                created_at: Timestamp::UNIX_EPOCH,
                updated_at: Timestamp::UNIX_EPOCH,
                team: Default::default(),
                __connection: Default::default(),
            };
            let expected = format!("asked to {request} shop.example.com. The server did not confirm it.");
            assert_eq!(super::super::describe(&entry, true), expected);
            assert_eq!(AuditDetail::of(&entry, true).unwrap().words, Some(expected));
        }
    }
}
