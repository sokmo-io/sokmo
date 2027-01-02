//! Commands that identify a site by number and check its owner.

use super::*;

/// The commands that change a site and know it only by its number, which comes next, and those that only ask:
/// [`owner`], `site removal` and [`super::site_database_failures`].
pub const BY_NUMBER: [&str; 17] = [
    "unit",
    "site owner",
    "site removal",
    "site remove",
    "site sleep",
    "site wake",
    "site keys",
    "site release",
    "site try",
    "site command",
    "site pg-ca",
    "site database-ca",
    "db create",
    "db login",
    "db failures",
    "protection apply",
    "redis status",
];

/// The same command, for the site of this owner only. The agent changes nothing when the number belongs to
/// another one, and says [`NUMBER_TAKEN`]. Needs [`OWNER_AGENT`].
pub fn owned(mut command: RemoteCommand, owner: &str) -> Result<RemoteCommand, ValidationError> {
    if !crate::database::valid_owner(owner) {
        return Err(ValidationError::Registration);
    }
    for name in BY_NUMBER {
        let plain = format!("{HELPER} {name} ");
        let checked = format!("{HELPER} --owner {owner} {name} ");
        command.script = command.script.replace(&plain, &checked);
    }
    Ok(command)
}

/// Asks whether the number belongs to another site, and changes nothing. It says [`NUMBER_TAKEN`] then. Only with
/// the owner, see [`owned`]. Needs [`OWNER_AGENT`].
pub fn owner(site_id: u64) -> RemoteCommand {
    RemoteCommand {
        key: "site.owner".into(),
        script: format!("{HELPER} site owner {site_id}"),
        display: format!("See whose number {site_id} is"),
        stdin: None,
        // It waits for its turn, as a removal does.
        timeout: std::time::Duration::from_secs(180),
    }
}

/// The first agent that can keep a site asleep.
pub const SITE_SLEEP_AGENT: (u64, u64, u64) = (0, 24, 0);

/// Stops the site and keeps its data. Needs [`SITE_SLEEP_AGENT`].
pub fn site_sleep(id: u64) -> RemoteCommand {
    RemoteCommand {
        key: "site.sleep".into(),
        script: format!("{HELPER} site sleep {id}"),
        display: format!("Put site {id} to sleep"),
        stdin: None,
        timeout: UNIT_RESTART_TIMEOUT * 2,
    }
}

/// Starts the site with its latest settings. Needs [`SITE_SLEEP_AGENT`].
pub fn site_wake(id: u64) -> RemoteCommand {
    RemoteCommand {
        key: "site.wake".into(),
        script: format!("{HELPER} site wake {id}"),
        display: format!("Wake site {id}"),
        stdin: None,
        timeout: UNIT_RESTART_TIMEOUT * 2,
    }
}

#[test]
fn sleep_and_wake_name_the_owner() {
    for (verb, plain) in [("sleep", site_sleep(7)), ("wake", site_wake(7))] {
        assert_eq!(plain.key, format!("site.{verb}"));
        assert!(plain.stdin.is_none());
        assert_eq!(
            owned(plain, "owner-7").unwrap().script,
            format!("{HELPER} --owner owner-7 site {verb} 7")
        );
    }
}
