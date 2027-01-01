//! The settings of MySQL and MariaDB. Both read the same kind of file, and share most names.

use std::net::{IpAddr, Ipv4Addr};

use anyhow::{Context, Result};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::php::room::{MEASURES_ITSELF, PhpRoom, database_beside_cache, database_cache, temporary_cache};

use super::install_files;
use crate::database::listen::missing;
use crate::database::program::Program;
use crate::database::{ask, look};
use crate::host::Host;

/// The certificate for sites on other servers. The profile of MySQL lets it read below `/etc/mysql`.
pub const TLS: &str = "/etc/mysql/sokmo-tls";
/// On the disk, on every Ubuntu.
const TEMPORARY: &str = "/var/tmp";
const MIB: u64 = 1024 * 1024;

/// What fits a server, in MiB.
#[derive(Debug, PartialEq, Eq)]
pub struct Settings {
    program: DatabaseKind,
    cache: u64,
    /// The log for changes. With more room, the program writes to its tables less often.
    log: u64,
    connections: u64,
    tables: u64,
    /// See [`temporary_cache`].
    temporary: u64,
    measures_itself: bool,
}

impl Settings {
    pub fn new(program: DatabaseKind, memory: u64, postgres: bool, sites: bool, panel: bool) -> Self {
        let shared = database_cache(memory, postgres);
        let (cache, connections) = if sites {
            // Every process of PHP can hold one, and so can each worker and scheduler.
            let room = PhpRoom::beside(memory, Some(program), panel);
            let php = room.ready * u64::from(room.pool(1).processes);
            (shared, php + 50)
        } else {
            // Without PHP the rest is free. Half of it for the cache, half for the connections.
            let mut taken = 384 + database_beside_cache(program, shared, memory);
            if postgres {
                taken += shared + database_beside_cache(DatabaseKind::Postgresql, shared, memory);
            }
            let half = memory.saturating_sub(taken) / 2;
            ((half / 128 * 128).max(shared), half / 4)
        };
        Self {
            program,
            cache,
            log: cache.clamp(192, 1024),
            connections: connections.next_multiple_of(50).clamp(100, 500),
            tables: (cache * 4).clamp(400, 4000),
            temporary: temporary_cache(cache),
            measures_itself: memory >= MEASURES_ITSELF,
        }
    }

    /// The ones that the program takes while it runs.
    fn live(&self) -> Vec<(&'static str, u64)> {
        let mut live = vec![("innodb_buffer_pool_size", self.cache * MIB)];
        live.extend(if self.program == DatabaseKind::Mariadb {
            // The second is the cache of MyISAM, which almost no app uses. It is 128 MB otherwise.
            vec![("innodb_log_file_size", self.log * MIB), ("key_buffer_size", 8 * MIB)]
        } else {
            vec![
                ("innodb_redo_log_capacity", self.log * MIB),
                ("innodb_log_buffer_size", 16 * MIB),
                ("temptable_max_ram", self.temporary * MIB),
            ]
        });
        live.extend([
            ("max_connections", self.connections),
            ("table_open_cache", self.tables),
            ("table_definition_cache", self.tables.clamp(800, 2000)),
        ]);
        live
    }

    pub fn text(&self) -> String {
        let mut text = String::from("# Managed by Sokmo. Edits are overwritten by the next agent.\n[mysqld]\n");
        for (name, value) in self.live() {
            text += &format!("{name} = {value}\n");
        }
        // One server has no copy of its data that reads the binary log, and it can fill the disk. And on
        // Ubuntu 26.04, /tmp is a part of the memory: large sorts would fill it.
        if self.program == DatabaseKind::Mariadb {
            // Aria has the temporary tables on the disk. And only MariaDB lets a statement read a file of
            // the app when nobody says otherwise.
            return text
                + &format!(
                    "aria_pagecache_buffer_size = {}\nperformance_schema = OFF\ntmpdir = {TEMPORARY}\nlocal_infile = OFF\nskip_log_bin\n",
                    self.temporary * MIB
                );
        }
        let measures = if self.measures_itself { "ON" } else { "OFF" };
        text + &format!(
            "performance_schema = {measures}\ntmpdir = {TEMPORARY}\ndisable_log_bin\n# To the journal.\nskip_log_error\n"
        )
    }

