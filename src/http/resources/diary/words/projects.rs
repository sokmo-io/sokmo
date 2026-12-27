//! Projects, and the panel itself.

use super::Told;
use crate::support::counted;
use serde_json::Value;

pub(super) fn words(told: &Told) -> Option<String> {
    let target = told.target;
    Some(match (told.action, told.result) {
        ("project.created", _) => format!("created the project {target}."),
        ("project.renamed", _) => format!("renamed the project {} to {target}.", told.text("from").unwrap_or("")),
        ("project.deleted", _) => format!("deleted the project {target}."),
        ("server.moved" | "site.moved", _) => {
            let project = told.text("project").unwrap_or("another project");
            let what = match (told.get("names").is_some_and(Value::is_array), told.action) {
                (true, _) => target.to_owned(),
                (false, "server.moved") => format!("the server {target}"),
                (false, _) => format!("the site {target}"),
            };
            match told.number("sites") {
                Some(sites) if sites > 0 => format!("moved {what} and {} to {project}.", counted(sites, "site")),
                _ => format!("moved {what} to {project}."),
            }
        }
        ("panel.restored", _) => format!("went back to {target}."),
        ("panel.update", "succeeded") => format!("updated Sokmo to {target}."),
        ("panel.update", "cancelled") => format!("cancelled the update of Sokmo to {target}."),
        ("panel.update", _) => format!("tried to update Sokmo to {target}."),
        ("panel.checks.on", _) => "turned on the check for new versions.".to_owned(),
        ("panel.checks.off", _) => "turned off the check for new versions.".to_owned(),
        _ => return None,
    })
}
