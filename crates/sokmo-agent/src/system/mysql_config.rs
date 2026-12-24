use std::net::{IpAddr, Ipv4Addr};

use anyhow::{Context, Result};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::php::room::{MEASURES_ITSELF, PhpRoom, database_beside_cache, database_cache};

use super::install_files;
use crate::database::listen::missing;
use crate::database::{ask, look};
use crate::host::Host;

/// Every kind of `my.cnf` reads this folder, also the one of Ubuntu's `mysql-common`.
pub const LISTEN_FOLDER: &str = "/etc/mysql/conf.d";
/// Where MySQL listens and how it encrypts, and nothing else.
pub const LISTEN: &str = "/etc/mysql/conf.d/sokmo-listen.cnf";
pub const FOLDER: &str = "/etc/mysql/mysql.conf.d";
/// After the package's own `mysqld.cnf`, which sends the log to a file. The last value counts.
pub const SETTINGS: &str = "/etc/mysql/mysql.conf.d/sokmo.cnf";
/// The certificate for sites on other servers. The profile of MySQL lets it read below `/etc/mysql`.
pub const TLS: &str = "/etc/mysql/sokmo-tls";
/// On the disk, on every Ubuntu.
const TEMPORARY: &str = "/var/tmp";
const MYSQLD: &str = "/usr/sbin/mysqld";

/// What fits a server, in MiB.
#[derive(Debug, PartialEq, Eq)]
pub struct Settings {
    cache: u64,
    /// The log for changes. With more room, MySQL writes to its tables less often.
    log: u64,
    connections: u64,
    tables: u64,
    /// For all temporary tables together. Larger ones go to the disk.
    temporary: u64,
    measures_itself: bool,
}

impl Settings {
    pub fn new(memory: u64, postgres: bool, sites: bool) -> Self {
        let shared = database_cache(memory, postgres);
        let (cache, connections) = if sites {
            // Every process of PHP can hold one, and so can each worker and scheduler.
            let room = PhpRoom::beside(memory, Some(DatabaseKind::Mysql));
            let php = room.ready * u64::from(room.pool(1).processes);
            (shared, php + 50)
        } else {
            // Without PHP the rest is free. Half of it for the cache, half for the connections.
            let mut taken = 384 + database_beside_cache(DatabaseKind::Mysql, memory);
            if postgres {
                taken += shared + database_beside_cache(DatabaseKind::Postgresql, memory);
            }
            let half = memory.saturating_sub(taken) / 2;
            ((half / 128 * 128).max(shared), half / 4)
        };
        Self {
            cache,
            log: cache.clamp(192, 1024),
            connections: connections.next_multiple_of(50).clamp(100, 500),
            tables: (cache * 4).clamp(400, 4000),
            temporary: (cache / 8).clamp(16, 256),
            measures_itself: memory >= MEASURES_ITSELF,
        }
    }