    /// Without a restart. The next start reads the same values from the file.
    pub fn apply(&self, host: &impl Host) -> Result<()> {
        let live = self.live();
        let names: Vec<_> = live.iter().map(|(name, _)| format!("@@{name}")).collect();
        let now = look(host, &format!("SELECT {};", names.join(", ")))?;
        let changes: String = live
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

/// The settings that name the certificate.
pub fn tls_files() -> [(&'static str, String); 3] {
    [
        ("ssl_ca", "ca.pem"),
        ("ssl_cert", "server.pem"),
        ("ssl_key", "server.key"),
    ]
    .map(|(name, file)| (name, format!("{TLS}/{file}")))
}

/// Whether the program has its own copy of all of them.
pub fn has_certificate(host: &impl Host) -> Result<bool> {
    for (_, path) in tls_files() {
        if !host.exists(&path)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The server itself first, and then where sites on other servers come in. The X protocol of MySQL, on a
/// port of its own, is off. Accounts have addresses and no names, so the program never asks a name server
/// who comes: a slow one would hold up every new connection.
fn listen(host: &impl Host, program: &Program, addresses: &[IpAddr]) -> Result<String> {
    let addresses = addresses.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
    let x_protocol = if program.kind == DatabaseKind::Mariadb {
        ""
    } else {
        "mysqlx = OFF\n"
    };
    let mut text = format!(
        "# Managed by Sokmo. Edits are overwritten by the next agent.\n[mysqld]\nbind_address = {addresses}\n{x_protocol}skip_name_resolve = ON\n"
    );
    if has_certificate(host)? {
        for (name, path) in tls_files() {
            text += &format!("{name} = {path}\n");
        }
    }
    Ok(text)
}

/// Where the program listens from its next start on.
pub fn addresses(host: &impl Host, program: &Program) -> Result<Vec<IpAddr>> {
    let text = host.config(program.listen)?.unwrap_or_default();
    let line = text.lines().find_map(|line| line.strip_prefix("bind_address = "));
    line.map_or(Ok(vec![Ipv4Addr::LOCALHOST.into()]), |line| {
        line.split(',')
            .map(|address| {
                let address = address.trim().parse();
                address.with_context(|| format!("Unexpected {} address", program.kind.name()))
            })
            .collect()
    })
}

/// Puts the old files back if the program refuses the new ones.
pub fn write(host: &impl Host, program: &Program, settings: &Settings, addresses: &[IpAddr]) -> Result<()> {
    let (listen, settings) = (listen(host, program, addresses)?, settings.text());
    put(
        host,
        program,
        &[(program.listen, Some(&listen)), (program.settings, Some(&settings))],
    )
}

pub fn write_listen(host: &impl Host, program: &Program, addresses: &[IpAddr]) -> Result<()> {
    let listen = listen(host, program, addresses)?;
    put(host, program, &[(program.listen, Some(&listen))])
}

fn put(host: &impl Host, program: &Program, files: &[(&str, Option<&str>)]) -> Result<()> {
    install_files(host, files.iter().copied(), |changed| {
        if changed && host.exists(program.server)? {
            check(host, program)?;
        }
        Ok(())
    })
}

pub fn check(host: &impl Host, program: &Program) -> Result<()> {
    host.exec(program.server, program.check)
        .with_context(|| format!("{} refuses its settings", program.kind.name()))?;
    Ok(())
}

/// Whether something works only after a restart: a setting in the files, or an address that the server
/// got after the last start, which took it out of the file.
pub fn pending(host: &impl Host, program: &Program) -> Result<bool> {
    let text = |path: &str| host.config(path)?.with_context(|| format!("Missing {path}"));
    let (listen, settings) = (text(program.listen)?, text(program.settings)?);
    let find = |text: &str, name: &str| {
        let line = text
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(" = "));
        line.map(str::to_owned)
    };
    let value = |text: &str, name: &str| find(text, name).with_context(|| format!("Missing {name}"));
    let measures = u8::from(value(&settings, "performance_schema")? == "ON");
    let address = value(&listen, "bind_address")?;
    let (question, wanted) = if program.kind == DatabaseKind::Mariadb {
        // It reads the names of these files only when it starts.
        let certificate = tls_files().map(|(name, _)| find(&listen, name).unwrap_or_default());
        let certificate = certificate.join("\t");
        let aria = value(&settings, "aria_pagecache_buffer_size")?;
        (
            "SELECT @@performance_schema, @@log_bin, @@local_infile, @@tmpdir, @@aria_pagecache_buffer_size,
            @@bind_address, COALESCE(@@ssl_ca, ''), COALESCE(@@ssl_cert, ''), COALESCE(@@ssl_key, ''),
            @@skip_name_resolve;",
            format!("{measures}\t0\t0\t{TEMPORARY}\t{aria}\t{address}\t{certificate}\t1"),
        )
    } else {
        (
            "SELECT @@performance_schema, @@log_bin, @@log_error, @@tmpdir, @@bind_address,
            (SELECT COUNT(*) FROM information_schema.plugins WHERE plugin_name = 'mysqlx' AND plugin_status = 'ACTIVE'),
            @@skip_name_resolve;",
            format!("{measures}\t0\tstderr\t{TEMPORARY}\t{address}\t0\t1"),
        )
    };
    let now = look(host, question)?;
    Ok(now.trim_end() != wanted || !missing(host, program.kind)?.is_empty())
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
