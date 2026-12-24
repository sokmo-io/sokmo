//! MySQL beside PostgreSQL or without it, from repo.mysql.com. MariaDB comes later on the same parts:
//! what differs between the two stands in [`Program`] and in [`mysql_config`].
//!
//! Sokmo's settings are on the disk before the package, so the program never listens to the internet.
//! And while [`UNFINISHED`] exists its service does not start, whoever starts it: a first installation
//! that was cut off can have a root account without a password.

use std::net::IpAddr;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::database::{DatabaseKind, DatabaseProgram};
use sokmo_engine::job::JobProblem;
use sokmo_engine::php::room::{MEASURES_ITSELF, database_beside_cache, database_fits};
use sokmo_engine::restore::Space;

use crate::SYSTEMCTL;
use crate::host::{self, Host, System};
use crate::php::{self, Php};
use crate::remote_db::{self, query};
use crate::system::start_again::{DATABASE_LIMIT, DATABASE_PAUSES, STOP_CLEARS_TRIES, clear_tries};
use crate::system::{self, Tuning, change_unit, install_files, mysql_config, role};

pub mod answers;
pub mod listen;
pub mod sites;

pub const MYSQL_UNIT: &str = "mysql.service";

/// What Sokmo installed, from before its first package on.
const STATE: &str = "/var/lib/sokmo/database.json";
const UNFINISHED: &str = "/var/lib/sokmo/database-unfinished";
/// Both programs keep their data here.
pub const DATA: &str = "/var/lib/mysql";
const MYSQLD: &str = "/usr/sbin/mysqld";
/// The packages, the first data and the log for changes, with 1 GB left over. Measured: 540 MB and the log.
const DISK: u64 = 2 * 1024 * 1024 * 1024;
/// How long `database status` waits for one program.
const PATIENCE: &str = "5";

/// What differs between the programs.
struct Program {
    kind: DatabaseKind,
    /// The maker's key, and its whole fingerprint.
    key: &'static str,
    fingerprint: &'static str,
    key_path: &'static str,
    source_path: &'static str,
    pin_path: &'static str,
    apt_path: &'static str,
    /// Whose packages unattended-upgrades may install: the `Origin` of the source.
    origin: &'static str,
    package: &'static str,
    unit: &'static str,
    /// The folder of the unit's own additions.
    drop_in: &'static str,
}

const MYSQL: Program = Program {
    kind: DatabaseKind::Mysql,
    // From https://repo.mysql.com/RPM-GPG-KEY-mysql-2025. It expires on 23 October 2027.
    key: include_str!("database/mysql.asc"),
    fingerprint: "BCA43417C3B485DD128EC6D4B7B3B788A8D3785C",
    key_path: "/usr/share/keyrings/sokmo-mysql.asc",
    source_path: "/etc/apt/sources.list.d/sokmo-mysql.sources",
    pin_path: "/etc/apt/preferences.d/sokmo-mysql",
    apt_path: "/etc/apt/apt.conf.d/54sokmo-mysql",
    origin: "MySQL",
    package: "mysql-community-server",
    unit: MYSQL_UNIT,
    drop_in: "/etc/systemd/system/mysql.service.d",
};

/// Above 500, so Ubuntu's own MySQL never takes turns with this one.
const MYSQL_PIN: &str = "Package: mysql-common mysql-client mysql-community-*
Pin: origin repo.mysql.com
Pin-Priority: 600

Package: *
Pin: origin repo.mysql.com
Pin-Priority: -1
";

