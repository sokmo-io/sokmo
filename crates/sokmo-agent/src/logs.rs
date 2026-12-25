//! `log <name> <lines> json` and `log <name> <lines> follow [cursor]`: the logs of the server itself.
//!
//! The names are those of [`ServerLog`]. What each of them reads is fixed here, so a request can choose
//! a log and nothing else.

use std::io;

use anyhow::{Context, Result, bail, ensure};
use sokmo_engine::WebServer;
use sokmo_engine::agent::{ServerLog, USER};
use sokmo_engine::database::POSTGRES_VERSIONS;

use crate::database::program::{MARIADB, MYSQL};
use crate::follow::Hide;
use crate::host::Host;
use crate::{Source, follow, journal, system};

/// Services of Ubuntu that say little, and matter when they do.
const SERVICES: [&str; 9] = [
    "apt-daily.service",
    "apt-daily-upgrade.service",
    "unattended-upgrades.service",
    "fail2ban.service",
    "systemd-networkd.service",
    "systemd-resolved.service",
    "systemd-timesyncd.service",
    "chrony.service",
    "systemd-oomd.service",
];
const AGENT: [&str; 4] = [
    "sokmo-updates.service",
    "sokmo-php-usage.service",
    "sokmo-php-repair.service",
    "sokmo-guard.service",
];

pub fn execute(host: &impl Host, args: &[&str], data: &[u8]) -> Result<()> {
    ensure!(data.is_empty(), "Unexpected input");
    let [name, lines, options @ ..] = args else {
        bail!("Unknown operation");
    };
    let source = source(host, ServerLog::parse(name).context("Unknown log")?)?;
    let lines = lines.parse()?;
    match options {
        ["json"] => journal(host, &source, lines, options),
        ["follow"] => follow::follow(host, &mut io::stdout(), &source, lines, None),
        ["follow", cursor] => follow::follow(host, &mut io::stdout(), &source, lines, Some(cursor)),
        _ => bail!("Unknown operation"),
    }
}

pub fn source(host: &impl Host, log: ServerLog) -> Result<Source> {
    let mut hide: Option<Hide> = None;
    let (groups, unit) = match log {
        ServerLog::WebServer => match system::web_server(host)? {
            WebServer::Caddy => (units(&["caddy.service"]), Some("caddy.service")),
            WebServer::Nginx => (
                units(&["nginx.service", "sokmo-certificates.service"]),
                Some("nginx.service"),
            ),
        },
        ServerLog::System => (system_log(), None),
        ServerLog::Agent => (agent_log(host)?, None),
        ServerLog::Postgresql => {
            let clusters = POSTGRES_VERSIONS.map(|version| format!("postgresql@{version}-main.service"));
            (units(&clusters), Some("postgresql.service"))
        }
        ServerLog::Mysql => {
            hide = Some(without_secrets);
            (units(&[MYSQL.unit]), Some(MYSQL.unit))
        }
        ServerLog::Mariadb => {
            hide = Some(without_secrets);
            (units(&[MARIADB.unit]), Some(MARIADB.unit))
        }
    };
    Ok(Source {
        filters: groups.join(&"+".to_owned()),
        fields: "--output-fields=MESSAGE,_SYSTEMD_UNIT,SYSLOG_IDENTIFIER,PRIORITY",
        unit: unit.map(str::to_owned),
        hide,
        since: None,
    })
}

/// MySQL and MariaDB write their own errors without data, each behind the time. But in a crash they also write
/// the statement that they worked on, as somebody sent it, over any number of lines without a time.
fn without_secrets(entry: &str) -> Option<String> {
    let mut entry: serde_json::Value = serde_json::from_str(entry).ok()?;
    // journalctl gives a message with strange bytes as a list of numbers.
    let message = entry["MESSAGE"].as_str()?;
    let digits = |text: &str, others: &[char]| text.chars().all(|c| c.is_ascii_digit() || others.contains(&c));
    if entry["SYSLOG_IDENTIFIER"] == "mysqld" {
        // `2026-12-24T03:38:39.123456Z`
        let (date, time) = message.split_whitespace().next()?.split_once('T')?;
        if date.len() != 10 || !digits(date, &['-']) || time.len() < 9 || !digits(time, &[':', '.', 'Z', '+', '-']) {
            return None;
        }
    } else if entry["SYSLOG_IDENTIFIER"] == "mariadbd" {
        // `2026-12-24  3:38:39 0 [Note] …`
        let mut words = message.split_whitespace();
        let (date, time, thread, level) = (words.next()?, words.next()?, words.next()?, words.next()?);
        let timed = date.len() == 10 && digits(date, &['-']) && time.len() >= 7 && digits(time, &[':']);
        if !timed || !digits(thread, &[]) || !["[Note]", "[Warning]", "[ERROR]"].contains(&level) {
            return None;
        }
    }
    let small = message.to_ascii_lowercase();
    // Only a text in quotes after one of the words can be the password.
    let secret = ["identified", "password"]
        .iter()
        .filter_map(|word| {
            let at = small.find(word)? + word.len();
            Some(at + small[at..].find(['\'', '`', '"'])?)
        })
        .min();
    if let Some(from) = secret {
        entry["MESSAGE"] = format!("{}[hidden]", &message[..from]).into();
    }
    Some(entry.to_string())
}

