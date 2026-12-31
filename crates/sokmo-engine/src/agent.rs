//! The panel and helper share this protocol. Paths and unit names are always derived locally.

use std::io;
use std::net::{IpAddr, Ipv4Addr};

use serde::{Deserialize, Serialize};
use serde_json::ser::Formatter;

use crate::arrival::{ARRIVAL_AGENT, Arrival, CloudflareNetworks};
use crate::database::DatabaseKind;
use crate::failures::Ask;
use crate::laravel_php::ReleaseTask;
use crate::php::PhpVersion;
use crate::php::extensions::PhpExtensions;
use crate::php::settings::PhpSettings;
use crate::{RemoteCommand, Runtime, SiteTarget, UNIT_RESTART_TIMEOUT, ValidationError, WebServer, Workers};

/// Login used after enrollment.
pub const USER: &str = "sokmo";
/// The only command the agent can run as root.
pub const HELPER: &str = "sudo -n /usr/sbin/sokmo-agent";
/// Reject incompatible helpers before switching login.
pub const PROTOCOL: u32 = 1;

/// An answer of the agent, with a line for each part: whoever reads it cuts a line that is too long.
pub fn answer(answer: &impl Serialize) -> serde_json::Result<String> {
    let mut text = Vec::new();
    answer.serialize(&mut serde_json::Serializer::with_formatter(&mut text, Lines))?;
    String::from_utf8(text).map_err(serde::ser::Error::custom)
}

struct Lines;

impl Formatter for Lines {
    fn begin_array_value<W: ?Sized + io::Write>(&mut self, to: &mut W, first: bool) -> io::Result<()> {
        to.write_all(if first { b"\n" } else { b",\n" })
    }

    fn begin_object_key<W: ?Sized + io::Write>(&mut self, to: &mut W, first: bool) -> io::Result<()> {
        self.begin_array_value(to, first)
    }
}

/// Journal cursors are opaque, bounded tokens, never command options.
pub fn valid_journal_cursor(cursor: &str) -> bool {
    !cursor.is_empty()
        && cursor.len() <= 512
        && cursor
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'=' | b';'))
}

/// What the agent says on a line of its own while it follows a log. Entries are JSON objects.
pub mod follow {
    use std::time::Duration;

    /// The agent ends by itself after this time, and the panel starts it again if someone still watches.
    /// Nothing else can be counted on when the panel's machine vanishes without a word.
    pub const LONGEST: Duration = Duration::from_secs(30 * 60);
    /// The most entries that it reads from a cursor on. With more it starts at the newest ones.
    pub const MOST_ENTRIES: u32 = 2000;
    /// The site or the server has no such unit.
    pub const NOT_FOUND: &str = "not-found";
    /// The cursor's entry is not in the journal any more. The newest entries come next.
    pub const CURSOR_GONE: &str = "cursor-gone";
    /// More than [`MOST_ENTRIES`] came after the cursor. The newest entries come next.
    pub const CURSOR_BEHIND: &str = "cursor-behind";
    /// Everything that was in the journal has been printed. What comes next was just written.
    pub const FOLLOWING: &str = "following";
}

/// A log of the server itself. The agent reads these and no others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ServerLog {
    /// The web server that the server has.
    WebServer,
    /// The kernel, systemd and the services of Ubuntu.
    System,
    /// What the agent did, and what the panel asked it to do.
    Agent,
    /// Every version that the server has.
    Postgresql,
    /// MySQL, without lines that can hold a password. Agents before 0.15.0 do not know this name.
    Mysql,
    /// MariaDB, in the same way. Agents before [`crate::mysql::MARIADB_AGENT`] do not know this name.
    Mariadb,
}

impl ServerLog {
    /// Every log.
    pub const ALL: [Self; 6] = [
        Self::WebServer,
        Self::System,
        Self::Agent,
        Self::Postgresql,
        Self::Mysql,
        Self::Mariadb,
    ];

    /// The log's name in a request to the agent.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WebServer => "web-server",
            Self::System => "system",
            Self::Agent => "agent",
            Self::Postgresql => "postgresql",
            Self::Mysql => "mysql",
            Self::Mariadb => "mariadb",
        }
    }

    /// Reads [`Self::as_str`].
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|log| log.as_str() == name)
    }
}

/// The site settings the agent needs to render its own templates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteSpec {
    /// Immutable site row.
    pub id: u64,
    /// Absent in pre-0.7 registrations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// Database identity is independent of account sharing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
    /// Public ID of the registered site selected for sharing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_with: Option<String>,
    /// Public ID used as the database ownership mark.
    pub owner: String,
    /// File and unit stem.
    pub slug: String,
    /// Primary hostname.
    pub domain: String,
    /// Other hostnames serving the same site.
    pub aliases: Vec<String>,
    /// Redirect the counterpart of the primary hostname.
    pub www_redirect: bool,
    /// Local upstream port.
    pub port: u16,
    /// Executable inside a release.
    pub binary_name: String,
    /// Number of instances.
    pub workers: u8,
    /// Ordered queue names.
    pub queues: Vec<String>,
    /// Horizon runs in place of the workers. Agents before 0.19 refuse this field, so the agent has it in a file
    /// beside the record.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub horizon: bool,
    /// Rust and Go have the same files, and read a key that is twice in `.env` differently. Older panels name
    /// only PHP. Agents before 0.13 refuse this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<Runtime>,
    /// The version a PHP site runs on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub php: Option<PhpVersion>,
    /// What somebody chose for its PHP. It counts when the site is new on the server; afterwards only a
    /// job changes it. Agents before 0.15 refuse this field.
    #[serde(default, skip_serializing_if = "PhpSettings::is_default")]
    pub php_settings: PhpSettings,
    /// What somebody added to its PHP. Only a job changes it, which also has the packages. Agents that
    /// cannot add extensions refuse this field.
    #[serde(default, skip_serializing_if = "PhpExtensions::is_empty")]
    pub php_extensions: PhpExtensions,
    /// When the temporary ones among them end, in seconds since 1970.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub php_extensions_until: Option<u64>,
    /// Those of them that PHP reads nothing about, because they did not load. The site keeps them in its
    /// choice until somebody tries them again or removes them. Only the agent writes this.
    #[serde(default, skip_serializing_if = "PhpExtensions::is_empty")]
    pub php_extensions_held: PhpExtensions,
    /// Other hostnames that redirect to the primary one. Agents before 0.14 refuse this field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub redirects: Vec<String>,
    /// How its visitors arrive. A request without it keeps what the server has, and an agent before
    /// [`crate::arrival::ARRIVAL_AGENT`] refuses it. The agent has it in a file beside the record, so that
    /// an older one can still read every record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrival: Option<Arrival>,
    /// The server's web server. Absent for Caddy, because agents before 0.15 refuse this field.
    #[serde(default, skip_serializing_if = "WebServer::is_default")]
    pub web_server: WebServer,
    /// The program that keeps its data on this server. Only the agent writes this, before it makes a
    /// database in another program than PostgreSQL. A database on another server is not in here.
    #[serde(default, skip_serializing_if = "DatabaseKind::is_default")]
    pub database_kind: DatabaseKind,
}

