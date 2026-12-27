//! The protection of a site.

use super::Told;

pub(super) fn words(told: &Told) -> Option<String> {
    Some(match (told.action, told.result) {
        ("site.protection", _) => protection(told),
        ("site.protection.allow" | "site.protection.undo", _) => exception(told),
        _ => return None,
    })
}

/// What somebody lets through, or no longer lets through.
fn exception(told: &Told) -> String {
    let target = told.target;
    let values = told.list("values");
    let what = match values.as_slice() {
        ["wordpress"] => "WordPress pages".to_owned(),
        ["database_tools"] => "database tools".to_owned(),
        [_] if !told.may_manage && told.is("what", "address") => "a visitor's address".to_owned(),
        [one] => (*one).to_owned(),
        more => format!("{} addresses", more.len()),
    };
    let allows = told.action == "site.protection.allow";
    if told.is("check", "uploads") {
        return if allows {
            format!("let {what} of {target} take scripts.")
        } else {
            format!("stopped {what} of {target} from taking scripts.")
        };
    }
    if allows {
        format!("let the protection of {target} allow {what}.")
    } else {
        format!("stopped the protection of {target} from allowing {what}.")
    }
}

/// What somebody did with the protection of a site.
fn protection(told: &Told) -> String {
    let target = told.target;
    match told.text("to") {
        Some("on") => return format!("turned Protection on for {target}."),
        Some("off") => return format!("turned Protection off for {target}."),
        Some(_) => return format!("let Protection watch {target} for 7 days."),
        None => {}
    }
    let changed = told.list("changed");
    if changed.is_empty() {
        return format!("kept the protection of {target} as it is.");
    }
    format!("changed the protection of {target}: {}.", changed.join(", "))
}
