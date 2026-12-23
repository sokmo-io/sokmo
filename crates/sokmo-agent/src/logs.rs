//! `log <name> <lines> json` and `log <name> <lines> follow [cursor]`: the logs of the server itself.
//!
//! The names are those of [`ServerLog`]. What each of them reads is fixed here, so a request can choose
//! a log and nothing else.

use std::io;

use anyhow::{Context, Result, bail, ensure};
use sokmo_engine::WebServer;
use sokmo_engine::agent::{ServerLog, USER};
use sokmo_engine::database::POSTGRES_VERSIONS;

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

fn source(host: &impl Host, log: ServerLog) -> Result<Source> {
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
    };
    Ok(Source {
        filters: groups.join(&"+".to_owned()),
        fields: "--output-fields=MESSAGE,_SYSTEMD_UNIT,SYSLOG_IDENTIFIER,PRIORITY",
        unit: unit.map(str::to_owned),
    })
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