impl SiteSpec {
    /// What marks the site's database as its own.
    pub fn database_identity(&self) -> DatabaseIdentity {
        DatabaseIdentity {
            name: self.database_name(),
            owner: self.owner.clone(),
            kind: self.database_kind,
        }
    }

    /// Resolve the role of an old or current site.
    pub fn database_name(&self) -> String {
        self.database
            .clone()
            .unwrap_or_else(|| crate::database::database_name(self.id))
    }

    /// Reconstruct the target from untrusted JSON. The health path doesn't affect rendering.
    pub fn target(&self) -> Result<SiteTarget, ValidationError> {
        let user = self
            .user
            .clone()
            .unwrap_or_else(|| crate::database::database_name(self.id));
        let site = SiteTarget {
            id: self.id,
            database: self.database_name(),
            base_dir: format!("/home/{user}/{}", self.slug),
            user,
            runtime: self.runtime.unwrap_or(Runtime::Rust),
            php: self.php,
            php_settings: self.php_settings,
            php_extensions: self.php_extensions,
            health_path: "/up".into(),
            domain: self.domain.clone(),
            aliases: self.aliases.clone(),
            www_redirect: self.www_redirect,
            redirects: self.redirects.clone(),
            arrival: self.arrival.clone().unwrap_or_default(),
            // It goes to the agent on its own, and the agent keeps it.
            protection: Default::default(),
            binary_name: self.binary_name.clone(),
            port: self.port,
            workers: Workers {
                count: self.workers,
                queues: self.queues.clone(),
                horizon: self.horizon,
            },
        };
        site.validate()?;
        if self.id == 0
            || !crate::database::valid_owner(&self.owner)
            || site.slug() != self.slug
            || matches!(self.slug.as_str(), "panel" | "sokmo" | "sokmo-panel" | "panel-new")
        {
            return Err(ValidationError::Registration);
        }
        always_taken(site.port)?;
        Ok(site)
    }
}

/// Ports used by Caddy, the database programs and the panel are unavailable to new sites.
pub fn validate_port(port: u16) -> Result<(), ValidationError> {
    if matches!(port, 3306 | 33060) {
        return Err(ValidationError::ReservedPort(port));
    }
    always_taken(port)
}

/// A site from before Sokmo knew MySQL can have one of its ports, and goes on with it.
fn always_taken(port: u16) -> Result<(), ValidationError> {
    if matches!(port, 2019 | 5432 | 8000) {
        return Err(ValidationError::ReservedPort(port));
    }
    Ok(())
}

/// Register the site before database creation or any command as the site's user. `agent` is the version on
/// the server, when it is known: it gets no word that it would refuse.
pub fn apply(
    share_with: Option<String>,
    owner: String,
    site: &SiteTarget,
    web_server: WebServer,
    agent: Option<(u64, u64, u64)>,
) -> Result<RemoteCommand, ValidationError> {
    let id = site.id;
    let spec = SiteSpec {
        id,
        user: (site.user != crate::database::database_name(id)).then(|| site.user.clone()),
        database: (site.database != crate::database::database_name(id)).then(|| site.database.clone()),
        share_with,
        owner,
        slug: site.slug().into(),
        domain: site.domain.clone(),
        aliases: site.aliases.clone(),
        www_redirect: site.www_redirect,
        port: site.port,
        binary_name: site.binary_name.clone(),
        workers: site.workers.count,
        queues: site.workers.queues.clone(),
        horizon: site.workers.horizon,
        runtime: (site.runtime == Runtime::Php || agent >= Some(PHP_AGENT)).then_some(site.runtime),
        php: site.php,
        php_settings: site.php_settings,
        php_extensions: site.php_extensions,
        php_extensions_until: None,
        php_extensions_held: PhpExtensions::none(),
        redirects: site.redirects.clone(),
        arrival: (!site.arrival.is_direct() || agent >= Some(ARRIVAL_AGENT)).then(|| site.arrival.clone()),
        web_server,
        database_kind: DatabaseKind::default(),
    };
    let target = spec.target()?;
    if target.user != site.user || target.base_dir != site.base_dir {
        return Err(ValidationError::Registration);
    }
    Ok(RemoteCommand {
        key: "site.apply".into(),
        display: format!("apply site {id}"),
        script: format!("{HELPER} site apply"),
        stdin: Some(serde_json::to_vec(&spec).map_err(|_| ValidationError::Registration)?),
        timeout: UNIT_RESTART_TIMEOUT * 2,
    })
}

/// Inspect a registered site since the release switch.
pub fn site_diagnose(id: u64, since: u64, trial: bool) -> RemoteCommand {
    let trial = if trial { " --trial" } else { "" };
    RemoteCommand {
        key: "site.diagnose".into(),
        script: format!("{HELPER} site diagnose {id} --since {since}{trial}"),
        display: format!("Diagnose site {id}"),
        stdin: None,
        timeout: std::time::Duration::from_secs(15),
    }
}

/// Say which part of the way to a site's app works.
pub const SITE_LOOK_AGENT: (u64, u64, u64) = (0, 15, 0);

/// Try the login over the socket when the address of the app has one in it. Older ones try the network.
pub const SOCKET_LOOK_AGENT: (u64, u64, u64) = (0, 16, 0);

/// Asks for a [`crate::look::SiteLook`]. It counts the errors in the app's log since `since`, in Unix
/// seconds.
pub fn site_look(id: u64, health_path: &str, since: i64) -> Result<RemoteCommand, ValidationError> {
    crate::target::validate_health_path(health_path)?;
    Ok(RemoteCommand {
        key: "site.look".into(),
        script: format!("{HELPER} site look {id} {} {since}", crate::shell::quote(health_path)),
        display: format!("Look at site {id}"),
        stdin: None,
        timeout: std::time::Duration::from_secs(10),
    })
}