    /// The ones that MySQL takes while it runs.
    fn live(&self) -> [(&'static str, u64); 7] {
        let mib = 1024 * 1024;
        [
            ("innodb_buffer_pool_size", self.cache * mib),
            ("innodb_redo_log_capacity", self.log * mib),
            ("innodb_log_buffer_size", 16 * mib),
            ("temptable_max_ram", self.temporary * mib),
            ("max_connections", self.connections),
            ("table_open_cache", self.tables),
            ("table_definition_cache", self.tables.clamp(800, 2000)),
        ]
    }

    pub fn text(&self) -> String {
        let mut text = String::from("# Managed by Sokmo. Edits are overwritten by the next agent.\n[mysqld]\n");
        for (name, value) in self.live() {
            text += &format!("{name} = {value}\n");
        }
        let measures = if self.measures_itself { "ON" } else { "OFF" };
        // One server has no copy of its data that reads the binary log, and it can fill the disk. And on
        // Ubuntu 26.04, /tmp is a part of the memory: large sorts would fill it.
        text + &format!(
            "performance_schema = {measures}\ntmpdir = {TEMPORARY}\ndisable_log_bin\n# To the journal.\nskip_log_error\n"
        )
    }

    /// Without a restart. The next start reads the same values from the file.
    pub fn apply(&self, host: &impl Host) -> Result<()> {
        let names = self.live().map(|(name, _)| format!("@@{name}")).join(", ");
        let now = look(host, &format!("SELECT {names};"))?;
        let changes: String = self
            .live()
            .iter()
            .zip(now.split_whitespace())
            .filter(|((_, wanted), now)| wanted.to_string() != *now)
            .map(|((name, wanted), _)| format!("SET GLOBAL {name} = {wanted};\n"))
            .collect();
        if !changes.is_empty() {
            ask(host, &changes)?;
        }
        Ok(())
    }
}

/// The settings that name the certificate, all of which MySQL also takes while it runs.
pub fn tls_files() -> [(&'static str, String); 3] {
    [
        ("ssl_ca", "ca.pem"),
        ("ssl_cert", "server.pem"),
        ("ssl_key", "server.key"),
    ]
    .map(|(name, file)| (name, format!("{TLS}/{file}")))
}

/// The server itself first, and then where sites on other servers come in. The X protocol, on a port of
/// its own, is off. Accounts have addresses and no names, so MySQL never asks a name server who comes: a
/// slow one would hold up every new connection.
fn listen(host: &impl Host, addresses: &[IpAddr]) -> Result<String> {
    let addresses = addresses.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
    let mut text = format!(
        "# Managed by Sokmo. Edits are overwritten by the next agent.\n[mysqld]\nbind_address = {addresses}\nmysqlx = OFF\nskip_name_resolve = ON\n"
    );
    if host.exists(&format!("{TLS}/server.pem"))? {
        for (name, path) in tls_files() {
            text += &format!("{name} = {path}\n");
        }
    }
    Ok(text)
}

/// Where MySQL listens from its next start on.
pub fn addresses(host: &impl Host) -> Result<Vec<IpAddr>> {
    let text = host.config(LISTEN)?.unwrap_or_default();
    let line = text.lines().find_map(|line| line.strip_prefix("bind_address = "));
    line.map_or(Ok(vec![Ipv4Addr::LOCALHOST.into()]), |line| {
        line.split(',')
            .map(|address| address.trim().parse().context("Unexpected MySQL address"))
            .collect()
    })
}

/// Puts the old files back if MySQL refuses the new ones.
pub fn write(host: &impl Host, settings: &Settings, addresses: &[IpAddr]) -> Result<()> {
    let (listen, settings) = (listen(host, addresses)?, settings.text());
    put(host, &[(LISTEN, Some(&listen)), (SETTINGS, Some(&settings))])
}

pub fn write_listen(host: &impl Host, addresses: &[IpAddr]) -> Result<()> {
    put(host, &[(LISTEN, Some(&listen(host, addresses)?))])
}

fn put(host: &impl Host, files: &[(&str, Option<&str>)]) -> Result<()> {
    install_files(host, files.iter().copied(), |changed| {
        if changed && host.exists(MYSQLD)? {
            check(host)?;
        }
        Ok(())
    })
}

pub fn check(host: &impl Host) -> Result<()> {
    host.exec(MYSQLD, &["--validate-config", "--user=mysql"])
        .context("MySQL refuses its settings")?;
    Ok(())
}

/// Whether something works only after a restart: a setting in the files, or an address that the server
/// got after the last start, which took it out of the file.
pub fn pending(host: &impl Host) -> Result<bool> {
    let value = |path: &str, name: &str| -> Result<String> {
        let text = host.config(path)?.with_context(|| format!("Missing {path}"))?;
        let line = text
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(" = "));
        Ok(line.with_context(|| format!("Missing {name}"))?.to_owned())
    };
    let measures = u8::from(value(SETTINGS, "performance_schema")? == "ON");
    let address = value(LISTEN, "bind_address")?;
    let now = look(
        host,
        "SELECT @@performance_schema, @@log_bin, @@log_error, @@tmpdir, @@bind_address,
            (SELECT COUNT(*) FROM information_schema.plugins WHERE plugin_name = 'mysqlx' AND plugin_status = 'ACTIVE'),
            @@skip_name_resolve;",
    )?;
    Ok(
        now.trim_end() != format!("{measures}\t0\tstderr\t{TEMPORARY}\t{address}\t0\t1")
            || !missing(host, DatabaseKind::Mysql)?.is_empty(),
    )
}

/// Whether no app has data here and none is connected. The database of a site that is being set up is
/// still empty.
pub fn unused(host: &impl Host) -> Result<bool> {
    let count = look(
        host,
        "SELECT (SELECT COUNT(*) FROM information_schema.tables
            WHERE table_schema NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys'))
            + (SELECT COUNT(*) FROM information_schema.processlist
            WHERE user NOT IN ('root', 'event_scheduler', 'system user'));",
    )?;
    Ok(count.trim() == "0")
}
