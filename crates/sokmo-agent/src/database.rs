//! MySQL or MariaDB beside PostgreSQL or without it, from the repository of its maker. What differs
//! between the two stands in [`Program`] and in [`mysql_config`].
//!
//! Sokmo's settings are on the disk before the package, so the program never listens to the internet.
//! And while [`UNFINISHED`] exists its service does not start, whoever starts it: a first installation
//! that was cut off can have a root account without a password.

use std::net::IpAddr;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::database::{DatabaseKind, DatabaseProgram};
use sokmo_engine::database_programs::UnfinishedProgram;
use sokmo_engine::job::JobProblem;
use sokmo_engine::php::room::{MEASURES_ITSELF, database_beside_cache, database_fits, temporary_cache};
use sokmo_engine::restore::Space;

use crate::SYSTEMCTL;
use crate::host::{self, Host, System};
use crate::php::{self, Php};
use crate::registry;
use crate::remote_db::{self, query};
use crate::system::start_again::{DATABASE_LIMIT, DATABASE_PAUSES, STOP_CLEARS_TRIES, clear_tries};
use crate::system::{self, Tuning, change_unit, install_files, mysql_config, role};

pub mod answers;
mod first_data;
pub mod listen;
pub mod program;
pub mod sites;

use program::{MARIADB, MYSQL, Program};

/// What Sokmo installed, from before its first package on.
const STATE: &str = "/var/lib/sokmo/database.json";
const UNFINISHED: &str = "/var/lib/sokmo/database-unfinished";
/// From before the first start until the last step of [`install`]. The program runs and its data stays, but no
/// site gets it yet.
const STARTED: &str = "/var/lib/sokmo/database-started";
/// Both programs keep their data here.
pub const DATA: &str = "/var/lib/mysql";
/// The packages, the first data and the log for changes, with 1 GB left over. Measured: 540 MB and the log.
const DISK: u64 = 2 * 1024 * 1024 * 1024;
const MIB: u64 = 1024 * 1024;
/// How long status and ownership checks wait for one program.
pub(crate) const PATIENCE: &str = "5";

/// For a question that decides about a job. A busy server can need longer than [`PATIENCE`].
pub(crate) const BUSY: &str = "15";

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

/// Reads in the order in which [`add`] writes. The other way round, it could go on between two looks, and
/// both marks would be missed.
fn ready(host: &impl Host) -> Result<Option<Installed>> {
    let installed = begun(host)?;
    Ok(if host.exists(STARTED)? { None } else { installed })
}

/// Also while [`STARTED`] is there.
fn begun(host: &impl Host) -> Result<Option<Installed>> {
    let installed = state(host)?;
    Ok(if host.exists(UNFINISHED)? { None } else { installed })
}

/// What [`configure`] looks after, and what the others leave memory to: [`other`], and one that is not
/// finished.
pub fn there(host: &impl Host) -> Result<Option<DatabaseKind>> {
    Ok(begun(host)?.map(|installed| installed.kind))
}

/// MySQL or MariaDB, when Sokmo installed it on this server.
pub fn other(host: &impl Host) -> Result<Option<DatabaseKind>> {
    Ok(ready(host)?.map(|installed| installed.kind))
}