/// Ask a site's app for its health page on its own server.
pub const SITE_ANSWER_AGENT: (u64, u64, u64) = (0, 15, 0);

/// Prints the HTTP status that the app itself gives, and `0` when it gives none. Unlike [`site_look`] it
/// also asks a PHP site that sleeps.
pub fn site_answer(id: u64, health_path: &str) -> Result<RemoteCommand, ValidationError> {
    crate::target::validate_health_path(health_path)?;
    Ok(RemoteCommand {
        key: "site.answer".into(),
        script: format!("{HELPER} site answer {id} {}", crate::shell::quote(health_path)),
        display: format!("Ask site {id} on its server"),
        stdin: None,
        timeout: std::time::Duration::from_secs(15),
    })
}

/// Writes what visitors without a site get. The agent tries it, and puts back what was there when it
/// does not work. Needs [`crate::visitors::VISITORS_AGENT`].
pub fn visitors(visitors: &crate::visitors::Visitors) -> Result<RemoteCommand, crate::visitors::VisitorsError> {
    visitors.validate()?;
    Ok(RemoteCommand {
        key: "visitors.apply".into(),
        script: format!("{HELPER} visitors apply"),
        display: "Set what visitors without a site get".into(),
        stdin: Some(serde_json::to_vec(visitors).unwrap_or_default()),
        timeout: std::time::Duration::from_secs(150),
    })
}

/// Gives a server a newer list of Cloudflare's networks. The agent checks it like the panel does, and puts
/// the old one back when the web server refuses it. Needs [`crate::arrival::ARRIVAL_AGENT`].
pub fn cloudflare(networks: &CloudflareNetworks) -> RemoteCommand {
    RemoteCommand {
        key: "cloudflare.apply".into(),
        script: format!("{HELPER} cloudflare apply"),
        display: "Renew the list of Cloudflare's networks".into(),
        stdin: Some(serde_json::to_vec(networks).unwrap_or_default()),
        timeout: std::time::Duration::from_secs(60),
    }
}

/// The public key that signs apt.sokmo.io. The bootstrap installs it only if its fingerprint
/// matches the one in `ops/provision/08-agent.sh`.
pub const APT_KEY: &str = include_str!("../../../ops/provision/sokmo-archive-keyring.asc");

/// Root-only enrollment: installs sokmo-agent from apt.sokmo.io. Only the public keys and import
/// approvals appear in argv. `replaces` is the fingerprint of the key of an earlier Sokmo that a person agreed to replace.
pub fn bootstrap(
    key: &str,
    imports: &str,
    role: crate::provision::ProvisionRole,
    web_server: WebServer,
    replaces: Option<&str>,
) -> RemoteCommand {
    use crate::shell::quote;
    let web_server = crate::provision::web_server_env(role, web_server);
    let replaces = replaces.map_or_else(String::new, |old| format!(" SOKMO_REPLACE_KEY={}", quote(old)));
    RemoteCommand {
        key: "provision.agent".into(),
        script: format!(
            "env SOKMO_APT_KEY={} SOKMO_AGENT_KEY={} SOKMO_IMPORTS={} SOKMO_SERVER_ROLE={}{web_server}{replaces} bash -c {} 08-agent.sh",
            quote(APT_KEY),
            quote(key),
            quote(imports),
            quote(role.as_str()),
            quote(include_str!("../../../ops/provision/08-agent.sh"))
        ),
        display: "bash ops/provision/08-agent.sh".into(),
        stdin: None,
        timeout: std::time::Duration::from_secs(300),
    }
}

/// The old key was installed on both accounts. Edit each file as its owner,
/// leaving other keys alone and keeping the bootstrap login until the last rename.
pub fn retire_key(key: &str) -> RemoteCommand {
    use crate::shell::quote;
    let filter = r#"set -eu
if [ "$1" = /home/sokmo/.ssh ] && [ ! -e "$1/authorized_keys" ]; then exit 0; fi
cd "$1"
test -f authorized_keys
test ! -L authorized_keys
umask 077
tmp=$(mktemp .authorized_keys.XXXXXX)
awk -v blob="$2" '{ for(i=2;i<=NF;i++) if($i==blob && $(i-1)=="ssh-ed25519") next; print }' authorized_keys > "$tmp"
if [ "$1" = /root/.ssh ]; then
    printf '%s\n' "$2" > /var/lib/sokmo/.retiring
    mv -fT /var/lib/sokmo/.retiring /var/lib/sokmo/retiring
fi
mv -fT "$tmp" authorized_keys"#;
    let blob = quote(key.split_whitespace().nth(1).unwrap_or_default());
    RemoteCommand {
        key: "agent.retire_key".into(),
        script: format!(
            "set -eu\ncd /\nrm -f /var/lib/sokmo/imports\nrunuser -u sokmo -- /usr/bin/dash -c {0} retire /home/sokmo/.ssh {blob}\nexec /usr/bin/dash -c {0} retire /root/.ssh {blob}",
            quote(filter)
        ),
        display: "Retire the panel bootstrap key".into(),
        stdin: None,
        timeout: std::time::Duration::from_secs(30),
    }
}

/// Check the last rename over the agent when root may already be unavailable.
pub fn retirement() -> RemoteCommand {
    RemoteCommand {
        key: "agent.retirement".into(),
        script: format!("{HELPER} retirement"),
        display: "Check bootstrap key retirement".into(),
        stdin: None,
        timeout: std::time::Duration::from_secs(30),
    }
}

/// Verify the new key and sudo policy over a separate connection.
pub fn version() -> RemoteCommand {
    RemoteCommand {
        key: "agent.version".into(),
        script: format!("{HELPER} version"),
        display: "Check the agent protocol".into(),
        stdin: None,
        timeout: std::time::Duration::from_secs(30),
    }
}

/// The oldest sokmo-agent this panel works with. A server with an older one is updated from
/// apt.sokmo.io by the panel itself (`update`); raise this whenever the panel starts using a new
/// helper operation or setting.
pub const REQUIRED_AGENT: (u64, u64, u64) = (0, 7, 1);

/// Prints the entries of a site's log as JSON.
pub const JOURNAL_AGENT: (u64, u64, u64) = (0, 7, 4);

/// Knows the files that a panel wrote as root, also those of this one. `08-agent.sh` has it too.
pub const IMPORT_AGENT: (u64, u64, u64) = (0, 17, 0);

