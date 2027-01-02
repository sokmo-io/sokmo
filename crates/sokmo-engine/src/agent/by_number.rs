//! Commands that identify a site by number and check its owner.

use super::*;

/// The commands that change a site and know it only by its number, which comes next, and those that only ask:
/// [`owner`], `site removal` and [`super::site_database_failures`].
pub const BY_NUMBER: [&str; 18] = [
    "unit",
    "site owner",
    "site removal",
    "site remove",
    "site prepare",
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

/// The first agent that can create a site asleep.
pub const SITE_PREPARE_AGENT: (u64, u64, u64) = SITE_SLEEP_AGENT;

/// Creates the site asleep on another server, with the settings of [`super::apply`]. The agent refuses a server where
/// the site is awake. Needs [`SITE_PREPARE_AGENT`].
pub fn site_prepare(
    share_with: Option<String>,
    owner: String,
    site: &SiteTarget,
    web_server: WebServer,
) -> Result<RemoteCommand, ValidationError> {
    let id = site.id;
    Ok(RemoteCommand {
        key: "site.prepare".into(),
        script: format!("{HELPER} site prepare {id}"),
        display: format!("Prepare site {id} asleep"),
        ..super::apply(share_with, owner, site, web_server, Some(SITE_PREPARE_AGENT))?
    })
}

/// The first agent that can remove a site only if it is asleep.
pub const SITE_REMOVE_ASLEEP_AGENT: (u64, u64, u64) = SITE_SLEEP_AGENT;

/// Removes the sleeping site. With a list, its database and the agreed copies go too.
/// Needs [`SITE_REMOVE_ASLEEP_AGENT`].
pub fn site_remove_asleep(
    id: u64,
    copies: Option<Vec<crate::copies::AgreedCopy>>,
) -> Result<RemoteCommand, serde_json::Error> {
    let flag = if copies.is_some() { " --drop-database" } else { "" };
    Ok(RemoteCommand {
        key: "site.remove".into(),
        script: format!("{HELPER} site remove {id} --asleep{flag}"),
        display: format!("Remove site {id} only if it is asleep"),
        stdin: copies
            .map(|copies| serde_json::to_vec(&crate::copies::DropDatabase { copies }))
            .transpose()?,
        timeout: UNIT_RESTART_TIMEOUT * 2,
    })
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

#[test]
fn prepare_sends_the_settings_of_setup_under_its_own_name() {
    let site = SiteSpec {
        id: 7,
        user: Some("shop".into()),
        ..serde_json::from_str(
            r#"{"id":7,"owner":"owner-7","slug":"shop","domain":"shop.example.com","port":8001,"binary_name":"shop","workers":1,"queues":[],"aliases":[],"www_redirect":false}"#,
        )
        .unwrap()
    }
    .target()
    .unwrap();
    let agent = Some(SITE_PREPARE_AGENT);
    let setup = super::apply(None, "owner-7".into(), &site, WebServer::Nginx, agent).unwrap();
    let prepare = site_prepare(None, "owner-7".into(), &site, WebServer::Nginx).unwrap();
    assert_eq!(prepare.key, "site.prepare");
    assert_eq!(prepare.stdin, setup.stdin);
    assert_eq!(prepare.timeout, setup.timeout);
    assert_eq!(
        owned(prepare, "owner-7").unwrap().script,
        format!("{HELPER} --owner owner-7 site prepare 7")
    );
}

#[test]
fn remove_asleep_names_the_owner_and_sends_only_agreed_copies() {
    assert_eq!(SITE_REMOVE_ASLEEP_AGENT, (0, 24, 0));
    let copies = vec![crate::copies::AgreedCopy {
        name: "shop_before_20261223_040506".into(),
        job: "019b4d3c-7a00-7c3e-9b1a-0123456789ab".into(),
    }];
    for agreed in [None, Some(vec![]), Some(copies)] {
        let command = site_remove_asleep(7, agreed.clone()).unwrap();
        let flag = if agreed.is_some() { " --drop-database" } else { "" };
        assert_eq!(command.timeout, UNIT_RESTART_TIMEOUT * 2);
        assert_eq!(
            command
                .stdin
                .as_deref()
                .map(|data| serde_json::from_slice::<crate::copies::DropDatabase>(data)
                    .unwrap()
                    .copies),
            agreed
        );
        assert_eq!(
            owned(command, "owner-7").unwrap().script,
            format!("{HELPER} --owner owner-7 site remove 7 --asleep{flag}")
        );
    }
}