/// What the units write, and what systemd says about them.
fn units(names: &[impl AsRef<str>]) -> Vec<Vec<String>> {
    let each = |field: &str| names.iter().map(|name| format!("{field}={}", name.as_ref())).collect();
    let mut about: Vec<String> = each("UNIT");
    about.insert(0, "_PID=1".to_owned());
    vec![each("_SYSTEMD_UNIT"), about]
}

/// Messages of this level and the more serious ones.
fn up_to(level: u8, of: &str) -> Vec<String> {
    let mut group = vec![of.to_owned()];
    group.extend((0..=level).map(|level| format!("PRIORITY={level}")));
    group
}

fn system_log() -> Vec<Vec<String>> {
    vec![
        // The firewall's warning about each blocked packet would hide everything else.
        up_to(3, "_TRANSPORT=kernel"),
        // Not the start of each scheduler, every minute.
        up_to(5, "_PID=1"),
        // Not each sign-in of the panel, nor of who tries passwords.
        up_to(5, "_SYSTEMD_UNIT=ssh.service"),
        SERVICES.map(|name| format!("_SYSTEMD_UNIT={name}")).into(),
    ]
}

/// The agent runs with sudo, which writes down each command. Commands of other people are not shown:
/// their arguments can hold a password.
fn agent_log(host: &impl Host) -> Result<Vec<Vec<String>>> {
    let mut groups = units(&AGENT);
    let entry = host.run("/usr/bin/getent", &["passwd", USER], &[], &[0, 2])?;
    if let Some(uid) = entry.split(':').nth(2).and_then(|uid| uid.parse::<u32>().ok()) {
        let login = format!("_AUDIT_LOGINUID={uid}");
        let mut sudo = up_to(5, "SYSLOG_IDENTIFIER=sudo");
        sudo.insert(0, login.clone());
        groups.push(sudo);
        // The sudo of Ubuntu 26.04 writes a command at the level of PAM's lines, but to "auth" where
        // PAM writes to "authpriv".
        groups.push(vec![
            login,
            "SYSLOG_IDENTIFIER=sudo".to_owned(),
            "SYSLOG_FACILITY=4".to_owned(),
        ]);
    }
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[derive(Default)]
    struct Server {
        nginx: bool,
        history: RefCell<Vec<String>>,
    }

    impl Host for Server {
        fn config(&self, path: &str) -> Result<Option<String>> {
            assert_eq!(path, "/var/lib/sokmo/web_server.json");
            Ok(self.nginx.then(|| "\"nginx\"".to_owned()))
        }

        fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            if program == "/usr/bin/getent" {
                return Ok("sokmo:x:990:990::/home/sokmo:/bin/sh\n".to_owned());
            }
            self.history.borrow_mut().push(format!("{program} {}", args.join(" ")));
            Ok("loaded".to_owned())
        }
    }

    fn filters(server: &Server, log: ServerLog) -> String {
        source(server, log).unwrap().filters.join(" ")
    }

    #[test]
    fn a_request_can_only_choose_one_of_the_fixed_logs() {
        let server = Server::default();
        for args in [
            &["ssh.service", "200", "json"][..],
            &["../caddy", "200", "json"],
            &["--file=/etc/shadow", "200", "json"],
            &["system", "--file=/etc/shadow", "json"],
            &["system", "200", "follow", "--file=/etc/shadow"],
            &["system", "200", "json", "s=1"],
            &["system", "200", "short"],
            &["system", "200"],
            &["system"],
        ] {
            assert!(execute(&server, args, &[]).is_err(), "{args:?}");
        }
        assert!(execute(&server, &["system", "200", "json"], b"{}").is_err());
        assert!(server.history.borrow().is_empty(), "nothing ran");

        execute(&server, &["web-server", "99999", "json"], &[]).unwrap();
        assert_eq!(
            server.history.borrow()[0],
            "/usr/bin/journalctl --no-pager -o json -n 2000 --quiet \
             --output-fields=MESSAGE,_SYSTEMD_UNIT,SYSLOG_IDENTIFIER,PRIORITY \
             _SYSTEMD_UNIT=caddy.service + _PID=1 UNIT=caddy.service"
        );
    }

    #[test]
    fn each_log_reads_the_programs_of_this_server() {
        let caddy = Server::default();
        let nginx = Server {
            nginx: true,
            ..Default::default()
        };
        assert_eq!(
            filters(&nginx, ServerLog::WebServer),
            "_SYSTEMD_UNIT=nginx.service _SYSTEMD_UNIT=sokmo-certificates.service \
             + _PID=1 UNIT=nginx.service UNIT=sokmo-certificates.service"
        );
        assert!(!filters(&caddy, ServerLog::WebServer).contains("nginx"));
        let postgresql = filters(&caddy, ServerLog::Postgresql);
        for version in POSTGRES_VERSIONS {
            assert!(postgresql.contains(&format!("_SYSTEMD_UNIT=postgresql@{version}-main.service")));
        }
        assert!(
            filters(&caddy, ServerLog::System)
                .starts_with("_TRANSPORT=kernel PRIORITY=0 PRIORITY=1 PRIORITY=2 PRIORITY=3 + _PID=1 PRIORITY=0")
        );
        assert!(filters(&caddy, ServerLog::Agent).ends_with(
            "+ _AUDIT_LOGINUID=990 SYSLOG_IDENTIFIER=sudo PRIORITY=0 PRIORITY=1 PRIORITY=2 PRIORITY=3 PRIORITY=4 PRIORITY=5 \
             + _AUDIT_LOGINUID=990 SYSLOG_IDENTIFIER=sudo SYSLOG_FACILITY=4"
        ));
    }

    #[test]
    fn the_log_of_mysql_never_shows_a_password() {
        let server = Server::default();
        assert_eq!(
            filters(&server, ServerLog::Mysql),
            "_SYSTEMD_UNIT=mysql.service + _PID=1 UNIT=mysql.service"
        );
        let hide = source(&server, ServerLog::Mysql).unwrap().hide.unwrap();
        let entry = |message: &str| {
            let message = serde_json::to_string(message).unwrap();
            format!(r#"{{"MESSAGE":{message},"SYSLOG_IDENTIFIER":"mysqld","__CURSOR":"s=1"}}"#)
        };
        for (message, shown) in [
            (
                "2026-12-24T03:38:39.123456Z 0 [System] ready for connections. Version: '9.7.4'",
                "2026-12-24T03:38:39.123456Z 0 [System] ready for connections. Version: '9.7.4'",
            ),
            (
                "2026-12-24T03:38:39Z 0 [Note] identified by 'planted \"é\"'",
                "2026-12-24T03:38:39Z 0 [Note] identified by [hidden]",
            ),
            (
                "2026-12-24T03:38:39Z 0 [Note] SET PASSWORD = \"planted\"",
                "2026-12-24T03:38:39Z 0 [Note] SET PASSWORD = [hidden]",
            ),
        ] {
            assert_eq!(hide(&entry(message)).unwrap(), entry(shown));
        }
        for line in [
            "Query (7f31): INSERT INTO users VALUES (1,",
            "'planted')",
            "",
            "Status: planted",
        ] {
            assert_eq!(hide(&entry(line)), None, "{line}");
        }
        let started = entry("Started mysql.service.").replace("mysqld", "systemd");
        assert_eq!(hide(&started), Some(started));
        assert_eq!(hide(r#"{"__CURSOR":"s=1","MESSAGE":[112,108]}"#), None);
    }

    #[test]
    fn the_log_of_mariadb_never_shows_a_password() {
        let server = Server::default();
        assert_eq!(
            filters(&server, ServerLog::Mariadb),
            "_SYSTEMD_UNIT=mariadb.service + _PID=1 UNIT=mariadb.service"
        );
        let hide = source(&server, ServerLog::Mariadb).unwrap().hide.unwrap();
        let entry = |message: &str| {
            let message = serde_json::to_string(message).unwrap();
            format!(r#"{{"MESSAGE":{message},"SYSLOG_IDENTIFIER":"mariadbd","__CURSOR":"s=1"}}"#)
        };
        for line in [
            "2026-12-25  8:01:42 0 [Note] /usr/sbin/mariadbd: ready for connections.",
            "2026-12-25 18:01:42 0 [ERROR] mariadbd: Table './shop/users' is marked as crashed",
            "2026-12-25  8:01:42 31 [Warning] Access denied for user 'shop'@'127.0.0.1'",
        ] {
            assert_eq!(hide(&entry(line)).unwrap(), entry(line));
        }
        assert_eq!(
            hide(&entry("2026-12-25  8:01:42 0 [Note] identified by 'planted'")).unwrap(),
            entry("2026-12-25  8:01:42 0 [Note] identified by [hidden]")
        );
        for line in [
            "Query (0x7f31): INSERT INTO users VALUES (1,",
            "'planted')",
            "2026-12-25 08:01:42 planted",
            "2026-12-25 planted",
            "",
        ] {
            assert_eq!(hide(&entry(line)), None, "{line}");
        }
        let started = entry("Started mariadb.service.").replace("mariadbd", "systemd");
        assert_eq!(hide(&started), Some(started));
    }

    #[test]
    fn no_log_shows_the_lines_of_a_site_or_the_panel() {
        for log in ServerLog::ALL {
            let filters = filters(&Server::default(), log);
            assert!(
                !filters.contains("sokmo-web") && !filters.contains("sokmo-worker"),
                "{log:?}"
            );
            for group in filters.split(" + ") {
                assert!(
                    ["_SYSTEMD_UNIT=", "_PID=1", "_TRANSPORT=kernel", "_AUDIT_LOGINUID="]
                        .iter()
                        .any(|field| group.starts_with(field)),
                    "{group}"
                );
            }
        }
    }
}