/// The version in `sokmo-agent 0.3.0 protocol 1`, the output of [`version`].
pub fn parse_version(output: &str) -> Option<(u64, u64, u64)> {
    let line = output.lines().rev().find(|line| line.starts_with("sokmo-agent "))?;
    let mut numbers = line
        .split_whitespace()
        .nth(1)?
        .split('.')
        .map(|part| part.parse::<u64>().ok());
    let version = (numbers.next()??, numbers.next()??, numbers.next()??);
    numbers.next().is_none().then_some(version)
}

/// The protocol number in `sokmo-agent 0.4.0 protocol 1 configured`, the output of [`version`].
pub fn parse_protocol(output: &str) -> Option<u32> {
    let line = output.lines().rev().find(|line| line.starts_with("sokmo-agent "))?;
    let fields: Vec<_> = line.split_whitespace().collect();
    match fields.as_slice() {
        [_, _, "protocol", number, ..] => number.parse().ok(),
        _ => None,
    }
}

/// Whether required security setup finished: the last word of `version`'s line,
/// `configured`. Helpers before 0.3.0 do not say; they count as not configured.
pub fn is_configured(output: &str) -> bool {
    output
        .lines()
        .rev()
        .find(|line| line.starts_with("sokmo-agent "))
        .is_some_and(|line| line.split_whitespace().nth(4) == Some("configured"))
}

/// Applies the server settings this agent version needs (`sokmo-agent configure`), as the
/// package's postinst does. The panel retries failed security or tuning steps.
pub fn configure() -> RemoteCommand {
    RemoteCommand {
        key: "agent.configure".into(),
        script: format!("{HELPER} configure"),
        display: "Apply server settings and refresh site files".into(),
        stdin: None,
        timeout: std::time::Duration::from_secs(120),
    }
}

/// Read the last configure run's tuning failures.
pub fn tuning_status() -> RemoteCommand {
    RemoteCommand {
        key: "agent.tuning_status".into(),
        script: format!("{HELPER} tuning status"),
        display: "Read server tuning warnings".into(),
        stdin: None,
        timeout: std::time::Duration::from_secs(30),
    }
}

/// Select a fixed agent operation. No user input becomes part of the shell command.
pub fn reboot_window(enabled: bool) -> RemoteCommand {
    let value = if enabled { "on" } else { "off" };
    RemoteCommand {
        key: "agent.reboot_window".into(),
        script: format!("{HELPER} reboot-window {value}"),
        display: format!("Turn automatic reboots {value}"),
        stdin: None,
        timeout: std::time::Duration::from_secs(30),
    }
}

/// Apply pending PostgreSQL settings during an operator-chosen outage.
pub fn postgres_restart() -> RemoteCommand {
    RemoteCommand {
        key: "agent.postgres_restart".into(),
        script: format!("{HELPER} postgres restart"),
        display: "Restart PostgreSQL".into(),
        stdin: None,
        timeout: std::time::Duration::from_secs(180),
    }
}

/// Restarts MySQL or MariaDB for settings or an update that wait, at a moment that somebody chose. Like
/// `postgres_restart`, an agent refuses it when nothing waits.
pub fn database_restart(kind: DatabaseKind) -> RemoteCommand {
    RemoteCommand {
        key: "agent.database_restart".into(),
        script: format!("{HELPER} database restart {}", kind.key()),
        display: format!("Restart {}", kind.name()),
        stdin: None,
        timeout: std::time::Duration::from_secs(180),
    }
}

/// Upgrades sokmo-agent from apt.sokmo.io (`sokmo-agent update`). Its package then rewrites
/// the server settings that version needs.
pub fn update() -> RemoteCommand {
    RemoteCommand {
        key: "agent.update".into(),
        script: format!("{HELPER} update"),
        display: "Update sokmo-agent from apt.sokmo.io".into(),
        stdin: None,
        // apt may wait up to 2 minutes for another apt run to finish, then download and install.
        timeout: std::time::Duration::from_secs(600),
    }
}

#[cfg(test)]
mod version_tests {
    use super::*;