pub fn execute(args: &[&str], data: &[u8]) -> Result<()> {
    if args == ["exists"] {
        return crate::say(&exists(&System, data)?);
    }
    ensure!(data.is_empty(), "Unexpected input");
    match args {
        ["status"] => crate::say(&told(&System)?),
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

/// A missing owner mark says nothing about whether the name is free.
fn exists(host: &impl Host, data: &[u8]) -> Result<bool> {
    present(host, serde_json::from_slice(data).context("Invalid request")?)
}

pub fn present(host: &impl Host, request: sokmo_engine::copies::DatabaseName) -> Result<bool> {
    ensure!(request.valid(), "Invalid database name");
    let name = request.name;
    let count = match request.kind {
        DatabaseKind::Postgresql => {
            let sql = format!("SELECT COUNT(*) FROM pg_database WHERE datname = '{name}';");
            remote_db::query_for(host, PATIENCE, "postgres", &sql)?
        }
        kind => {
            ensure!(other(host)? == Some(kind), "Database program unavailable");
            let sql = format!("SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name = '{name}';");
            look(host, &sql)?
        }
    };
    match count.trim() {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => bail!("Unexpected database count"),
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
        update_every_night(host, kind)?;
        make_room(host)
    };
    work().map_err(php::with_reason)
}

/// Ubuntu's own package of MariaDB lets the program do only what that package needs, and the one of the
/// maker cannot start with it. A removal of the package without a purge leaves the file.
const PROFILE: &str = "/etc/apparmor.d/mariadbd";
const PROFILES: &str = "/usr/sbin/apparmor_parser";

fn has_profile(host: &impl Host, kind: DatabaseKind) -> Result<bool> {
    Ok(kind == DatabaseKind::Mariadb && host.exists(PROFILE)?)
}

/// The kernel keeps a profile until the server restarts, also when its file is gone. The package of the
/// maker takes one away too, but only by the name that it had before.
fn forget_profile(host: &impl Host, kind: DatabaseKind) -> Result<()> {
    if kind == DatabaseKind::Mariadb && host.exists(PROFILES)? {
        // 254: there is none.
        host.run(PROFILES, &["--remove"], b"profile mariadbd { }\n", &[0, 254])?;
    }
    Ok(())
}

/// Every reason not to begin. Nothing is changed before all of them are looked at.
fn refuse(host: &impl Host, program: &Program, wanted: &Installed, space: &mut Option<Space>) -> Result<()> {
    let processor = host.exec("/usr/bin/dpkg", &["--print-architecture"])?;
    ensure!(
        program.processors.contains(&processor.trim()),
        JobProblem::NoPackagesForProcessor
    );
    let servers = packages(host, SERVERS)?;
    match state(host)? {
        Some(there) => {
            if binds(host, &servers)? {
                ensure!(there.kind == wanted.kind, JobProblem::OtherDatabaseProgram);
                ensure!(there.version == wanted.version, JobProblem::OtherDatabaseVersion);
            }
            if ready(host)?.is_some() {
                return Ok(());
            }
        }
        None => {
            let other = if program.kind == DatabaseKind::Mariadb {
                "mysql"
            } else {
                "mariadb"
            };
            ensure!(
                !servers.iter().any(|(name, _)| name.starts_with(other)),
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
            role.has_sites(),
            registry::panel_unit(host)?.is_some()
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

/// Whether the server takes only the program and version in [`STATE`]. A try that ended before the first
/// package does not bind it.
fn binds(host: &impl Host, servers: &[(String, bool)]) -> Result<bool> {
    Ok(!(host.exists(UNFINISHED)? && servers.is_empty()))
}

/// An installation that keeps every other program and version away. Only for a server where nothing is
/// [`ready`].
fn unfinished(host: &impl Host) -> Result<Option<UnfinishedProgram>> {
    let Some(there) = state(host)? else {
        return Ok(None);
    };
    Ok(binds(host, &packages(host, SERVERS)?)?.then_some(UnfinishedProgram {
        kind: there.kind,
        version: there.version,
        unfinished: true,
    }))
}

const SERVERS: &[&str] = &["mysql*server*", "mariadb*server*", "percona*server*"];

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
    Ok(found.iter().any(|(_, finished)| *finished) && is_active(host, program)? && prepared(host, program, version)?)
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
    // Also when the program is there already and only stopped.
    ensure!(!has_profile(host, program.kind)?, JobProblem::ForeignDatabase);
    php::check_key(host, program.key, program.fingerprint).context(JobProblem::WrongKey)?;
    let codename = php::codename(host)?;
    let files = program.source_files(version, codename);
    let files = files.iter().map(|(path, content)| (*path, Some(content.as_str())));
    // An installation of the other program ended before its first package. Its source would take turns with
    // the new one, and its settings can stop the new program. Not only when STATE names it: the power can
    // fail before that is written.
    let other = if program.kind == DatabaseKind::Mariadb {
        &MYSQL
    } else {
        &MARIADB
    };
    let drop_in_path = other.drop_in_path();
    let forgotten = other.files().into_iter().chain([drop_in_path.as_str()]);
    install_files(host, forgotten.map(|path| (path, None)).chain(files), |_| {
        php.read_source(program.source_path)?;
        // The other sources have what the package depends on. A broken one of them must not stop this.
        php.apt_get(&["update"])?;
        ensure!(
            comes_from_us(host, program, version, codename)?,
            JobProblem::PackageSource
        );
        Ok(())
    })?;

    let begun = host.exists(UNFINISHED)?;
    if state(host)?.as_ref() != Some(wanted) {
        // First this one: with it nothing starts, and what is there from now on is Sokmo's.
        host.save(UNFINISHED, b"")?;
        host.save(STATE, &serde_json::to_vec(wanted)?)?;
    }

    for folder in program.folders() {
        host.exec("/usr/bin/install", &["-d", "-m", "0755", folder])?;
    }
    let addresses = listen::addresses(host, program)?;
    {
        // The reload shares its mark with configure. Let go before apt can run configure itself.
        let _lock = host::configure_lock(host)?;
        drop_in(host, program, &addresses)?;
    }
    mysql_config::write(host, program, &settings(host, program)?, &addresses)?;
    if begun {
        // An empty folder makes the package begin again.
        empty(host)?;
    }

    php.repair()?;
    forget_profile(host, program.kind)?;
    php.put_in(&[program.package])?;
    ensure!(
        packages(host, &[program.package])?
            .iter()
            .any(|(_, finished)| *finished),
        JobProblem::PackagesFailed
    );
    mysql_config::check(host, program)?;
    if host.exists(UNFINISHED)? {
        if host.names(DATA)?.is_empty() {
            // The package prepares it only the first time.
            host.exec(
                "/usr/bin/dash",
                &["-ec", program.first_data.script, "first-data", version],
            )?;
        }
        host.save(STARTED, b"")?;
        host.install(UNFINISHED, None)?;
    }
    clear_tries(host, program.unit)?;
    host.exec(SYSTEMCTL, &["enable", "--now", program.unit])?;
    ensure!(is_active(host, program)?, JobProblem::PackagesFailed);
    let _locks = host::site_locks(host)?;
    finish(host, program, version)
}

/// What only a program that runs can do. The caller has the lock of [`configure`].
fn finish(host: &impl Host, program: &Program, version: &str) -> Result<()> {
    if program.kind == DatabaseKind::Mariadb {
        ask(host, ONLY_ROOT)?;
    } else {
        add_component(host, version)?;
    }
    ensure!(
        prepared(host, program, version)?,
        "{} is not as Sokmo sets it up",
        program.kind.name()
    );
    Ok(())
}

/// From here on it is there for sites. The caller has the lock of [`configure`].
fn finished(host: &impl Host) -> Result<()> {
    if host.exists(STARTED)? {
        // Together, or a count between them finds nothing to share yet and takes the mark away.
        crate::change::will_share(host)?;
        host.install(STARTED, None)?;
    }
    Ok(())
}

fn add_component(host: &impl Host, version: &str) -> Result<()> {
    if version != "8.4" && ask(host, COMPONENT)?.trim() == "0" {
        ask(host, "INSTALL COMPONENT 'file://component_classic_hashing';")?;
    }
    Ok(())
}

/// Whether apt can take the package only from the source with this version. Another source on the server can
/// have a newer one, or the same.
fn comes_from_us(host: &impl Host, program: &Program, version: &str, codename: &str) -> Result<bool> {
    let output = host.exec("/usr/bin/apt-cache", &["policy", program.package])?;
    let candidate = output.lines().find_map(|line| line.strip_prefix("  Candidate: "));
    // A version and its priority, then one line for each source that has it, further to the right.
    let mut lines = output.lines().skip_while(|line| {
        let mut words = line.trim_start_matches(" ***").split_whitespace();
        !line.starts_with(' ') || words.next() != candidate || words.count() != 1
    });
    lines.next();
    // The last one is no source: it says what is installed.
    let mut sources = lines
        .take_while(|line| line.starts_with("        "))
        .filter(|line| !line.ends_with(" /var/lib/dpkg/status"))
        .peekable();
    Ok(sources.peek().is_some() && sources.all(|line| program.is_source(version, codename, line)))
}

/// The setup of a server writes it where the nightly updates were off: a database that was there before Sokmo
/// stays as it is.
const KEPT_FROM_UPDATES: &str = "/etc/apt/apt.conf.d/51-sokmo-keep-database";

/// Takes the program out of it once its package comes from Sokmo, which updates it every night.
fn update_every_night(host: &impl Host, kind: DatabaseKind) -> Result<()> {
    const RULE: &str = "Unattended-Upgrade::Package-Blacklist:: ";
    let text = host.config(KEPT_FROM_UPDATES)?.unwrap_or_default();
    let own = format!("{RULE}\"^{}\";\n", kind.key());
    let rest = text.replace(&own, "");
    if rest != text {
        host.install(KEPT_FROM_UPDATES, rest.contains(RULE).then_some(rest.as_str()))?;
    }
    Ok(())
}

/// The package also lets the Unix user `mysql` do everything, and leaves root a password that is no hash.
const ONLY_ROOT: &str = "DROP USER IF EXISTS 'mysql'@'localhost';
ALTER USER 'root'@'localhost' IDENTIFIED VIA unix_socket;";

/// MD5() and SHA1() are no longer a part of MySQL itself, and many apps use them.
const COMPONENT: &str =
    "SELECT COUNT(*) FROM mysql.component WHERE component_urn = 'file://component_classic_hashing';";

/// The right version, a root that only root of the server is, nobody without a name, and what
/// [`ONLY_ROOT`] and [`COMPONENT`] are for.
fn prepared(host: &impl Host, program: &Program, version: &str) -> Result<bool> {
    if program.kind == DatabaseKind::Mariadb {
        let answer = ask(
            host,
            "SELECT SUBSTRING_INDEX(VERSION(), '.', 2),
            (SELECT COUNT(*) FROM mysql.global_priv WHERE user = 'root' AND host = 'localhost'
                AND JSON_VALUE(Priv, '$.plugin') = 'unix_socket'
                    AND COALESCE(JSON_EXTRACT(Priv, '$.auth_or'), '[{}]') = '[{}]'),
            (SELECT COUNT(*) FROM mysql.global_priv WHERE user IN ('', 'root', 'mysql'));",
        )?;
        return Ok(answer.split_whitespace().collect::<Vec<_>>() == [version, "1", "1"]);
    }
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

/// All that is in the data. Or else the first path that is not from the program, which makes no links.
fn first_data(host: &impl Host) -> Result<Result<Vec<String>, String>> {
    if !host.is_plain(DATA, true)? {
        return Ok(Err(DATA.to_owned()));
    }
    // Without a program there is no data either.
    let first = &Program::here(host)?.unwrap_or(&MYSQL).first_data;
    let mut paths = Vec::new();
    for name in host.names(DATA)? {
        let path = format!("{DATA}/{name}");
        let folder = first.folders.contains(&name.as_str());
        if !first.names.contains(&name.as_str()) || !host.is_plain(&path, folder)? {
            return Ok(Err(path));
        }
        for file in if folder { host.names(&path)? } else { Vec::new() } {
            let file_path = format!("{path}/{file}");
            if !(first.is_file)(&name, &file) || !host.is_plain(&file_path, false)? {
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

/// The first file that keeps [`empty`] from its work, or else [`PROFILE`] when that is all.
pub fn in_the_way(host: &impl Host, kind: DatabaseKind) -> Result<Option<String>> {
    let data = if host.exists(UNFINISHED)? {
        first_data(host)?.err()
    } else if state(host)?.is_some() || (packages(host, SERVERS)?.is_empty() && host.names(DATA)?.is_empty()) {
        None
    } else {
        return Ok(None);
    };
    let path = match data {
        None if has_profile(host, kind)? => Some(PROFILE.to_owned()),
        data => data,
    };
    Ok(path.map(|path| shown(&path)))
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
    let text = drop_in_text(Tuning::memory(host)?, network);
    change_unit(host, &program.drop_in_path(), &text)
}

fn settings(host: &impl Host, program: &Program) -> Result<mysql_config::Settings> {
    let role = role(host)?;
    Ok(mysql_config::Settings::new(
        program.kind,
        Tuning::memory(host)?,
        role.needs("postgresql"),
        role.has_sites(),
        registry::panel_unit(host)?.is_some(),
    ))
}

/// PostgreSQL, the sites and the firewall for sites, after there is one more program.
fn make_room(host: &impl Host) -> Result<()> {
    let _locks = host::site_locks(host)?;
    system::share_with_databases(host)?;
    finished(host)?;
    // The limit is right from the next change or the next agent on.
    if let Err(error) = crate::change::share_memory(host, None) {
        eprintln!("Cannot share the memory between the PHP sites: {error:#}");
    }
    Ok(())
}

/// Brings everything of an installed program up to date. The package's postinst comes here while dpkg
/// runs, so this never calls apt. It restarts the program only when nobody uses it.
pub fn configure(host: &impl Host) -> Result<()> {
    let Some(installed) = begun(host)? else {
        return Ok(());
    };
    let program = Program::of(installed.kind)?;
    php::check_key(host, program.key, program.fingerprint)?;
    let files = program.source_files(&installed.version, php::codename(host)?);
    let files = files.iter().map(|(path, content)| (*path, Some(content.as_str())));
    install_files(host, files, |_| Ok(()))?;
    let addresses = listen::addresses(host, program)?;
    let own = [program.drop_in_path(), program.listen.into(), program.settings.into()];
    let on_disk = || -> Result<Vec<_>> { own.iter().map(|path| host.config(path)).collect() };
    let before = on_disk()?;
    drop_in(host, program, &addresses)?;
    // One that cannot be made stops nothing else.
    let certificate = listen::renew(host, program, &addresses);
    let settings = settings(host, program)?;
    mysql_config::write(host, program, &settings, &addresses)?;
    let first = host.exists(STARTED)?;
    if first {
        clear_tries(host, program.unit)?;
        host.exec(SYSTEMCTL, &["enable", "--now", program.unit])?;
    }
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
    update_every_night(host, program.kind)?;
    if first {
        finish(host, program, &installed.version)?;
        system::share_with_databases(host)?;
        finished(host)?;
    } else if program.kind == DatabaseKind::Mysql {
        // Agents before 0.17.0 could be cut off right before it, and wrote nothing down.
        add_component(host, &installed.version)?;
    }
    settings.apply(host)?;
    if mysql_config::pending(host, program)? {
        // Without the files its settings name no certificate, and a restart would take it from the sites.
        let keeps_certificate = certificate.is_ok() || mysql_config::has_certificate(host)?;
        if keeps_certificate && mysql_config::unused(host).unwrap_or(false) {
            clear_tries(host, program.unit)?;
            host.exec(SYSTEMCTL, &["restart", program.unit])?;
            println!("{} restarted with the new settings", program.kind.name());
        } else {
            println!("{} restart pending", program.kind.name());
        }
    }
    match certificate? {
        Some(certificate) => listen::show(host, program, certificate),
        None => Ok(()),
    }
}

/// Whether settings wait for a restart. `None` without a program beside PostgreSQL.
pub fn pending(host: &impl Host) -> Result<Option<bool>> {
    match ready(host)? {
        Some(installed) => Ok(Some(mysql_config::pending(host, Program::of(installed.kind)?)?)),
        None => Ok(None),
    }
}

/// Where the sites on other servers do not reach a program that runs.
pub fn unreachable(host: &impl Host) -> Vec<(DatabaseKind, IpAddr)> {
    let missing = |kind| listen::missing(host, kind).unwrap_or_default().into_iter();
    DatabaseKind::ALL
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
        down || old || mysql_config::pending(host, program)?,
        "No {} restart pending",
        kind.name()
    );
    // It would not start again with a mistake in its files.
    mysql_config::check(host, program)?;
    clear_tries(host, program.unit)?;
    host.exec(SYSTEMCTL, &["restart", program.unit])?;
    ensure!(
        !mysql_config::pending(host, program)?,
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
    let program = Program::here(host)?.unwrap_or(&MYSQL);
    let user = format!("--user={user}");
    let mut args = vec![
        "--kill-after=2",
        seconds,
        program.client,
        // Must come first. Without it, files of root could change what this does.
        "--no-defaults",
        "--protocol=socket",
        &user,
        "--batch",
        "--skip-column-names",
        "--default-character-set=utf8mb4",
    ];
    args.extend(program.client_options);
    args.extend(program.socket_options);
    args.extend(options);
    host.run("/usr/bin/timeout", &args, sql.as_bytes(), &[0])
}

/// One entry in the answer to `database status`.
#[derive(Serialize)]
#[serde(untagged)]
enum Told {
    Program(DatabaseProgram),
    Unfinished(UnfinishedProgram),
}

/// The whole answer to `database status`. It fails when nobody can say what is unfinished: the panel then
/// keeps what it knew.
fn told(host: &impl Host) -> Result<Vec<Told>> {
    // One look for both kinds of entry: an installation can end while the programs are asked.
    let ready = ready(host)?;
    let unfinished = if ready.is_none() { unfinished(host)? } else { None };
    let programs = status(host, ready).into_iter().map(Told::Program);
    Ok(programs.chain(unfinished.map(Told::Unfinished)).collect())
}

/// PostgreSQL and the `other` one. What one of them does not tell stays empty.
fn status(host: &impl Host, other: Option<Installed>) -> Vec<DatabaseProgram> {
    let postgres = role(host).is_ok_and(|role| role.needs("postgresql"));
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
    // `/usr/sbin/mariadbd  Ver 12.3.4-MariaDB-ubu2404 for debian-linux-gnu on x86_64 (mariadb.org …)`
    // As its own user: AppArmor writes a refusal to the kernel's log each time that root starts it.
    let ask = [
        "/usr/sbin/runuser",
        "-u",
        "mysql",
        "--",
        program.server,
        "--no-defaults",
        "--version",
    ];
    let version = host.exec("/usr/bin/timeout", &[&[PATIENCE], &ask[..]].concat());
    let version = version.ok().and_then(|text| {
        let mut words = text.split_whitespace().skip_while(|word| *word != "Ver");
        Some(words.nth(1)?.split('-').next()?.to_owned())
    });
    let mariadb = installed.kind == DatabaseKind::Mariadb;
    let numbers = if running {
        let aria = if mariadb { ", @@aria_pagecache_buffer_size" } else { "" };
        look(
            host,
            &format!(
                "SELECT @@innodb_buffer_pool_size, @@max_connections{aria}; SHOW GLOBAL STATUS LIKE 'Threads_connected';"
            ),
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
        panel_memory_bytes: None,
        memory_limit_bytes: number(0).map(|cache| match number(2).filter(|_| mariadb) {
            // Until its next start it keeps the one it has, whatever the other cache is now.
            Some(aria) => cache + most(0, installed.kind, memory) - temporary_cache(0) * MIB + aria,
            None => most(cache, installed.kind, memory),
        }),
        // Without the one that asks.
        connections: number(if mariadb { 4 } else { 3 }).and_then(|open| u32::try_from(open.saturating_sub(1)).ok()),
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
        panel_memory_bytes: panel_memory(host),
        version: version.unwrap_or(major),
        running,
        memory_limit_bytes: number(0).map(|cache| most(cache, DatabaseKind::Postgresql, memory)),
        connections: number(2).and_then(|open| u32::try_from(open).ok()),
        max_connections: number(1).and_then(|most| u32::try_from(most).ok()),
    })
}

// The installer puts the panel beside PostgreSQL, in the usual slice. Files only: a slow systemd may not
// hold up the answer about the databases. A partial count would understate its use.
fn panel_memory(host: &impl Host) -> Option<u64> {
    ["sokmo-web", "sokmo-worker", "sokmo-maintenance", "sokmo-background"]
        .into_iter()
        .try_fold(0_u64, |sum, name| {
            sum.checked_add(held_in(host, &format!("/system.slice/{name}.service"))?)
        })
}

/// What a program takes with a full cache and many connections.
fn most(cache: u64, kind: DatabaseKind, memory: u64) -> u64 {
    cache + database_beside_cache(kind, cache / MIB, memory) * MIB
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
    held_in(host, group)
}

fn held_in(host: &impl Host, group: &str) -> Option<u64> {
    let stat = host.config(&format!("/sys/fs/cgroup{group}/memory.stat")).ok()??;
    let part = |name: &str| {
        stat.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(' ')?.parse::<u64>().ok())
    };
    Some(part("anon")? + part("shmem")?)
}

#[cfg(test)]
mod tests;
