use anyhow::{Context, Result};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::php::room::{MEASURES_ITSELF, PhpRoom, database_beside_cache, database_cache};

use super::install_files;
use crate::database::{ask, look};
use crate::host::Host;

/// Every kind of `my.cnf` reads this folder, also the one of Ubuntu's `mysql-common`.
pub const LISTEN_FOLDER: &str = "/etc/mysql/conf.d";
/// Where MySQL listens and how it encrypts, and nothing else.
pub(super) const LISTEN: &str = "/etc/mysql/conf.d/sokmo-listen.cnf";
pub const FOLDER: &str = "/etc/mysql/mysql.conf.d";
/// After the package's own `mysqld.cnf`, which sends the log to a file. The last value counts.
pub(super) const SETTINGS: &str = "/etc/mysql/mysql.conf.d/sokmo.cnf";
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

/// Only the server itself reaches it. The X protocol, on a port of its own, is off.
fn listen() -> String {
    "# Managed by Sokmo. Edits are overwritten by the next agent.\n[mysqld]\nbind_address = 127.0.0.1\nmysqlx = OFF\n"
        .into()
}

/// Puts the old files back if MySQL refuses the new ones.
pub fn write(host: &impl Host, settings: &Settings) -> Result<()> {
    let (listen, settings) = (listen(), settings.text());
    let files = [(LISTEN, Some(listen.as_str())), (SETTINGS, Some(settings.as_str()))];
    install_files(host, files, |changed| {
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

/// Whether something in the files works only after a restart.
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
            (SELECT COUNT(*) FROM information_schema.plugins WHERE plugin_name = 'mysqlx' AND plugin_status = 'ACTIVE');",
    )?;
    Ok(now.trim_end() != format!("{measures}\t0\tstderr\t{TEMPORARY}\t{address}\t0"))
}

/// Whether no app has a database here.
pub fn unused(host: &impl Host) -> Result<bool> {
    let count = look(
        host,
        "SELECT COUNT(*) FROM information_schema.schemata
            WHERE schema_name NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys');",
    )?;
    Ok(count.trim() == "0")
}