    #[test]
    fn an_agent_gets_the_runtime_of_a_site_only_when_it_knows_the_word() {
        let mut site = SiteTarget {
            id: 1,
            database: "shop".into(),
            domain: "shop.example.com".into(),
            runtime: Runtime::Go,
            php: None,
            php_settings: Default::default(),
            php_extensions: Default::default(),
            binary_name: "shop".into(),
            user: "shop".into(),
            base_dir: "/home/shop/shop".into(),
            port: 8001,
            health_path: "/up".into(),
            aliases: vec![],
            www_redirect: false,
            redirects: Vec::new(),
            arrival: Default::default(),
            protection: Default::default(),
            workers: Workers::default(),
        };
        let request = |site: &SiteTarget| {
            let command = apply(None, "owner-1".into(), site, WebServer::Caddy, None).unwrap();
            String::from_utf8(command.stdin.unwrap()).unwrap()
        };
        assert_eq!(
            request(&site),
            r#"{"id":1,"user":"shop","database":"shop","owner":"owner-1","slug":"shop","domain":"shop.example.com","aliases":[],"www_redirect":false,"port":8001,"binary_name":"shop","workers":1,"queues":[]}"#
        );
        for runtime in [Runtime::Go, Runtime::Rust] {
            site.runtime = runtime;
            let named = |agent| {
                let command = apply(None, "owner-1".into(), &site, WebServer::Caddy, Some(agent)).unwrap();
                serde_json::from_slice::<SiteSpec>(&command.stdin.unwrap())
                    .unwrap()
                    .runtime
            };
            assert_eq!(named((0, 12, 0)), None);
            assert_eq!([named((0, 13, 0)), named((0, 22, 0))], [Some(runtime); 2]);
        }
        site.runtime = Runtime::Php;
        assert!(apply(None, "owner-1".into(), &site, WebServer::Caddy, None).is_err());
        site.php = Some(PhpVersion::V8_5);
        let text = request(&site);
        assert!(text.ends_with(r#","runtime":"php","php":"8.5"}"#));
        let target = serde_json::from_str::<SiteSpec>(&text).unwrap().target().unwrap();
        assert_eq!((target.runtime, target.php), (Runtime::Php, Some(PhpVersion::V8_5)));
        for wrong in [r#""php":"8.2""#, r#""php":"8.5; id""#, r#""php":null"#] {
            let text = text.replace(r#""php":"8.5""#, wrong);
            assert!(serde_json::from_str::<SiteSpec>(&text).map_or(true, |spec| spec.target().is_err()));
        }
    }

    #[test]
    fn a_command_for_a_site_names_its_owner_wherever_it_has_only_the_number() {
        let command = |script: &str| RemoteCommand {
            script: script.into(),
            ..version()
        };
        for name in BY_NUMBER {
            let plain = command(&format!("set -eu\n{HELPER} {name} 41 x\n{HELPER} {name} 41 y\n"));
            assert_eq!(
                owned(plain, "owner-1").unwrap().script,
                format!("set -eu\n{HELPER} --owner owner-1 {name} 41 x\n{HELPER} --owner owner-1 {name} 41 y\n")
            );
        }
        for other in [
            "version",
            "site apply",
            "site look 41 /up 5",
            "job start",
            "db remote",
            "build start",
        ] {
            let plain = command(&format!("{HELPER} {other}"));
            assert_eq!(owned(plain.clone(), "owner-1").unwrap().script, plain.script);
        }
        assert!(owned(version(), "x; id").is_err());
    }

    #[test]
    fn a_request_without_a_web_server_means_caddy_and_an_unknown_one_is_refused() {
        // What panels before this field send, and what agents before it accept.
        let plain = r#"{"id":1,"owner":"owner-1","slug":"shop","domain":"shop.example.com","aliases":[],"www_redirect":false,"port":8001,"binary_name":"shop","workers":1,"queues":[]}"#;
        let read = |web_server: &str| {
            serde_json::from_str::<SiteSpec>(&plain.replace('}', &format!(r#","web_server":{web_server}}}"#)))
        };
        let spec: SiteSpec = serde_json::from_str(plain).unwrap();
        assert_eq!(spec.web_server, WebServer::Caddy);
        assert_eq!(read(r#""caddy""#).unwrap(), spec);
        assert_eq!(serde_json::to_string(&spec).unwrap(), plain);
        let nginx = read(r#""nginx""#).unwrap();
        assert_eq!(nginx.web_server, WebServer::Nginx);
        assert!(
            serde_json::to_string(&nginx)
                .unwrap()
                .contains(r#""web_server":"nginx""#)
        );
        for unknown in [r#""Nginx""#, r#""Caddy""#, r#""""#, r#""../caddy""#, "null", "0"] {
            assert!(read(unknown).is_err(), "{unknown}");
        }
    }

    #[test]
    fn reads_the_version_and_compares_it() {
        assert_eq!(parse_version("sokmo-agent 0.3.0 protocol 1\n"), Some((0, 3, 0)));
        assert_eq!(parse_version("noise\nsokmo-agent 1.12.4 protocol 1"), Some((1, 12, 4)));
        assert_eq!(parse_version("sokmo-agent 0.3 protocol 1"), None);
        assert_eq!(parse_version("sokmo-agent 0.3.0.1 protocol 1"), None);
        assert_eq!(parse_version("Unknown operation"), None);
        assert_eq!(
            parse_version("sokmo-agent 0.3.0 protocol 1 configured"),
            Some((0, 3, 0))
        );
        assert!(is_configured("sokmo-agent 0.3.0 protocol 1 configured"));
        assert!(!is_configured("sokmo-agent 0.3.0 protocol 1 unconfigured"));
        assert!(!is_configured("sokmo-agent 0.2.0 protocol 1"));
        assert_eq!(parse_protocol("sokmo-agent 0.4.0 protocol 1 configured"), Some(1));
        assert_eq!(parse_protocol("sokmo-agent 0.4.0 protocol 1"), Some(1));
        assert_eq!(parse_protocol("sokmo-agent 0.4.0"), None);
        assert!(parse_version("sokmo-agent 0.2.0 protocol 1").unwrap() < REQUIRED_AGENT);
    }
}

/// The most developer SSH keys one site accepts.
pub const MAX_SITE_KEYS: usize = 50;

/// Key types a site accepts. DSA is gone from OpenSSH; RSA stays for older laptops.
const SSH_KEY_TYPES: [&str; 7] = [
    "ssh-ed25519",
    "sk-ssh-ed25519@openssh.com",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp384",
    "ecdsa-sha2-nistp521",
    "sk-ecdsa-sha2-nistp256@openssh.com",
    "ssh-rsa",
];

/// One public key line, `type base64 [comment]`, with nothing else: no options (the agent adds
/// its own), no second line, and a comment of plain characters. The panel parses keys properly
/// first; this is the shape the agent checks again before it writes them.
pub fn is_ssh_key_line(line: &str) -> bool {
    let parts: Vec<&str> = line.split(' ').collect();
    let (kind, blob, comment) = match parts.as_slice() {
        [kind, blob] => (*kind, *blob, ""),
        [kind, blob, comment] => (*kind, *blob, *comment),
        _ => return false,
    };
    SSH_KEY_TYPES.contains(&kind)
        && (16..=2048).contains(&blob.len())
        && blob
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        && comment.len() <= 100
        && comment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'@' | b'.' | b'_' | b'+' | b'-'))
}

/// The developer keys that may log in as a site's user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteKeys {
    /// The panel's version of the site's grants. The agent refuses a list older than the one it
    /// applied last, so a slow request can never put back a key a later one took away.
    pub version: u64,
    /// One `type base64 [comment]` line per key.
    pub keys: Vec<String>,
    /// Missing in legacy local grants. Explicit null means no managed database.
    #[serde(default = "local_database", skip_serializing_if = "is_local_database")]
    pub database_address: Option<IpAddr>,
    /// The program at that address, which says the port. Agents before 0.15 refuse this field.
    #[serde(default, skip_serializing_if = "DatabaseKind::is_default")]
    pub database_kind: DatabaseKind,
}

fn local_database() -> Option<IpAddr> {
    Some(Ipv4Addr::LOCALHOST.into())
}

fn is_local_database(address: &Option<IpAddr>) -> bool {
    *address == local_database()
}

impl SiteKeys {
    /// Checks the count and every line.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if let Some(ip) = self.database_address
            && (ip.is_unspecified()
                || ip.is_multicast()
                || ip.to_canonical() != ip
                || (ip.is_loopback() && !is_local_database(&self.database_address)))
        {
            return Err(ValidationError::Host(ip.to_string()));
        }
        if self.keys.len() > MAX_SITE_KEYS {
            return Err(ValidationError::TooManySshKeys(MAX_SITE_KEYS));
        }
        if self.keys.iter().all(|key| is_ssh_key_line(key)) {
            Ok(())
        } else {
            Err(ValidationError::SshKey)
        }
    }
}

/// Replaces the developer keys of site `id` with `keys` (empty takes SSH access away), as of the
/// panel's grants `version`.
pub fn site_keys(id: u64, request: SiteKeys) -> Result<RemoteCommand, ValidationError> {
    request.validate()?;
    Ok(RemoteCommand {
        key: "site.keys".into(),
        display: format!("set {} SSH key(s) for site {id}", request.keys.len()),
        script: format!("{HELPER} site keys {id}"),
        stdin: Some(serde_json::to_vec(&request).map_err(|_| ValidationError::SshKey)?),
        timeout: std::time::Duration::from_secs(60),
    })
}

#[cfg(test)]
mod key_tests {
    use super::*;

    #[test]
    fn only_plain_supported_key_lines_pass() {
        let blob = "AAAAC3NzaC1lZDI1NTE5AAAAIHGyPZOZ7RwcsKpAgGTF20qbMR";
        assert!(is_ssh_key_line(&format!("ssh-ed25519 {blob} dev@laptop")));
        assert!(is_ssh_key_line(&format!("ssh-ed25519 {blob}")));
        for bad in [
            format!("command=\"sh\" ssh-ed25519 {blob}"),
            format!("ssh-dss {blob}"),
            format!("ssh-ed25519 {blob} dev@laptop\nssh-ed25519 {blob}"),
            format!("ssh-ed25519 {blob} two words"),
            format!("ssh-ed25519 {blob} $(id)"),
            "ssh-ed25519 short".to_owned(),
        ] {
            assert!(!is_ssh_key_line(&bad), "{bad}");
        }
        let many = SiteKeys {
            database_address: local_database(),
            database_kind: DatabaseKind::default(),
            version: 1,
            keys: vec![format!("ssh-ed25519 {blob}"); MAX_SITE_KEYS + 1],
        };
        assert_eq!(many.validate(), Err(ValidationError::TooManySshKeys(MAX_SITE_KEYS)));
    }
}

/// Minimum on the app server for per-site PostgreSQL forwarding destinations.
pub const DATABASE_TUNNEL_AGENT: (u64, u64, u64) = (0, 8, 1);

/// Restart web, workers and the scheduler timer as one group.
pub const ENVIRONMENT_AGENT: (u64, u64, u64) = (0, 10, 0);

/// Set up, deploy and change Laravel PHP sites.
pub const PHP_AGENT: (u64, u64, u64) = (0, 13, 0);

/// Look after PostgreSQL 15 and 16. Older agents refuse every server but one with 17, 18 or 19.
pub const OLDER_POSTGRES_AGENT: (u64, u64, u64) = (0, 15, 0);

/// Serve sites with a web server other than Caddy. Older agents know no other.
pub const WEB_SERVER_AGENT: (u64, u64, u64) = (0, 15, 0);

/// Workers for a queue whose name has more than [`SHORT_QUEUE_NAME`] characters. Older agents refuse the site.
pub const LONG_QUEUE_NAMES_AGENT: (u64, u64, u64) = (0, 17, 0);
/// The longest name of a queue that every agent takes.
pub const SHORT_QUEUE_NAME: usize = 64;

/// The agent that workers for these queues need, when not every one can run them.
pub fn agent_for_queues(queues: &[String]) -> Option<(u64, u64, u64)> {
    let long = queues.iter().any(|queue| queue.len() > SHORT_QUEUE_NAME);
    long.then_some(LONG_QUEUE_NAMES_AGENT)
}

/// Redirect other domains of a site to its main one.
pub const REDIRECTS_AGENT: (u64, u64, u64) = (0, 13, 0);

/// Prove with a word that two servers share a private network.
pub const NETWORK_PROOF_AGENT: (u64, u64, u64) = (0, 15, 0);

/// Follow a site's log for as long as someone watches it.
pub const FOLLOW_AGENT: (u64, u64, u64) = (0, 15, 0);

/// Read and follow the logs of the server itself.
pub const SERVER_LOGS_AGENT: (u64, u64, u64) = (0, 15, 0);

/// Set another password for a site's database without a trace in PostgreSQL's log.
pub const DATABASE_PASSWORD_AGENT: (u64, u64, u64) = (0, 15, 0);

/// Migrate the live release of a PHP site with the new `.env`, and not with the settings in its cache.
pub const MIGRATE_LIVE_AGENT: (u64, u64, u64) = (0, 15, 0);

/// In place of a release's folder: the one that is live.
pub const CURRENT: &str = "current";

/// The shell command that runs a task inside a release of a PHP site, as the site's user and in the
/// sandbox of its services.
pub fn release_task(id: u64, folder: &str, task: ReleaseTask) -> String {
    format!(
        "{HELPER} site release {id} {} {}",
        crate::shell::quote(folder),
        task.as_str()
    )
}

/// Makes a site use the `.env` that was just written. Laravel PHP does not read it while its
/// configuration is cached, so that comes first.
pub fn restart_environment(site: &SiteTarget) -> RemoteCommand {
    let restart = format!("{HELPER} unit {} restart environment", site.id);
    let mut command = RemoteCommand {
        key: "site.restart".into(),
        script: restart,
        display: "Restart web, workers and scheduler timer".into(),
        stdin: None,
        timeout: UNIT_RESTART_TIMEOUT,
    };
    if site.php.is_some() {
        let optimize = release_task(site.id, CURRENT, ReleaseTask::Optimize);
        command.script = format!("set -eu\n{optimize}\n{}\n", command.script);
        command.display = "Cache the configuration, reload web, restart workers and scheduler timer".into();
        command.timeout += std::time::Duration::from_secs(120);
    }
    command
}

/// The first agent that can answer `site removal`.
pub const SITE_REMOVAL_AGENT: (u64, u64, u64) = (0, 21, 0);

/// A removal that began and has not finished prevents setup.
#[derive(Deserialize, Serialize)]
pub struct SiteRemoval {
    /// Whether the server still has the marker.
    pub begun: bool,
    /// Whether the server knows the site. After a whole removal it does not.
    pub registered: bool,
}

/// Full site cleanup and optional removal of the local database, of no other site, see [`owned`], and with only the
/// copies that a person agreed to, see [`crate::copies::DropDatabase`].
pub const REMOVE_SITE_AGENT: (u64, u64, u64) = OWNER_AGENT;

/// Compare the owner of a site before a command changes it: see [`owned`].
pub const OWNER_AGENT: (u64, u64, u64) = (0, 17, 0);

/// What the agent says when a site has another owner than the panel thinks. After the panel went back to an
/// older database, a new site can get the number of one that is still on the server.
pub const NUMBER_TAKEN: &str = "The server has another site under this number";

/// The commands that change a site and know it only by its number, which comes next, and those that only ask:
/// [`owner`], `site removal` and [`site_database_failures`].
pub const BY_NUMBER: [&str; 15] = [
    "unit",
    "site owner",
    "site removal",
    "site remove",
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

/// Give a site that has no database yet another name for it. Older agents hold a site to its first one.
pub const DATABASE_NAME_AGENT: (u64, u64, u64) = (0, 15, 0);

/// What a database server says when it made a site's database and could not open the way to it. An agent
/// before 0.15.0 leaves it out.
pub const DATABASE_LEFT: &str = "The database is there, but the server could not open it";

/// Minimum on both servers for a public PostgreSQL placement.
pub const DATABASE_TLS_AGENT: (u64, u64, u64) = (0, 8, 2);

/// Minimum for hosting databases for other servers.
pub const REMOTE_DATABASE_AGENT: (u64, u64, u64) = (0, 8, 0);

/// The panel's immutable ownership mark and derived role name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseIdentity {
    /// Role and database name.
    pub name: String,
    /// Site public ID.
    pub owner: String,
    /// The program that has it. Agents before [`crate::mysql::MYSQL_SITES_AGENT`] refuse this field.
    #[serde(default, skip_serializing_if = "DatabaseKind::is_default")]
    pub kind: DatabaseKind,
}

impl DatabaseIdentity {
    /// Whether both can stand in a statement as they are.
    pub fn valid(&self) -> bool {
        crate::database::is_identifier(&self.name) && crate::database::valid_owner(&self.owner)
    }
}

/// Agents from 0.15.0 on make and remove logins for people and tools.
pub const DATABASE_LOGINS_AGENT: (u64, u64, u64) = (0, 15, 0);

const ADD_LOGIN: &str = "database.login.add";
const REMOVE_LOGIN: &str = "database.login.remove";

/// A login for a person or a tool. Its password travels on standard input only.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewDatabaseLogin {
    /// Its PostgreSQL role, which begins with the name of the site's role.
    pub name: String,
    /// What it may do.
    pub access: crate::database::LoginAccess,
    /// Letters and digits.
    pub password: String,
}

/// A login by its PostgreSQL role.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseLoginName {
    /// The role.
    pub name: String,
}

/// Makes a login for a site whose database is on its own server.
pub fn add_database_login(id: u64, login: &NewDatabaseLogin) -> Result<RemoteCommand, serde_json::Error> {
    Ok(database_login(ADD_LOGIN, "add", id, serde_json::to_vec(login)?))
}

/// Removes a login of a site whose database is on its own server.
pub fn remove_database_login(id: u64, login: &DatabaseLoginName) -> Result<RemoteCommand, serde_json::Error> {
    Ok(database_login(REMOVE_LOGIN, "remove", id, serde_json::to_vec(login)?))
}

fn database_login(key: &str, verb: &str, id: u64, stdin: Vec<u8>) -> RemoteCommand {
    RemoteCommand {
        key: key.into(),
        display: key.into(),
        script: format!("{HELPER} db login {id} {verb}"),
        stdin: Some(stdin),
        timeout: std::time::Duration::from_secs(60),
    }
}

/// The request that makes the database of a site on its own server, or gives its app another password.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteDatabaseRequest {
    /// Letters and digits.
    pub password: String,
    /// Agents before [`crate::mysql::MYSQL_SITES_AGENT`] refuse this field.
    #[serde(default, skip_serializing_if = "DatabaseKind::is_default")]
    pub kind: DatabaseKind,
}

/// Reads the numbers of a site's MySQL database on its own server, or its queue. For PostgreSQL the
/// site's own user asks.
pub fn site_database_report(id: u64, queue: bool) -> RemoteCommand {
    let (key, report) = if queue {
        ("site.queue.status", "queue")
    } else {
        ("site.database.status", "status")
    };
    RemoteCommand {
        key: key.into(),
        display: "Read site statistics".into(),
        script: format!("{HELPER} db {report} {id}"),
        stdin: None,
        timeout: std::time::Duration::from_secs(20),
    }
}

/// Reads the failed jobs of a site in MySQL or MariaDB on its own server. For PostgreSQL the site's own user asks.
/// The agent wants to know the owner, because an error can have data of the site's customers.
/// Needs [`crate::failures::FAILURES_AGENT`].
pub fn site_database_failures(id: u64, owner: &str, ask: Ask) -> Result<RemoteCommand, ValidationError> {
    let command = RemoteCommand {
        key: FAILURES.into(),
        display: "Read the failed jobs".into(),
        script: format!("{HELPER} db failures {id}"),
        stdin: Some(serde_json::to_vec(&ask).map_err(|_| ValidationError::Registration)?),
        timeout: std::time::Duration::from_secs(20),
    };
    owned(command, owner)
}

/// The key of each command that reads the failed jobs.
pub const FAILURES: &str = "site.queue.failures";

/// A request to a database-only host. All fields travel on stdin.
#[derive(Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum RemoteDatabase {
    /// Sizes of all active databases on this host.
    Sizes {},
    /// Provision the role, database and exact source grant.
    Grant {
        /// Matching site.
        site: DatabaseIdentity,
        /// Random credential.
        password: String,
        /// Source app address.
        source: std::net::IpAddr,
        /// Destination address.
        address: std::net::IpAddr,
        /// Require encrypted traffic.
        public: bool,
    },
    /// Reconcile TLS for an existing active public grant without changing its credentials.
    Certificate {
        /// Matching site.
        site: DatabaseIdentity,
    },
    /// Close access and optionally delete the owned data.
    Revoke {
        /// Matching site.
        site: DatabaseIdentity,
        /// Explicitly confirmed by an administrator.
        drop_database: bool,
        /// The copies that the administrator saw, empty when there is none. `drop_database` needs it, and the
        /// agent changes nothing while there is another one. See [`crate::copies::COPIES_AGENT`]. The answer is
        /// [`crate::copies::RemovedDatabases`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        copies: Option<Vec<crate::copies::AgreedCopy>>,
    },
    /// Lets one address reach the port of a program, without a login or a database. Ends by itself after
    /// 10 minutes.
    Open {
        /// The program.
        kind: DatabaseKind,
        /// The address of the app server.
        source: std::net::IpAddr,
        /// The address of the database server where it listens.
        address: std::net::IpAddr,
        /// Not a private network.
        public: bool,
    },
    /// Ends that, unless a site comes the same way.
    Close {
        /// The program.
        kind: DatabaseKind,
        /// The address of the app server.
        source: std::net::IpAddr,
        /// The address of the database server.
        address: std::net::IpAddr,
        /// Not a private network.
        public: bool,
    },
    /// Hands a word to one address, once, over a private network. Two networks can use the same addresses,
    /// so only the word shows that the app server reached this server and not another one.
    Prove {
        /// The private address of the app server.
        source: std::net::IpAddr,
        /// The private address of this server.
        address: std::net::IpAddr,
        /// Where it waits, one of [`PROOF_PORTS`].
        port: u16,
        /// Random letters and digits.
        word: String,
    },
    /// Read fixed statistics as the site's role.
    Status {
        /// Matching site.
        site: DatabaseIdentity,
        /// Read the queue instead of table statistics.
        queue: bool,
    },
    /// Read the failed jobs as the site's role. Needs [`crate::failures::FAILURES_AGENT`].
    Failures {
        /// Matching site.
        site: DatabaseIdentity,
        /// Which of them, and what about them.
        ask: Ask,
    },
    /// Makes a login for a person or a tool. Needs [`DATABASE_LOGINS_AGENT`].
    AddLogin {
        /// The site whose database it opens.
        site: DatabaseIdentity,
        /// The login.
        login: NewDatabaseLogin,
    },
    /// Removes such a login. Needs [`DATABASE_LOGINS_AGENT`].
    RemoveLogin {
        /// The site whose database it opened.
        site: DatabaseIdentity,
        /// The login.
        login: DatabaseLoginName,
    },
}

impl RemoteDatabase {
    /// No request values are part of the command line or display label.
    pub fn command(&self) -> Result<RemoteCommand, serde_json::Error> {
        let key = match self {
            Self::Sizes {} => "database.sizes",
            Self::Grant { .. } => "database.grant",
            Self::Certificate { .. } => "database.certificate",
            Self::Revoke { .. } => "database.revoke",
            Self::Open { .. } => "database.open",
            Self::Close { .. } => "database.close",
            Self::Prove { .. } => "database.prove",
            Self::Status { queue: false, .. } => "site.database.status",
            Self::Status { queue: true, .. } => "site.queue.status",
            Self::Failures { .. } => FAILURES,
            Self::AddLogin { .. } => ADD_LOGIN,
            Self::RemoveLogin { .. } => REMOVE_LOGIN,
        };
        // A page waits for these, also when the program over there says nothing.
        let waits = matches!(self, Self::Status { .. } | Self::Failures { .. });
        let seconds = if waits { 20 } else { 60 };
        Ok(RemoteCommand {
            key: key.into(),
            display: key.into(),
            script: format!("{HELPER} db remote"),
            stdin: Some(serde_json::to_vec(self)?),
            timeout: std::time::Duration::from_secs(seconds),
        })
    }
}

/// Linux gives none of these to an outgoing connection, so they are free.
pub const PROOF_PORTS: std::ops::RangeInclusive<u16> = 61000..=65000;
/// How long a database server waits for the app server to fetch its word.
pub const PROOF_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// RFC1918 addresses on the same /16 are candidates for an app-side TCP probe.
pub fn private_pair(source: std::net::IpAddr, address: std::net::IpAddr) -> bool {
    matches!((source,address), (std::net::IpAddr::V4(a), std::net::IpAddr::V4(b))
        if a != b && a.is_private() && b.is_private() && a.octets()[..2]==b.octets()[..2])
}

/// Accept a single bounded PEM block. The site writer verifies the certificate with OpenSSL.
pub fn valid_postgres_ca(pem: &str) -> bool {
    pem.len() <= 8192
        && pem
            .strip_prefix("-----BEGIN CERTIFICATE-----\n")
            .and_then(|s| s.strip_suffix("\n-----END CERTIFICATE-----\n"))
            .is_some_and(|body| {
                !body.is_empty()
                    && body.lines().all(|line| {
                        !line.is_empty()
                            && line
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'+' | b'='))
                    })
            })
}