impl Program {
    fn of(kind: DatabaseKind) -> Result<&'static Self> {
        match kind {
            DatabaseKind::Mysql => Ok(&MYSQL),
            DatabaseKind::Mariadb => bail!("This agent cannot install MariaDB yet"),
            DatabaseKind::Postgresql => bail!("PostgreSQL comes with the setup of the server"),
        }
    }

    /// In this order: without the pin, the source could replace other packages. The source has one
    /// version only, so an update never brings the next one.
    fn source_files(&self, version: &str, codename: &str) -> [(&'static str, String); 4] {
        let source = format!(
            "# Managed by the sokmo-agent package.
Types: deb
URIs: https://repo.mysql.com/apt/ubuntu/
Suites: {codename}
Components: mysql-{version}-lts
Architectures: amd64
Signed-By: {}
",
            self.key_path
        );
        let apt = format!(
            "// Managed by the sokmo-agent package.
Unattended-Upgrade::Origins-Pattern {{ \"origin={},codename=${{distro_codename}}\"; }};
",
            self.origin
        );
        [
            (self.key_path, self.key.into()),
            (self.pin_path, MYSQL_PIN.into()),
            (self.source_path, source),
            (self.apt_path, apt),
        ]
    }

    fn drop_in_path(&self) -> String {
        format!("{}/50-sokmo.conf", self.drop_in)
    }

    /// The kernel ends any other program first when the memory is full, as with PostgreSQL's own unit.
    /// The package has the rule that starts it again, which gives up in seconds. It makes no try after
    /// exit 1, a mistake in the files or on the disk, and that stays.
    fn drop_in_text(memory: u64, network: bool) -> String {
        // Measured on 2 GB with 40 busy clients: MySQL keeps 347 MB afterwards instead of 520, and is as
        // fast. With many processors the threads would wait for each other.
        let arenas = if memory < MEASURES_ITSELF {
            "Environment=MALLOC_ARENA_MAX=2\n"
        } else {
            ""
        };
        let (network, addresses) = if network {
            (
                "Wants=network-online.target\nAfter=network-online.target\n",
                "# An address that the server has no more would stop it. Without that one, the other apps go on.
ExecStartPre=-+/usr/sbin/sokmo-agent database listen\n",
            )
        } else {
            ("", "")
        };
        format!(
            "# Managed by the sokmo-agent package.
[Unit]
ConditionPathExists=!{UNFINISHED}
# At the end of the server the sites stop first.
Before=sokmo-sites.slice
{DATABASE_LIMIT}{network}
[Service]
{DATABASE_PAUSES}{STOP_CLEARS_TRIES}OOMScoreAdjust=-900
{arenas}{addresses}"
        )
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Installed {
    kind: DatabaseKind,
    version: String,
}

fn state(host: &impl Host) -> Result<Option<Installed>> {
    let Some(text) = host.config(STATE)? else {
        return Ok(None);
    };
    Ok(Some(serde_json::from_str(&text).context("Unreadable database.json")?))
}

fn ready(host: &impl Host) -> Result<Option<Installed>> {
    Ok(if host.exists(UNFINISHED)? { None } else { state(host)? })
}

/// MySQL or MariaDB, when Sokmo installed it on this server.
pub fn other(host: &impl Host) -> Result<Option<DatabaseKind>> {
    Ok(ready(host)?.map(|installed| installed.kind))
}

pub fn execute(args: &[&str], data: &[u8]) -> Result<()> {
    ensure!(data.is_empty(), "Unexpected input");
    match args {
        ["status"] => crate::say(&status(&System)),
        // Asked every minute, also while another command holds the locks.
        ["answers"] => crate::say(&answers::read(&System)?),
        ["start", kind] => {
            let kind = DatabaseKind::from_key(kind).context("Unknown database program")?;
            crate::say(&answers::start(&System, kind)?)
        }
        ["restart", kind] => {
            let kind = DatabaseKind::from_key(kind).context("Unknown database program")?;
            let _locks = host::site_locks(&System)?;
            restart(&System, kind)
        }
        // MySQL calls this before it starts, also while another command holds the locks.
        ["listen"] => listen::refresh(&System),
        _ => bail!("Unknown operation"),
    }
}

/// Whether this agent can install the program here at all.
pub fn supported(host: &impl Host, kind: DatabaseKind) -> Result<()> {
    Program::of(kind)?;
    php::codename(host)?;
    Ok(())
}

/// Changes nothing when the version is complete. After a failure or a cut it is safe to call again.
pub fn install(
    host: &impl Host,
    php: &Php<'_, impl Host>,
    kind: DatabaseKind,
    version: &str,
    space: &mut Option<Space>,
) -> Result<()> {
    let program = Program::of(kind)?;
    let wanted = Installed {
        kind,
        version: version.into(),
    };
    refuse(host, program, &wanted, space)?;
    let work = || {
        if !complete(host, program, version)? {
            add(host, php, program, &wanted)?;
        }
        make_room(host)
    };
    work().map_err(php::with_reason)
}

/// Every reason not to begin. Nothing is changed before all of them are looked at.
fn refuse(host: &impl Host, program: &Program, wanted: &Installed, space: &mut Option<Space>) -> Result<()> {
    let processor = host.exec("/usr/bin/dpkg", &["--print-architecture"])?;
    ensure!(processor.trim() == "amd64", JobProblem::NoPackagesForProcessor);
    let servers = packages(host, &["mysql*server*", "mariadb*server*", "percona*server*"])?;
    match state(host)? {
        Some(there) => {
            // A try that ended before the first package does not bind the server to its version.
            let nothing = host.exists(UNFINISHED)? && servers.is_empty();
            ensure!(nothing || there.kind == wanted.kind, JobProblem::OtherDatabaseProgram);
            ensure!(
                nothing || there.version == wanted.version,
                JobProblem::OtherDatabaseVersion
            );
            if ready(host)?.is_some() {
                return Ok(());
            }
        }
        None => {
            let is_mariadb = |name: &String| name.starts_with("mariadb");
            ensure!(
                program.kind == DatabaseKind::Mariadb || !servers.iter().any(|(name, _)| is_mariadb(name)),
                JobProblem::OtherDatabaseProgram
            );
            let listens = host.exec("/usr/bin/ss", &["-Hltn", "sport = :3306 or sport = :33060"])?;
            ensure!(
                servers.is_empty() && host.names(DATA)?.is_empty() && listens.trim().is_empty(),
                JobProblem::ForeignDatabase
            );
        }
    }
    let role = role(host)?;
    ensure!(
        database_fits(
            Tuning::memory(host)?,
            program.kind,
            role.needs("postgresql"),
            role.has_sites()
        ),
        JobProblem::ServerTooSmall
    );
    let free = host.exec("/usr/bin/df", &["-B1", "--output=avail", "/var/lib"])?;
    let free = free.lines().last().context("Missing free space")?.trim().parse()?;
    if free < DISK {
        *space = Some(Space { needed: DISK, free });
        bail!(JobProblem::DiskSpace);
    }
    Ok(())
}

/// The packages with these names, and whether each is installed completely.
fn packages(host: &impl Host, names: &[&str]) -> Result<Vec<(String, bool)>> {
    let mut args = vec!["-W", "-f", "${Package} ${db:Status-Status}\n"];
    args.extend(names);
    // 1: one of them was never installed.
    let output = host.run("/usr/bin/dpkg-query", &args, &[], &[0, 1])?;
    Ok(output
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(_, state)| !matches!(*state, "not-installed" | "config-files"))
        .map(|(name, state)| (name.to_owned(), state == "installed"))
        .collect())
}

fn complete(host: &impl Host, program: &Program, version: &str) -> Result<bool> {
    if ready(host)?.is_none() {
        return Ok(false);
    }
    for (path, content) in program.source_files(version, php::codename(host)?) {
        if host.config(path)?.as_deref() != Some(content.as_str()) {
            return Ok(false);
        }
    }
    let found = packages(host, &[program.package])?;
    Ok(found.iter().any(|(_, finished)| *finished) && is_active(host, program)? && prepared(host, version)?)
}

fn unit_state(host: &impl Host, program: &Program) -> Result<String> {
    let state = host.run(SYSTEMCTL, &["is-active", program.unit], &[], &[0, 3, 4])?;
    Ok(state.trim().to_owned())
}

fn is_active(host: &impl Host, program: &Program) -> Result<bool> {
    Ok(unit_state(host, program)? == "active")
}

fn add(host: &impl Host, php: &Php<'_, impl Host>, program: &Program, wanted: &Installed) -> Result<()> {
    let version = &wanted.version;
    php::check_key(host, program.key, program.fingerprint).context(JobProblem::WrongKey)?;
    let files = program.source_files(version, php::codename(host)?);
    let files = files.iter().map(|(path, content)| (*path, Some(content.as_str())));
    install_files(host, files, |_| php.read_source(program.source_path))?;

    let begun = host.exists(UNFINISHED)?;
    if state(host)?.as_ref() != Some(wanted) {
        // First this one: with it nothing starts, and what is there from now on is Sokmo's.
        host.save(UNFINISHED, b"")?;
        host.save(STATE, &serde_json::to_vec(wanted)?)?;
    }

    for folder in [mysql_config::LISTEN_FOLDER, mysql_config::FOLDER, program.drop_in] {
        host.exec("/usr/bin/install", &["-d", "-m", "0755", folder])?;
    }
    let addresses = listen::addresses(host)?;
    drop_in(host, program, &addresses)?;
    mysql_config::write(host, &settings(host)?, &addresses)?;
    if begun {
        // An empty folder makes the package begin again.
        empty(host)?;
    }

    // The other sources have what the package depends on. A broken one of them must not stop this.
    php.apt_get(&["update"])?;
    php.repair()?;
    php.put_in(&[program.package])?;
    ensure!(
        packages(host, &[program.package])?
            .iter()
            .any(|(_, finished)| *finished),
        JobProblem::PackagesFailed
    );
    mysql_config::check(host)?;
    if host.exists(UNFINISHED)? {
        if host.names(DATA)?.is_empty() {
            // The package prepares it only the first time.
            let script = include_str!("database/first-data.sh");
            host.exec("/usr/bin/dash", &["-ec", script, "first-data"])?;
        }
        // Together, or a count between them finds nothing to share yet and takes the mark away.
        let _locks = host::site_locks(host)?;
        crate::change::will_share(host)?;
        host.install(UNFINISHED, None)?;
    }
    clear_tries(host, program.unit)?;
    host.exec(SYSTEMCTL, &["enable", "--now", program.unit])?;
    ensure!(is_active(host, program)?, JobProblem::PackagesFailed);
    if version != "8.4" && ask(host, COMPONENT)?.trim() == "0" {
        ask(host, "INSTALL COMPONENT 'file://component_classic_hashing';")?;
    }
    ensure!(prepared(host, version)?, "MySQL is not as Sokmo sets it up");
    Ok(())
}

/// MD5() and SHA1() are no longer a part of MySQL itself, and many apps use them.
const COMPONENT: &str =
    "SELECT COUNT(*) FROM mysql.component WHERE component_urn = 'file://component_classic_hashing';";

/// The right version, a root that only root of the server is, nobody without a name, and [`COMPONENT`].
fn prepared(host: &impl Host, version: &str) -> Result<bool> {
    let answer = ask(
        host,
        "SELECT SUBSTRING_INDEX(VERSION(), '.', 2),
            (SELECT COUNT(*) FROM mysql.user WHERE user = 'root' AND host = 'localhost' AND plugin = 'auth_socket'),
            (SELECT COUNT(*) FROM mysql.user WHERE user IN ('', 'root')),
            (SELECT COUNT(*) FROM mysql.component WHERE component_urn = 'file://component_classic_hashing');",
    )?;
    let component = if version == "8.4" { "0" } else { "1" };
    Ok(answer.split_whitespace().collect::<Vec<_>>() == [version, "1", "1", component])
}

/// Everything that MySQL 8.4 and 9.7 and their packages make in a new folder with Sokmo's settings, also
/// what is there only for a moment. Read from installations that were cut off, on Ubuntu 24.04 and 26.04.
const FIRST_DATA: [&str; 32] = [
    "#ib_16384_0.dblwr",
    "#ib_16384_1.dblwr",
    "#innodb_redo",
    "#innodb_temp",
    "auto.cnf",
    "ca-key.pem",
    "ca.pem",
    "check_sector_size",
    "client-cert.pem",
    "client-key.pem",
    "ib_buffer_pool",
    "ib_buffer_pool.incomplete",
    "ibdata1",
    "ibtmp1",
    "is_writable",
    "mysql",
    "mysql.ibd",
    "mysql_upgrade_history",
    "mysqld_tmp_file_case_insensitive_test.lower-test",
    "o_direct_test",
    "performance_schema",
    "private_key.pem",
    "private_key.pem.temp",
    "public_key.pem",
    "public_key.pem.temp",
    "server-cert.pem",
    "server-key.pem",
    "sys",
    "undo_001",
    "undo_002",
    "undo_1_trunc.log",
    "undo_2_trunc.log",
];

/// The folders of [`FIRST_DATA`]. They have only files.
const FIRST_FOLDERS: [&str; 5] = ["#innodb_redo", "#innodb_temp", "mysql", "performance_schema", "sys"];

/// The tables of `performance_schema` in MySQL 8.4 and 9.7, as MySQL names their files: after 16 characters
/// a name is cut.
const MEASURES: &str = "\
    accounts binary_log_trans cond_instances data_lock_waits data_locks error_log events_errors_su \
    events_stages_cu events_stages_hi events_stages_su events_statement events_transacti events_waits_cur \
    events_waits_his events_waits_sum file_instances file_summary_by_ global_status global_variable_ \
    global_variables host_cache hosts keyring_componen keyring_keys log_status memory_summary_b memory_summary_g \
    metadata_locks mutex_instances objects_summary_ performance_time persisted_variab prepared_stateme \
    processlist replication_appl replication_asyn replication_conn replication_grou rwlock_instances \
    session_account_ session_connect_ session_status session_variable setup_actors setup_consumers \
    setup_instrument setup_loggers setup_meters setup_metrics setup_objects setup_threads socket_instances \
    socket_summary_b status_by_accoun status_by_host status_by_thread status_by_user table_handles \
    table_io_waits_s table_lock_waits temporary_accoun threads tls_channel_stat user_defined_fun \
    user_variables_b users variables_by_thr variables_info variables_metada";

/// Whether MySQL makes this file in one of [`FIRST_FOLDERS`]. Many of the names have a number. A name that is
/// only like one of them is a person's.
fn is_first_file(folder: &str, name: &str) -> bool {
    let number = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    // `general_log_213.sdi` describes the table `general_log`.
    let described = name
        .strip_suffix(".sdi")
        .and_then(|name| name.rsplit_once('_'))
        .filter(|(_, id)| number(id))
        .map(|(table, _)| table);
    match folder {
        "#innodb_redo" => name
            .strip_prefix("#ib_redo")
            .is_some_and(|rest| number(rest.strip_suffix("_tmp").unwrap_or(rest))),
        "#innodb_temp" => name
            .strip_prefix("temp_")
            .and_then(|rest| rest.strip_suffix(".ibt"))
            .is_some_and(number),
        "mysql" => {
            ["general_log.CSM", "general_log.CSV", "slow_log.CSM", "slow_log.CSV"].contains(&name)
                || described.is_some_and(|table| ["general_log", "slow_log"].contains(&table))
        }
        "performance_schema" => described.is_some_and(|table| MEASURES.split(' ').any(|name| name == table)),
        "sys" => name == "sys_config.ibd",
        _ => false,
    }
}

/// All that is in the data. Or else the first path that is not from MySQL, which makes no links.
fn first_data(host: &impl Host) -> Result<Result<Vec<String>, String>> {
    if !host.is_plain(DATA, true)? {
        return Ok(Err(DATA.to_owned()));
    }
    let mut paths = Vec::new();
    for name in host.names(DATA)? {
        let path = format!("{DATA}/{name}");
        let folder = FIRST_FOLDERS.contains(&name.as_str());
        if !FIRST_DATA.contains(&name.as_str()) || !host.is_plain(&path, folder)? {
            return Ok(Err(path));
        }
        for file in if folder { host.names(&path)? } else { Vec::new() } {
            let file_path = format!("{path}/{file}");
            if !is_first_file(&name, &file) || !host.is_plain(&file_path, false)? {
                return Ok(Err(file_path));
            }
            paths.push(file_path);
        }
        paths.push(path);
    }
    Ok(Ok(paths))
}

/// Removes the data of an installation that was cut off. Its service never ran, so nobody has used it.
fn empty(host: &impl Host) -> Result<()> {
    let Ok(paths) = first_data(host)? else {
        bail!(JobProblem::ForeignDatabase);
    };
    if !paths.is_empty() {
        host.exec("/usr/bin/find", &removal(DATA, &paths))?;
    }
    Ok(())
}

/// How `find` removes exactly these paths. It walks the folders itself and follows no link, also one that
/// appears meanwhile. A folder that got something else stays.
fn removal<'a>(data: &'a str, paths: &'a [String]) -> Vec<&'a str> {
    let mut args = vec![data, "-xdev", "-mindepth", "1", "-maxdepth", "2", "("];
    for path in paths {
        // None of the names has a character that is a pattern here.
        args.extend(["-path", path, "-o"]);
    }
    args.pop();
    args.extend([")", "-delete"]);
    args
}

/// The first file that keeps [`empty`] from its work.
pub fn in_the_way(host: &impl Host) -> Result<Option<String>> {
    if !host.exists(UNFINISHED)? {
        return Ok(None);
    }
    Ok(first_data(host)?.err().map(|path| shown(&path)))
}

/// A path as a person has to type it. Only characters that could hide or turn text around are written out.
fn shown(path: &str) -> String {
    let shown = path.chars().map(|char| match char {
        '\'' | '"' | '\\' => char.to_string(),
        char => char.escape_debug().to_string(),
    });
    shown.collect()
}

fn drop_in(host: &impl Host, program: &Program, addresses: &[IpAddr]) -> Result<()> {
    // Also while the server misses an address: it can be back at the next start.
    let network = addresses.len() > 1 || !remote_db::addresses(host, program.kind)?.is_empty();
    let text = Program::drop_in_text(Tuning::memory(host)?, network);
    change_unit(host, &program.drop_in_path(), &text)
}

fn settings(host: &impl Host) -> Result<mysql_config::Settings> {
    let role = role(host)?;
    Ok(mysql_config::Settings::new(
        Tuning::memory(host)?,
        role.needs("postgresql"),
        role.has_sites(),
    ))
}

/// PostgreSQL, the sites and the firewall for sites, after there is one more program.
fn make_room(host: &impl Host) -> Result<()> {
    let _locks = host::site_locks(host)?;
    system::share_with_databases(host)?;
    // The limit is right from the next change or the next agent on.
    if let Err(error) = crate::change::share_memory(host, None) {
        eprintln!("Cannot share the memory between the PHP sites: {error:#}");
    }
    Ok(())
}

/// Brings everything of an installed program up to date. The package's postinst comes here while dpkg
/// runs, so this never calls apt. It restarts the program only when nobody uses it.
pub fn configure(host: &impl Host) -> Result<()> {
    let Some(installed) = ready(host)? else {
        return Ok(());
    };
    let program = Program::of(installed.kind)?;
    php::check_key(host, program.key, program.fingerprint)?;
    let files = program.source_files(&installed.version, php::codename(host)?);
    let files = files.iter().map(|(path, content)| (*path, Some(content.as_str())));
    install_files(host, files, |_| Ok(()))?;
    let addresses = listen::addresses(host)?;
    let own = [
        program.drop_in_path(),
        mysql_config::LISTEN.into(),
        mysql_config::SETTINGS.into(),
    ];
    let on_disk = || -> Result<Vec<_>> { own.iter().map(|path| host.config(path)).collect() };
    let before = on_disk()?;
    drop_in(host, program, &addresses)?;
    let settings = settings(host)?;
    mysql_config::write(host, &settings, &addresses)?;
    let (state, repaired) = (unit_state(host, program)?, on_disk()? != before);
    // Broken files can be the reason, and they are right again. Without that, only a person gives it new
    // tries: this runs by itself, also before a deploy. One that starts slowly is waited for.
    if repaired && matches!(state.as_str(), "failed" | "activating") {
        clear_tries(host, program.unit)?;
    }
    if state == "activating" || (repaired && state == "failed") {
        host.exec(SYSTEMCTL, &["start", program.unit])?;
    }
    ensure!(is_active(host, program)?, "{} is not running", program.kind.name());
    settings.apply(host)?;
    if mysql_config::pending(host)? {
        if mysql_config::unused(host).unwrap_or(false) {
            clear_tries(host, program.unit)?;
            host.exec(SYSTEMCTL, &["restart", program.unit])?;
            println!("{} restarted with the new settings", program.kind.name());
        } else {
            println!("{} restart pending", program.kind.name());
        }
    }
    listen::configure(host, &addresses)
}

/// Whether settings wait for a restart. `None` without a program beside PostgreSQL.
pub fn pending(host: &impl Host) -> Result<Option<bool>> {
    match ready(host)? {
        Some(_) => Ok(Some(mysql_config::pending(host)?)),
        None => Ok(None),
    }
}

/// Where the sites on other servers do not reach a program that runs.
pub fn unreachable(host: &impl Host) -> Vec<(DatabaseKind, IpAddr)> {
    let kinds = [DatabaseKind::Postgresql, DatabaseKind::Mysql];
    let missing = |kind| listen::missing(host, kind).unwrap_or_default().into_iter();
    kinds
        .into_iter()
        .flat_map(|kind| missing(kind).map(move |address| (kind, address)))
        .collect()
}

fn restart(host: &impl Host, kind: DatabaseKind) -> Result<()> {
    if kind == DatabaseKind::Postgresql {
        return system::restart(host);
    }
    let installed = ready(host)?.filter(|installed| installed.kind == kind);
    ensure!(installed.is_some(), "{} is not on this server", kind.name());
    let program = Program::of(kind)?;
    let old = crate::updates::database_is_old(host, kind).unwrap_or(false);
    // One that is down cannot be asked, and only a start helps it.
    let down = !is_active(host, program)?;
    ensure!(
        down || old || mysql_config::pending(host)?,
        "No {} restart pending",
        kind.name()
    );
    // It would not start again with a mistake in its files.
    mysql_config::check(host)?;
    clear_tries(host, program.unit)?;
    host.exec(SYSTEMCTL, &["restart", program.unit])?;
    ensure!(
        !mysql_config::pending(host)?,
        "{} still requires a restart",
        kind.name()
    );
    Ok(())
}

/// Finishes what a killed job left, before dpkg can start the program with it.
pub fn repair(host: &impl Host) -> Result<()> {
    if host.exists(UNFINISHED)? && state(host)?.is_some() {
        empty(host)?;
    }
    Ok(())
}

/// How long the sizes of one program take at most. Together they fit in what the panel waits.
pub const SIZES: &str = "15";

/// Asks as root over the socket. The statement goes through the input, never through the arguments.
pub fn ask(host: &impl Host, sql: &str) -> Result<String> {
    ask_for(host, sql, "60")
}

/// [`ask`] for callers that do not wait long.
pub fn look(host: &impl Host, sql: &str) -> Result<String> {
    ask_for(host, sql, PATIENCE)
}

pub fn ask_for(host: &impl Host, sql: &str, seconds: &str) -> Result<String> {
    ask_as(host, "root", sql, seconds, &[])
}

/// As an account that only root of the server can be.
pub fn ask_as(host: &impl Host, user: &str, sql: &str, seconds: &str, options: &[&str]) -> Result<String> {
    let user = format!("--user={user}");
    let mut args = vec![
        "--kill-after=2",
        seconds,
        "/usr/bin/mysql",
        // Must come first. Without it, files of root could change what this does.
        "--no-defaults",
        "--protocol=socket",
        &user,
        "--batch",
        "--skip-column-names",
        "--default-character-set=utf8mb4",
    ];
    args.extend(options);
    host.run("/usr/bin/timeout", &args, sql.as_bytes(), &[0])
}

/// The programs that Sokmo looks after. What one of them does not tell stays empty.
fn status(host: &impl Host) -> Vec<DatabaseProgram> {
    let postgres = role(host).is_ok_and(|role| role.needs("postgresql"));
    let other = ready(host).ok().flatten();
    let memory = Tuning::memory(host).unwrap_or(0);
    postgres
        .then(|| postgres_status(host, memory).ok())
        .flatten()
        .into_iter()
        .chain(other.and_then(|installed| other_status(host, &installed, memory).ok()))
        .collect()
}

/// MySQL or MariaDB from Sokmo, as it is now.
pub fn beside(host: &impl Host) -> Result<Option<DatabaseProgram>> {
    ready(host)?
        .map(|installed| other_status(host, &installed, Tuning::memory(host).unwrap_or(0)))
        .transpose()
}

fn other_status(host: &impl Host, installed: &Installed, memory: u64) -> Result<DatabaseProgram> {
    let program = Program::of(installed.kind)?;
    let running = is_active(host, program).unwrap_or(false);
    // `/usr/sbin/mysqld  Ver 9.7.4 for Linux on x86_64 (MySQL Community Server - GPL)`
    // As its own user: AppArmor writes a refusal to the kernel's log each time that root starts it.
    let ask = [
        "/usr/sbin/runuser",
        "-u",
        "mysql",
        "--",
        MYSQLD,
        "--no-defaults",
        "--version",
    ];
    let version = host.exec("/usr/bin/timeout", &[&[PATIENCE], &ask[..]].concat());
    let version = version.ok().and_then(|text| {
        let mut words = text.split_whitespace().skip_while(|word| *word != "Ver");
        Some(words.nth(1)?.to_owned())
    });
    let numbers = if running {
        look(
            host,
            "SELECT @@innodb_buffer_pool_size, @@max_connections; SHOW GLOBAL STATUS LIKE 'Threads_connected';",
        )
        .unwrap_or_default()
    } else {
        String::new()
    };
    let words: Vec<&str> = numbers.split_whitespace().collect();
    let number = |at: usize| words.get(at).and_then(|word| word.parse::<u64>().ok());
    Ok(DatabaseProgram {
        kind: installed.kind,
        version: version.unwrap_or_else(|| installed.version.clone()),
        running,
        memory_bytes: if running { held(host, program.unit) } else { None },
        memory_limit_bytes: number(0).map(|cache| most(cache, installed.kind, memory)),
        // Without the one that asks.
        connections: number(3).and_then(|open| u32::try_from(open.saturating_sub(1)).ok()),
        max_connections: number(1).and_then(|most| u32::try_from(most).ok()),
    })
}

fn postgres_status(host: &impl Host, memory: u64) -> Result<DatabaseProgram> {
    let clusters = host.exec("/usr/bin/timeout", &[PATIENCE, "/usr/bin/pg_lsclusters", "--no-header"])?;
    let (major, state) = clusters
        .lines()
        .find_map(|line| match line.split_whitespace().collect::<Vec<_>>().as_slice() {
            [version, "main", "5432", state, ..] => Some((version.to_string(), state.to_string())),
            _ => None,
        })
        .context("No PostgreSQL on port 5432")?;
    ensure!(major.parse::<i16>().is_ok(), "Unexpected PostgreSQL version");
    let running = state == "online";
    // `postgres (PostgreSQL) 18.7 (Ubuntu 18.7-1.pgdg24.04+5)`
    let program = format!("/usr/lib/postgresql/{major}/bin/postgres");
    let version = host.exec("/usr/bin/timeout", &[PATIENCE, &program, "--version"]);
    let version = version
        .ok()
        .and_then(|text| Some(text.split_whitespace().nth(2)?.to_owned()));
    let numbers = if running {
        query(
            host,
            "postgres",
            "SET statement_timeout = '5s'; SELECT pg_size_bytes(current_setting('shared_buffers')), \
             current_setting('max_connections'), (SELECT count(*) FROM pg_stat_activity \
             WHERE backend_type = 'client backend' AND pid <> pg_backend_pid());",
        )
        .unwrap_or_default()
    } else {
        String::new()
    };
    let words: Vec<&str> = numbers.trim().split('|').collect();
    let number = |at: usize| words.get(at).and_then(|word| word.parse::<u64>().ok());
    Ok(DatabaseProgram {
        kind: DatabaseKind::Postgresql,
        memory_bytes: if running {
            held(host, &format!("postgresql@{major}-main.service"))
        } else {
            None
        },
        version: version.unwrap_or(major),
        running,
        memory_limit_bytes: number(0).map(|cache| most(cache, DatabaseKind::Postgresql, memory)),
        connections: number(2).and_then(|open| u32::try_from(open).ok()),
        max_connections: number(1).and_then(|most| u32::try_from(most).ok()),
    })
}

/// What a program takes with a full cache and many connections.
fn most(cache: u64, kind: DatabaseKind, memory: u64) -> u64 {
    cache + database_beside_cache(kind, memory) * 1024 * 1024
}

/// The memory of all processes of a unit, without the files that the kernel can drop at any time.
fn held(host: &impl Host, unit: &str) -> Option<u64> {
    let group = host
        .exec(SYSTEMCTL, &["show", "--property=ControlGroup", "--value", unit])
        .ok()?;
    let group = group.trim();
    if !group.starts_with("/system.slice/") || group.contains("..") {
        return None;
    }
    let stat = host.config(&format!("/sys/fs/cgroup{group}/memory.stat")).ok()??;
    let part = |name: &str| {
        stat.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(' ')?.parse::<u64>().ok())
    };
    Some(part("anon")? + part("shmem")?)
}

#[cfg(test)]
mod tests;