/// The file in a site's `shared` folder with the authority that its database server answers to. One
/// server has one authority for all its programs.
pub fn database_ca_file(kind: DatabaseKind) -> &'static str {
    match kind {
        DatabaseKind::Postgresql => "pg-ca.pem",
        DatabaseKind::Mysql | DatabaseKind::Mariadb => "database-ca.pem",
    }
}

/// Run only as the site's account, with its validated base directory as $1 and [`database_ca_file`]
/// as $2.
pub const INSTALL_DATABASE_CA: &str = r#"set -eu
umask 027
mkdir -p "$1/shared"
cd "$1/shared"
tmp=$(mktemp ".$2.XXXXXXXX")
trap 'rm -f "$tmp"' EXIT
cat > "$tmp"
openssl x509 -in "$tmp" -noout -ext basicConstraints | grep -q 'CA:TRUE'
openssl verify -check_ss_sig -CAfile "$tmp" "$tmp" >/dev/null
chmod 0644 "$tmp"
test ! -d "$2"
mv -f "$tmp" "$2"
"#;

/// Install trust material after registration. Legacy root connections drop privileges first.
pub fn database_ca(
    site: &SiteTarget,
    kind: DatabaseKind,
    agent: bool,
    pem: &str,
) -> Result<RemoteCommand, ValidationError> {
    site.validate()?;
    if !valid_postgres_ca(pem) {
        return Err(ValidationError::Registration);
    }
    Ok(RemoteCommand {
        key: "site.pg-ca".into(),
        display: format!("Install {} CA", kind.name()),
        script: if agent {
            let operation = if kind.is_default() { "pg-ca" } else { "database-ca" };
            format!("{HELPER} site {operation} {}", site.id)
        } else {
            format!(
                "exec runuser -u {} -- /usr/bin/dash -c {} pg-ca {} {}",
                site.user,
                crate::shell::quote(INSTALL_DATABASE_CA),
                crate::shell::quote(&site.base_dir),
                database_ca_file(kind)
            )
        },
        stdin: Some(pem.as_bytes().to_vec()),
        timeout: std::time::Duration::from_secs(30),
    })
}
