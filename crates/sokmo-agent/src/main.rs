mod certificates;
mod change;
mod changes;
mod cloudflare;
#[cfg(test)]
mod command_table;
mod copies;
mod database;
mod excess;
mod fastcgi;
mod follow;
mod horizon;
mod host;
mod jobs;
#[cfg(test)]
mod kept_answers;
mod listen;
mod logins;
mod logs;
mod look;
mod openings;
mod php;
mod proof;
mod protection;
mod redis;
mod registry;
mod release;
mod remote_db;
mod security;
mod system;
mod updates;
mod usage;
mod visitors;
mod worker;

use std::cell::Cell;

use anyhow::{Context, Result, bail, ensure};
use sokmo_engine::{
    Arrival, SiteFile, SiteFiles, SiteTarget, WebServer,
    agent::{BY_NUMBER, DatabaseIdentity, NUMBER_TAKEN, PROTOCOL, SiteDatabaseRequest, SiteKeys, SiteSpec},
    copies::{AgreedCopy, COPIES_NOT_SAID, DropDatabase, REMOVAL_LIMIT, RemovedDatabases},
    database::{DatabaseKind, account_sql, database_sql, ownership_sql, unused_role_sql},
    diagnosis::DatabasePlace,
    laravel_php,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{self, Read};
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use host::{Host, Lock, System, account, private_dir};
use jobs::build::USER as BUILD_USER;
use php::Php;
use registry::{Record, check_files, render, validate};

const SYSTEMCTL: &str = "/usr/bin/systemctl";
const JOURNALCTL: &str = "/usr/bin/journalctl";
const LIMIT: usize = 64 * 1024;
/// Root-owned authorized_keys files, one per user, outside every home.
const KEYS_DIR: &str = "/etc/ssh/sokmo/authorized_keys";

fn input(reader: impl Read, limit: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    reader.take(limit as u64 + 1).read_to_end(&mut data)?;
    ensure!(data.len() <= limit, "Request exceeds {} KiB", limit / 1024);
    Ok(data)
}

/// Prints what the panel asked for.
fn say(answer: &impl serde::Serialize) -> Result<()> {
    println!("{}", sokmo_engine::agent::answer(answer)?);
    Ok(())
}

/// The commands that a unit of a site or a build runs as its own user. They refuse to run as root. Whether it was one.
fn as_a_user() -> Result<bool> {
    let root = unsafe { libc::geteuid() } == 0;
    // Before a Redis starts. The files are of that user, so root must not follow them.
    if std::env::args().skip(1).eq(["redis", "mend"]) {
        ensure!(!root, "Only the unit of a Redis runs this");
        redis::mend(std::env::var_os("STATE_DIRECTORY").as_deref())?;
        return Ok(true);
    }
    // Inside a build. It has only the variables that the agent gave it.
    let frontend = std::env::args().skip(1).eq(["build", "fetch", "frontend"]);
    if frontend || std::env::args().skip(1).eq(["build", "fetch"]) {
        ensure!(!root, "Only a build runs this");
        std::process::exit(jobs::build::code::fetch(frontend)?);
    }
    if std::env::args().skip(1).eq(["build", "unpack"]) {
        ensure!(!root, "Only a build runs this");
        std::process::exit(jobs::build::installed::unpack());
    }
    Ok(false)
}

fn main() -> Result<()> {
    if as_a_user()? {
        return Ok(());
    }
    // This binary never starts a thread. Reset inherited state before spawning anything.
    unsafe {
        for (name, _) in std::env::vars_os() {
            std::env::remove_var(name);
        }
        std::env::set_var("PATH", "/usr/sbin:/usr/bin:/sbin:/bin");
        libc::umask(0o022);
        ensure!(libc::geteuid() == 0, "Must run as root");
    }
    std::env::set_current_dir("/")?;
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let (owner, args) = owner_in(&args)?;
    let limit = match args {
        ["job" | "build", "start"] => sokmo_engine::job::START_LIMIT,
        ["visitors", "apply"] => sokmo_engine::visitors::REQUEST_LIMIT,
        ["site", "remove", ..] | ["db", "remote"] => REMOVAL_LIMIT,
        _ => LIMIT,
    };
    let data = match args {
        // Its input stays open for as long as the panel is there.
        ["journal", _, _, _, "follow", ..] | ["log", _, _, "follow", ..] => Vec::new(),
        _ => input(io::stdin().lock(), limit)?,
    };
    // Bootstrap holds the main lock across apt. Its postinst takes only the configure lock.
    match args {
        ["version"] if data.is_empty() => {
            // Keep the protocol line last for older panels.
            let state = if system::configured(&System) {
                "configured"
            } else {
                "unconfigured"
            };
            if system::role(&System)?.needs("postgresql")
                && let Ok(pending) = system::pending(&System)
            {
                println!("postgres_restart_pending={pending}");
            }
            if let Ok(Some(pending)) = database::pending(&System) {
                println!("database_restart_pending={pending}");
            }
            for (kind, address) in database::unreachable(&System) {
                println!("database_unreachable={} {address}", kind.key());
            }
            if let Ok(enabled) = system::reboot_enabled(&System) {
                println!("reboot_window={enabled}");
            }
            if system::web_server(&System).is_ok_and(|server| cloudflare::current(&System, server).is_err()) {
                println!("cloudflare_list_lost=true");
            }
            let unfinished = system::package_unfinished(&System).map(|is| is.to_string());
            println!("package_unfinished={}", unfinished.as_deref().unwrap_or("unknown"));
            println!("tuning_errors={}", system::tuning_errors(&System).len());
            println!("sokmo-agent {} protocol {PROTOCOL} {state}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        ["tuning", "status"] if data.is_empty() => {
            for failure in system::tuning_errors(&System) {
                println!("{failure}");
            }
            return Ok(());
        }
        ["site", "diagnose", id, options @ ..] => {
            ensure!(data.is_empty(), "Unexpected input");
            let (since, trial) = match options {
                [] => (None, false),
                ["--since", time] => (Some(time.parse()?), false),
                ["--since", time, "--trial"] => (Some(time.parse()?), true),
                _ => bail!("Expected --since <unix seconds> [--trial]"),
            };
            let id = id.parse()?;
            let report = diagnose(&System, registry::inspect(&System, id)?.as_slice(), id, since, trial)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            return Ok(());
        }
        ["site", "look", id, path, since] => {
            ensure!(data.is_empty(), "Unexpected input");
            let id = id.parse()?;
            let look = look::look(
                &System,
                registry::inspect(&System, id)?.as_slice(),
                id,
                path,
                since.parse()?,
            )?;
            return say(&look);
        }
        ["site", "answer", id, path] => {
            ensure!(data.is_empty(), "Unexpected input");
            let id = id.parse()?;
            println!(
                "{}",
                look::health(&System, registry::inspect(&System, id)?.as_slice(), id, path)?
            );
            return Ok(());
        }
        ["db", report @ ("status" | "queue" | "failures"), id] => {
            let look = match *report {
                "failures" => {
                    database::sites::Look::Failures(serde_json::from_slice(&data).context("Invalid request")?)
                }
                _ if !data.is_empty() => bail!("Unexpected input"),
                "queue" => database::sites::Look::Queue,
                _ => database::sites::Look::Facts,
            };
            let id = id.parse()?;
            print!(
                "{}",
                site_report(&System, registry::inspect(&System, id)?.as_slice(), id, owner, look)?
            );
            return Ok(());
        }
        ["db", "remote"] if remote_db::only_reads(&data) => {
            System.check_directory("/var/lib/sokmo")?;
            ensure!(
                system::role(&System)? == sokmo_engine::provision::ProvisionRole::Database,
                "Not a database server"
            );
            return remote_db::execute(&System, &data);
        }
        // The mark in the database program says whose it is, on every kind of server.
        ["db", "copies"] => {
            System.check_directory("/var/lib/sokmo")?;
            return say(&copies::execute(&System, &data)?);
        }
        ["db", "sizes"] => {
            ensure!(data.is_empty(), "Unexpected input");
            System.check_directory("/var/lib/sokmo")?;
            System.check_directory(registry::DIR)?;
            registry::check_parents()?;
            print!("{}", database::sites::local_sizes(&System)?);
            return Ok(());
        }
        // These only count and answer. They have a lock of their own.
        ["protection", "sums", since] => {
            ensure!(data.is_empty(), "Unexpected input");
            System.check_directory("/var/lib/sokmo")?;
            return say(&protection::sums(&System, since.parse()?)?);
        }
        ["protection", "seen", id] => {
            ensure!(data.is_empty(), "Unexpected input");
            System.check_directory("/var/lib/sokmo")?;
            return say(&protection::seen(&System, id.parse()?)?);
        }
        ["security", "look", since, more @ ..] => {
            ensure!(data.is_empty(), "Unexpected input");
            let certificates = match more {
                [] => false,
                ["certificates"] => true,
                _ => bail!("Unknown operation"),
            };
            let facts = security::look(&System, since.parse()?, certificates)?;
            return say(&facts);
        }
        ["certificates", rest @ ..] => return certificates::execute(&System, rest, &data),
        // Jobs have their own lock: a deploy or a removal must not wait for one.
        ["job", rest @ ..] => return jobs::execute(rest, &data),
        ["build", rest @ ..] => return jobs::execute_build(rest, &data),
        // The apt hook of agents before 0.13.0 calls it by this name.
        ["php", "refresh"] => return updates::execute(&["refresh"], &data),
        ["php", rest @ ..] => return php::execute(rest, &data),
        ["updates", rest @ ..] => return updates::execute(rest, &data),
        // No site has a part in these, so a deploy must not wait for them.
        ["log", rest @ ..] => return logs::execute(&System, rest, &data),
        ["database", rest @ ..] => return database::execute(rest, &data),
        ["redis", rest @ ..] => return redis::execute(&System, rest, &data, owner),
        // A worker also ends while another command holds the locks.
        ["worker", rest @ ..] if data.is_empty() => return worker::execute(&System, rest),
        ["configure"] if data.is_empty() => return system::configure(),
        ["update"] if data.is_empty() => return system::update(),
        _ => {}
    }
    let (own, locks) = command_locks(&System, args, &data)?;
    if data.is_empty() {
        match args {
            ["reboot-window", "on"] => return system::reboot_window(&System, true),
            ["reboot-window", "off"] => return system::reboot_window(&System, false),
            ["postgres", "restart"] => return system::restart(&System),
            ["site", "removal", id] => return say(&registry::removal(&System, id.parse()?, owner)?),
            _ => {}
        }
    }
    private_dir("/var/lib/sokmo")?;
    if args == ["retirement"] && data.is_empty() {
        let retiring = host::read("/var/lib/sokmo/retiring")?;
        let keys = host::read("/root/.ssh/authorized_keys")?.context("Missing root authorized_keys")?;
        println!("{}", retirement(retiring.as_deref(), &keys));
        return Ok(());
    }
    let role = system::role(&System)?;
    if role == sokmo_engine::provision::ProvisionRole::Database {
        if args == ["db", "expire"] && data.is_empty() {
            return openings::expire(&System, updates::now()?);
        }
        ensure!(args == ["db", "remote"], "Database server operation required");
        return remote_db::execute(&System, &data);
    }
    private_dir(registry::DIR)?;
    registry::check_parents()?;
    registry::tidy(registry::DIR.as_ref())?;
    if args == ["site", "apply"] {
        let spec: SiteSpec = serde_json::from_slice(&data)?;
        let records = registry::for_apply(&System, &spec)?;
        return apply(&System, spec, &records);
    }
    if args == ["visitors", "apply"] {
        let visitors = serde_json::from_slice(&data)?;
        let records = visitors::shown(&System, &visitors)?;
        return visitors::apply(&System, &visitors, &records, registry::panel_port()?);
    }
    if args == ["cloudflare", "apply"] {
        let records = registry::load()?;
        cloudflare::apply(&System, &serde_json::from_slice(&data)?)?;
        // Its addresses never count for a limit.
        return protection::refresh(&System, &records);
    }
    if let ["protection", "apply", id] = args {
        let (id, next) = (id.parse()?, serde_json::from_slice(&data)?);
        let records = registry::for_command(&System, args, id)?;
        same_owner(&System, &records, id, owner)?;
        return protection::apply(&System, id, &next, &records, registry::panel_port()?);
    }
    let id: u64 = match args {
        ["unit", id, _, _]
        | ["journal", id, _, _]
        | ["journal", id, _, _, "json" | "follow"]
        | ["journal", id, _, _, "json" | "follow", _]
        | ["site", "remove", id]
        | ["site", "remove", id, "--drop-database"]
        | ["site", "owner" | "keys", id]
        | ["site", "release" | "try", id, _, _]
        | ["site", "command", id, _]
        | ["site", "pg-ca" | "database-ca", id]
        | ["db", "create", id]
        | ["db", "login", id, "add" | "remove"] => id.parse()?,
        _ => bail!("Unknown operation"),
    };
    let records = registry::for_command(&System, args, id)?;
    same_owner(&System, &records, id, owner)?;
    if args.starts_with(&["site", "owner"]) {
        ensure!(owner.is_some() && data.is_empty(), "Name the owner");
        return Ok(());
    }
    if args.starts_with(&["site", "remove"]) {
        let drop = goes_too(args.len() == 4, &data)?;
        let databases = remove_site(&System, &records, id, drop.as_deref())?;
        if !databases.is_empty() {
            say(&RemovedDatabases { databases })?;
        }
        return Ok(());
    }
    if matches!(args, ["site", "release" | "try" | "command", ..] | ["unit", ..])
        && !matches!(args, ["unit", _, "is-active", _])
        && let Some(record) = records.iter().find(|r| r.site.id == id)
    {
        change::settle(&System, record)?;
        if loads_php(args) {
            protection::files::check(&System, record);
        }
    }
    let (record, site, files, _) = registered(&System, &records, id)?;
    if let ["site", "release", _, folder, ..] | ["site", "command", _, folder] = args {
        let task = args.get(4).copied();
        ensure!(data.is_empty() || task.is_none(), "Unexpected input");
        let command = match task {
            Some(task) => release::prepare(&System, &site, &files, folder, task)?,
            None => Some(release::own_command(&System, &site, &files, folder, &data)?),
        };
        let Some(command) = command else {
            println!("The site has no release yet.");
            return Ok(());
        };
        let deploy = *folder != sokmo_engine::agent::CURRENT;
        if deploy {
            let limit = task.map_or(release::OWN_LIMIT, release::limit);
            change::deploy_goes_on(&System, id, limit + change::BETWEEN_COMMANDS)?;
        }
        // Migrations can take minutes, and nothing must wait for them.
        drop((own, locks));
        let code = System.stream("/usr/bin/systemd-run", &command, &data)?;
        if deploy {
            let silent = if code == 0 {
                change::BETWEEN_COMMANDS
            } else {
                change::LAST_COMMAND
            };
            // What the task said matters more.
            let _ = change::deploy_goes_on(&System, id, silent);
        }
        // No message of its own: the last line is the app's, which says what went wrong.
        std::process::exit(code);
    }
    if let ["site", "try", _, folder, path] = args {
        ensure!(data.is_empty(), "Unexpected input");
        change::deploy_goes_on(&System, id, change::trial::LONGEST + change::BETWEEN_COMMANDS)?;
        // The lock of this site stays, and the others go on.
        drop(locks);
        let pace = change::trial::Pace::default();
        let trial = change::trial::try_release(&System, record, &site, &files, folder, &[path], &pace)
            .and_then(|trial| change::handover::before_switch(&System, record, &site, (folder, path), trial));
        let silent = match &trial {
            Ok(trial) if trial.failed().is_none() => change::BETWEEN_COMMANDS,
            _ => change::LAST_COMMAND,
        };
        let _ = change::deploy_goes_on(&System, id, silent);
        return say(&trial?);
    }
    if let ["site", operation @ ("pg-ca" | "database-ca"), _] = args {
        ensure!(
            sokmo_engine::agent::valid_postgres_ca(std::str::from_utf8(&data)?),
            "Invalid database CA"
        );
        let kind = if *operation == "pg-ca" {
            DatabaseKind::Postgresql
        } else {
            DatabaseKind::Mysql
        };
        System.run(
            "/usr/sbin/runuser",
            &[
                "-u",
                &site.user,
                "--",
                "/usr/bin/dash",
                "-c",
                sokmo_engine::agent::INSTALL_DATABASE_CA,
                "pg-ca",
                &site.base_dir,
                sokmo_engine::agent::database_ca_file(kind),
            ],
            &data,
            &[0],
        )?;
        return Ok(());
    }
    if args[0] == "db" {
        return match args {
            ["db", "login", _, verb] => {
                logins::execute(&System, &record.site.database_identity(), &records, verb, &data)
            }
            _ => create_database(&System, record, &data),
        };
    }
    if args == ["site", "keys", args[2]] {
        return site_keys(&System, &records, &site, record.uid, serde_json::from_slice(&data)?);
    }
    ensure!(data.is_empty(), "Unexpected input");
    match args {
        ["journal", _, kind, lines, "follow", cursor @ ..] => {
            let lines = lines.parse()?;
            // Under the locks: a removal takes the time of the site away.
            let source = journal_source(&site, record.uid, kind, registry::began(&System, id)?)?;
            // It goes on for as long as someone watches, and nothing may wait for that.
            drop(locks);
            let cursor = cursor.first().copied();
            follow::follow(&System, &mut io::stdout(), &source, lines, cursor)
        }
        ["unit", _, verb, kind] => unit_command(&System, record, &site, verb, kind, locks),
        ["journal", _, kind, lines, options @ ..] => {
            let source = journal_source(&site, record.uid, kind, registry::began(&System, id)?)?;
            journal(&System, &source, lines.parse()?, options)
        }
        _ => bail!("Unknown operation"),
    }
}

/// Whose site the panel means, and the command. Only [`BY_NUMBER`] commands can say it: any other one would not
/// look at it.
fn owner_in<'a, 'b>(args: &'a [&'b str]) -> Result<(Option<&'b str>, &'a [&'b str])> {
    let ["--owner", owner, args @ ..] = args else {
        return Ok((None, args));
    };
    ensure!(sokmo_engine::database::valid_owner(owner), "Invalid owner");
    let named = |name: &&str| {
        let mut words = args.iter();
        name.split(' ').all(|word| words.next() == Some(&word)) && words.next().is_some()
    };
    ensure!(BY_NUMBER.iter().any(named), "Unknown operation");
    Ok((Some(owner), args))
}

/// A panel that went back to an older database can give a new site the number of one that is still here.
fn same_owner(host: &impl Host, records: &[Record], id: u64, owner: Option<&str>) -> Result<()> {
    let Some(owner) = owner else { return Ok(()) };
    let record = records.iter().find(|r| r.site.id == id).map(|r| r.site.owner.clone());
    let known = match record {
        Some(known) => Some(known),
        None => host
            .config(&registry::creating(id))?
            .map(|text| serde_json::from_str::<SiteSpec>(&text).map(|spec| spec.owner))
            .transpose()?,
    };
    ensure!(known.is_none_or(|known| known == owner), NUMBER_TAKEN);
    Ok(())
}

/// What is in the database of a site on this server.
fn site_report(
    host: &impl Host,
    records: &[Record],
    id: u64,
    owner: Option<&str>,
    look: database::sites::Look,
) -> Result<String> {
    // The older commands come without it.
    ensure!(
        owner.is_some() || !matches!(look, database::sites::Look::Failures(_)),
        "Name the owner"
    );
    same_owner(host, records, id, owner)?;
    let record = records.iter().find(|r| r.site.id == id).context("Unregistered site")?;
    let site = record.site.database_identity();
    // PostgreSQL answers the site's own user, without the agent.
    ensure!(site.kind != DatabaseKind::Postgresql, "Unknown database");
    database::sites::report(host, &site, look)
}

/// The lock of the command's own site, when it works with the units of one, and the locks for sites.
fn command_locks(host: &impl Host, args: &[&str], data: &[u8]) -> Result<(Option<Lock>, (Lock, Lock))> {
    let id = match args {
        ["site", "apply"] => Some(serde_json::from_slice::<SiteSpec>(data)?.id),
        // It only asks.
        ["unit", _, "is-active", _] => None,
        ["unit", id, _, _]
        | ["site", "remove", id, ..]
        | ["site", "release" | "try", id, _, _]
        | ["site", "command", id, _] => Some(id.parse()?),
        _ => None,
    };
    let own = id.map(|id| host::own_lock(host, id)).transpose()?;
    Ok((own, host::site_locks(host)?))
}

/// Whether every unit of the app has loaded the files of the site after this command, or is stopped. PHP only
/// reloads for a new environment.
fn replaces_app(site: &SiteTarget, verb: &str, kind: &str) -> bool {
    match (verb, kind) {
        ("restart" | "stop", "all") => true,
        ("restart", "environment") => site.php.is_none(),
        _ => false,
    }
}

/// The caller keeps the lock of this site, when it changes something.
fn unit_command(
    host: &impl Host,
    record: &Record,
    site: &SiteTarget,
    verb: &str,
    kind: &str,
    locks: (Lock, Lock),
) -> Result<()> {
    // systemd waits up to 150 seconds for a worker to finish its job, and other sites must not.
    drop(locks);
    let owed = verb != "is-active" && record.owes_restart(host)?;
    let run = || {
        if owed && replaces_app(site, verb, kind) {
            return system::restart::end(host, site, || unit(host, site, verb, kind));
        }
        // A deploy can be what repairs an app that does not start. The note stays for the next try.
        if owed && let Err(error) = system::restart::finish(host, site) {
            eprintln!("The app of {} did not restart: {error:#}", site.slug());
        }
        unit(host, site, verb, kind)
    };
    if site.php.is_none() || verb == "is-active" {
        return run();
    }
    change::with_unit(host, site.id, verb, kind, run)
}

/// Whether PHP starts or reloads now, or at the end of what begins here.
fn loads_php(args: &[&str]) -> bool {
    matches!(
        args,
        ["site", "release" | "try" | "command", ..]
            | [
                "unit",
                _,
                "start" | "restart" | "reload" | "refresh",
                "web" | "all" | "environment"
            ]
    )
}

fn registered<'a>(
    host: &impl Host,
    records: &'a [Record],
    id: u64,
) -> Result<(&'a Record, SiteTarget, SiteFiles, Option<String>)> {
    ensure!(!host.exists(&registry::removing(id))?, "Site removal in progress");
    let record = records.iter().find(|r| r.site.id == id).context("Unregistered site")?;
    let site = validate(&record.site, records, registry::panel_port()?)?;
    account(host, &site.user, Some(record.uid), None, false)?;
    let files = render(host, &site)?;
    let next = change::pending(host, record)?;
    let access = match &next {
        Some(next) => registry::Access::Update(record, next),
        // The site can have some files of before and some new ones.
        None if !record.coming.is_empty() => registry::Access::Update(record, &files),
        None => registry::Access::Registered(record),
    };
    let legacy = check_files(host, &site, &files, access)?;
    Ok((record, site, files, legacy))
}

/// With `trial`, of the release that was tried beside the live one.
fn diagnose(
    host: &impl Host,
    records: &[Record],
    id: u64,
    since: Option<u64>,
    trial: bool,
) -> Result<sokmo_engine::Diagnosis> {
    let (record, site, _, _) = registered(host, records, id)?;
    let place = match record.site.database_kind {
        DatabaseKind::Mysql => DatabasePlace::Mysql,
        DatabaseKind::Mariadb => DatabasePlace::Mariadb,
        // The agent has no record of a database on another server. The app's own address says it.
        DatabaseKind::Postgresql => match look::database_address(host, &site) {
            Ok(Some(address)) if address.kind() == DatabaseKind::Mysql => DatabasePlace::MysqlElsewhere,
            Ok(Some(address)) if address.kind() == DatabaseKind::Mariadb => DatabasePlace::MariadbElsewhere,
            _ if !system::role(host)?.needs("postgresql") => DatabasePlace::Elsewhere,
            Ok(Some(address)) if address.is_local() => DatabasePlace::Postgresql,
            Ok(_) => DatabasePlace::Elsewhere,
            Err(_) => DatabasePlace::Postgresql,
        },
    };
    let since = since.max(registry::began(host, id)?);
    let script = sokmo_engine::diagnosis::script(&site, place, Some(record.uid), since, trial);
    let output = host.exec("/usr/bin/dash", &["-c", &script])?;
    sokmo_engine::Diagnosis::from_report(&output).context("Incomplete diagnosis")
}

// Root records the public key blob immediately before replacing authorized_keys.
fn retirement(retiring: Option<&str>, keys: &str) -> String {
    if let Some(blob) = retiring.map(str::trim).filter(|blob| !blob.is_empty())
        && !keys.split_whitespace().any(|word| word == blob)
    {
        return format!("retired {blob}");
    }
    "pending".into()
}

fn create_database(host: &impl Host, record: &Record, data: &[u8]) -> Result<()> {
    let request: SiteDatabaseRequest =
        serde_json::from_slice(data).map_err(|_| anyhow::anyhow!("Invalid database request"))?;
    let mut site = record.site.database_identity();
    let first = site.kind == DatabaseKind::Postgresql && request.kind != site.kind;
    ensure!(
        first || request.kind == site.kind,
        "The site has its database in {}",
        site.kind.name()
    );
    let postgresql = system::role(host)?.needs("postgresql");
    if request.kind == DatabaseKind::Postgresql {
        ensure!(postgresql, "No local PostgreSQL");
        let sql = database_sql(&site.name, &request.password, &site.owner).map_err(anyhow::Error::msg)?;
        return postgres(host, &sql);
    }
    site.kind = request.kind;
    if first {
        database::sites::available(host, &site)?;
        if postgresql {
            // With data there already, the site cannot begin again in another program.
            postgres(host, &unused_role_sql(&site.name).map_err(anyhow::Error::msg)?)?;
        }
        // First the record, so that a removal knows about a database that was made halfway.
        let mut record = record.clone();
        record.site.database_kind = request.kind;
        record.save(host)?;
    }
    database::sites::create(host, &site, &request.password, Ipv4Addr::LOCALHOST.into(), false)
}

fn postgres(host: &impl Host, sql: &str) -> Result<()> {
    host.run(
        "/usr/sbin/runuser",
        &[
            "-u",
            "postgres",
            "--",
            "/usr/bin/psql",
            "-X",
            "-q",
            "-v",
            "ON_ERROR_STOP=1",
            "-d",
            &remote_db::safely("postgres"),
        ],
        sql.as_bytes(),
        &[0],
    )?;
    Ok(())
}

fn apply(host: &impl Host, mut spec: SiteSpec, records: &[Record]) -> Result<()> {
    same_owner(host, records, spec.id, Some(&spec.owner))?;
    if let Some(old) = records.iter().find(|r| r.site.id == spec.id) {
        // Only a job changes them, which tries the new ones first.
        spec.php_settings = old.site.php_settings;
        spec.php_extensions = old.site.php_extensions;
        spec.php_extensions_until = old.site.php_extensions_until;
        spec.php_extensions_held = old.site.php_extensions_held;
        // `db create` writes it.
        spec.database_kind = old.site.database_kind;
        // An older panel says nothing about it.
        spec.arrival = spec.arrival.or_else(|| old.site.arrival.clone());
    } else {
        ensure!(
            spec.database_kind == DatabaseKind::default(),
            "The database comes after the site is there"
        );
        ensure!(
            spec.php_extensions.is_empty()
                && spec.php_extensions_until.is_none()
                && spec.php_extensions_held.is_empty(),
            "PHP extensions come with a job, after the site is there"
        );
    }
    spec.arrival = spec.arrival.filter(|arrival| !arrival.is_direct());
    let _php = match spec.php {
        Some(version) => Some(Php::new(host, Duration::ZERO).reserve(version)?),
        None => None,
    };
    let saved = records.iter().find(|r| r.site.id == spec.id).cloned();
    let renamed = rename_database(host, &spec, records)?;
    let records = renamed.as_deref().unwrap_or(records);
    let site = validate(&spec, records, registry::panel_port()?)?;
    let web_server = system::web_server(host)?;
    ensure!(spec.web_server == web_server, "This server runs {}", web_server.name());
    ensure!(!host.exists(&registry::removing(spec.id))?, "Site removal in progress");
    for other in records.iter().filter(|r| r.user == site.user) {
        ensure!(
            !host.exists(&registry::removing(other.site.id))?,
            "Finish removing site {} first",
            other.site.id
        );
    }
    let old = records.iter().find(|r| r.site.id == spec.id);
    if let Some(record) = old {
        change::settle(host, record)?;
    }
    let import = old.is_none() && registry::import_allowed(&spec)?;
    protection::check(host, &site)?;
    let files = registry::render_to_write(host, &site, old)?;
    let previous = old.map(|r| r.site.target()).transpose()?;
    let before = previous.as_ref().unwrap_or(&site);
    let access = if import {
        registry::Access::Import
    } else if let Some(record) = old {
        registry::Access::Update(record, &files)
    } else {
        registry::Access::Create
    };
    let legacy = check_files(host, before, &render(host, before)?, access)?;
    if site.arrival == Arrival::Cloudflare {
        cloudflare::ready(host, web_server)?;
    }
    let mut record = register(host, spec, records, import)?;
    system::peer(host, records.iter().filter(|r| r.site.id != site.id).chain([&record]))?;
    if site.php.is_some() {
        close_folders(host, web_server, &site)?;
        change::offer_job_memory(host, &files)?;
    }
    let front = &files.site;
    // As it is on disk, without a new name for the database: a record that differs is saved.
    let before = saved.unwrap_or_else(|| record.clone());
    let visible = system::stale(host, &before, front)?;
    let pool_changed = system::pool_stale(host, &before, &files)?;
    let restart = registry::restart_path(site.id);
    let owed = before.owes_restart(host)?;
    let (units, reloaded, pool_reloaded) = (Cell::new(false), Cell::new(false), Cell::new(false));
    let install = |_| {
        // First, so that a configuration the web server refuses changes nothing else.
        if visible {
            check_web_server(host, web_server)?;
        }
        host.exec(SYSTEMCTL, &["daemon-reload"])?;
        units.set(true);
        enable_site(host, &site, &files)?;
        // Last, right before the restart: an app answers only the domain in the `.env` it started
        // with, so until then it refuses visitors of a new main domain.
        if visible {
            host.exec(SYSTEMCTL, &["reload", web_server.unit()])?;
            reloaded.set(true);
        }
        // The restart would do it too, but before that the record already says that all is loaded.
        if pool_changed {
            change::reload(host, &site)?;
            pool_reloaded.set(true);
        }
        host.save(&restart, before.site.owner.as_bytes())
    };
    let undo = || {
        let units = if units.get() {
            host.exec(SYSTEMCTL, &["daemon-reload"]).map(drop)
        } else {
            Ok(())
        };
        let pool = if pool_reloaded.get() {
            change::reload(host, &site)
        } else {
            Ok(())
        };
        let front = if reloaded.get() {
            reload_web_server(host, web_server)
        } else {
            Ok(())
        };
        // A failed second change must leave the first restart for the next command.
        if !owed && host.exists(&restart)? {
            host.install(&restart, None)?;
        }
        units.and(pool).and(front)
    };
    excess::end_before(host, &site, || {
        system::install_site(host, &before, &mut record, &files, legacy.as_deref(), install, undo)
    })?;
    if old.is_some() {
        visitors::follow(host, record.site.id);
    }
    if old.is_none() && site.php.is_some() {
        share_memory(host, Some(site.id));
    }
    system::restart::end(host, &site, || {
        systemctl(host, &["try-restart"], &site.app_units())?;
        system::restart::start_if_deployed(host, &site)
    })
}

/// The records with the new name, when a site that has no database here yet asks for another one: a
/// database server said that the first is in use. Its account and files stay as they are.
const NAME_OF_BUILDS: &str = "The name sokmo-build is for builds. Choose another one for this site.";

fn rename_database(host: &impl Host, spec: &SiteSpec, records: &[Record]) -> Result<Option<Vec<Record>>> {
    let Some(old) = records.iter().find(|r| r.site.id == spec.id) else {
        return Ok(None);
    };
    let name = old.site.database_name();
    if name == spec.database_name() {
        return Ok(None);
    }
    ensure!(spec.database_name() != BUILD_USER, NAME_OF_BUILDS);
    ensure!(
        old.site.database_kind == DatabaseKind::default(),
        "The site has its database already"
    );
    if system::role(host)?.needs("postgresql") {
        postgres(host, &unused_role_sql(&name).map_err(anyhow::Error::msg)?)
            .context("The site has its database already")?;
    }
    let mut records = records.to_vec();
    for record in records.iter_mut().filter(|r| r.site.id == spec.id) {
        record.site.database = spec.database.clone();
    }
    Ok(Some(records))
}

/// The web server may read only what visitors may see. Only the site's user may touch paths below its
/// home.
fn close_folders(host: &impl Host, web_server: WebServer, site: &SiteTarget) -> Result<()> {
    let script = sokmo_engine::render_template(
        "folders.sh",
        include_str!("folders.sh"),
        &[
            ("web_server", web_server.name()),
            ("web_server_user", web_server.user()),
        ],
    )?;
    let home = format!("/home/{}", site.user);
    let mut args = vec![
        "-u",
        &site.user,
        "--",
        "/usr/bin/dash",
        "-c",
        &script,
        "folders",
        &home,
        &site.base_dir,
        laravel_php::UPLOADS,
    ];
    args.extend(laravel_php::FOLDERS);
    host.run("/usr/sbin/runuser", &args, &[], &[0])
        .context("Could not set up the site's folders")?;
    Ok(())
}

fn register(host: &impl Host, spec: SiteSpec, records: &[Record], import: bool) -> Result<Record> {
    let site = validate(&spec, records, None)?;
    let user = site.user.as_str();
    let old = records.iter().find(|r| r.site.id == spec.id);
    if old.is_none() && !import && (user == BUILD_USER || site.database == BUILD_USER) {
        ensure!(has_account(host, user, &spec.owner)?, NAME_OF_BUILDS);
    }
    if system::role(host)?.needs("postgresql") {
        let mut sql = String::new();
        if old.is_none() && !import {
            sql = unused_role_sql(&site.database).map_err(anyhow::Error::msg)?;
        }
        sql.push_str(&account_sql(&site, &spec.owner, spec.share_with.is_some()).map_err(anyhow::Error::msg)?);
        if let Err(error) = postgres(host, &sql) {
            // The panel would choose another name, and this site cannot change its user any more.
            let is_user = error.to_string().ends_with(&format!("It is named {user}."));
            ensure!(
                !is_user || (old.is_none() && !has_account(host, user, &spec.owner)?),
                "PostgreSQL has a role {user} that is not of this site. Rename that role, then retry the setup."
            );
            return Err(error);
        }
    }

    if site.database != user {
        ensure!(
            host.run("/usr/bin/getent", &["passwd", &site.database], &[], &[0, 2])?
                .is_empty(),
            "Database role {} matches another Unix account",
            site.database
        );
        ensure!(
            host.run("/usr/bin/getent", &["group", &site.database], &[], &[0, 2])?
                .is_empty(),
            "Database role {} matches an existing Unix group",
            site.database
        );
    }
    let expected = if old.is_none()
        && let Some(owner) = &spec.share_with
    {
        let source = records
            .iter()
            .find(|r| r.site.owner == *owner)
            .context("Missing shared site")?;
        registered(host, records, source.site.id)?;
        if records.iter().filter(|r| r.user == user).count() == 1 {
            preserve_grants(host, source)?;
        }
        Some(source.uid)
    } else if import {
        let marker = host
            .config(&registry::account_marker(user))?
            .with_context(|| format!("Unmanaged user {user}"))?;
        let uid = marker
            .trim_end()
            .strip_prefix(&format!("{}:", spec.owner))
            .and_then(|uid| uid.parse().ok())
            .with_context(|| format!("Unmanaged user {user}"))?;
        Some(uid)
    } else {
        old.map(|r| r.uid)
    };
    let pending = expected.is_none().then_some(&spec);
    let can_join = spec.share_with.is_none() && !records.iter().any(|r| r.user == user && r.site.id != site.id);
    let (uid, _) = account(host, user, expected, pending, can_join)?;
    let record = Record {
        site: spec,
        user: user.into(),
        uid,
        installed: Default::default(),
        coming: Default::default(),
    };
    system::guard(host, records.iter().filter(|r| r.site.id != site.id).chain([&record]))?;
    if old.is_none() {
        // First, so that no site stands here without its time. An imported one was here before.
        if !import {
            host.save(
                &registry::began_path(record.site.id),
                updates::now()?.to_string().as_bytes(),
            )?;
        }
        if site.php.is_some() {
            change::will_share(host)?;
        }
        record.save(host)?;
    }
    host.install(&format!("{}/{user}.pending", registry::DIR), None)?;
    host.install(&registry::creating(record.site.id), None)?;
    // A bootstrap interrupted after usermod must already recognize every group member.
    host::grant_access(host, user)?;
    Ok(record)
}

/// A setup that was cut off made the account before the record of the site.
fn has_account(host: &impl Host, user: &str, owner: &str) -> Result<bool> {
    Ok(
        host.config(&format!("{}/{user}.pending", registry::DIR))?.as_deref() == Some(owner)
            && !host.run("/usr/bin/getent", &["passwd", user], &[], &[0, 2])?.is_empty(),
    )
}

fn enable_site(host: &impl Host, site: &SiteTarget, files: &SiteFiles) -> Result<()> {
    if site.workers.horizon {
        excess::stop(host, site)?;
    }
    let units = site.socket_unit().into_iter().chain(site.app_units());
    let mut disabled = Vec::new();
    for name in units {
        if !system::enabled(host, &name)? {
            disabled.push(name);
        }
    }
    if !disabled.is_empty() {
        systemctl(host, &["enable"], &disabled)?;
    }
    if files.hold.is_some() {
        system::turn_on(host, &site.hold_socket())?;
    }
    system::turn_on(host, &site.scheduler_timer())
}

fn grants_path(id: u64) -> String {
    format!("{}/{id}.grants", registry::DIR)
}

fn grants(host: &impl Host, id: u64) -> Result<Option<SiteKeys>> {
    host.config(&grants_path(id))?
        .map(|data| {
            let list: SiteKeys = serde_json::from_str(&data)?;
            list.validate()?;
            Ok(list)
        })
        .transpose()
}

const LEGACY_OPTIONS: &str = "restrict,pty ";
const SITE_OPTIONS: &str = "restrict,pty,port-forwarding,permitopen=\"127.0.0.1:5432\" ";

fn check_forwarding(host: &impl Host, user: &str, destinations: &str) -> Result<()> {
    let effective = host.exec(
        "/usr/sbin/sshd",
        &["-T", "-C", &format!("user={user},host=localhost,addr=127.0.0.1")],
    )?;
    let has = |key: &str, value: &str| system::ssh_setting(&effective, key) == Some(value);
    ensure!(
        has("authorizedkeysfile", "/etc/ssh/sokmo/authorized_keys/%u"),
        "sshd does not read {user}'s keys from {KEYS_DIR}. Run `sokmo-agent configure` first."
    );
    ensure!(
        has("allowtcpforwarding", "local")
            && has("allowstreamlocalforwarding", "no")
            && has("permitlisten", "none")
            && has("permitopen", destinations),
        "Another SSH rule overrides database forwarding for {user}"
    );
    Ok(())
}

// sshd uses the first matching PermitOpen. Override the 90-sokmo.conf loopback
// default only for this account, and only while there are keys to use it.
fn configure_forwarding(host: &impl Host, user: &str, keys: &[DeveloperKey]) -> Result<()> {
    let path = format!("/etc/ssh/sshd_config.d/89-sokmo-{user}.conf");
    let endpoints: BTreeSet<_> = keys.iter().flat_map(|key| &key.endpoints).collect();
    let destinations = if endpoints.is_empty() {
        "none".to_owned()
    } else {
        endpoints.iter().map(ToString::to_string).collect::<Vec<_>>().join(" ")
    };
    let rule = (!keys.is_empty() && destinations != "127.0.0.1:5432")
        .then(|| format!("Match User {user}\n    PermitOpen {destinations}\nMatch all\n"));
    let check = || {
        if !keys.is_empty() {
            check_forwarding(host, user, &destinations)?;
        }
        Ok(())
    };
    if host.config(&path)? == rule {
        return check();
    }
    system::change(host, [(path.as_str(), rule.as_deref())], || {
        host.exec("/usr/sbin/sshd", &["-t"])?;
        check()?;
        host.exec(SYSTEMCTL, &["reload", "ssh.service"])?;
        Ok(())
    })
}

fn upgrade_site_keys(host: &impl Host, record: &Record, records: &[Record]) -> Result<()> {
    let site = record.site.target()?;
    if let Some(list) = grants(host, site.id)? {
        return site_keys(host, records, &site, record.uid, list);
    }
    // Only an unshared account can still have a pre-0.7 key file.
    if records
        .iter()
        .any(|other| other.user == site.user && other.site.id != site.id)
        || host.config(&format!("{KEYS_DIR}/{}", site.user))?.is_none()
    {
        return Ok(());
    }
    preserve_grants(host, record)?;
    let list = grants(host, site.id)?.context("Missing legacy grants")?;
    site_keys(host, records, &site, record.uid, list)
}

fn site_key(line: &str) -> Option<&str> {
    line.strip_prefix(LEGACY_OPTIONS)
        .or_else(|| line.strip_prefix(SITE_OPTIONS))
}

// Before the first share a pre-0.7 authorized_keys file belongs solely to the original site.
fn preserve_grants(host: &impl Host, source: &Record) -> Result<()> {
    let id = source.site.id;
    if grants(host, id)?.is_some() {
        return Ok(());
    }
    let text = host.config(&format!("{KEYS_DIR}/{}", source.user))?.unwrap_or_default();
    let keys = text
        .lines()
        .map(|line| {
            site_key(line)
                .map(str::to_owned)
                .context("Unexpected authorized_keys entry")
        })
        .collect::<Result<_>>()?;
    let list = SiteKeys {
        database_address: Some(Ipv4Addr::LOCALHOST.into()),
        database_kind: DatabaseKind::Postgresql,
        version: legacy_version(host, id)?,
        keys,
    };
    list.validate()?;
    host.save(&grants_path(id), &serde_json::to_vec(&list)?)
}

fn legacy_version(host: &impl Host, id: u64) -> Result<u64> {
    Ok(host
        .config(&registry::keys_version_path(id))?
        .map(|text| text.trim().parse())
        .transpose()?
        .unwrap_or(0))
}

fn site_keys(host: &impl Host, records: &[Record], site: &SiteTarget, uid: u32, request: SiteKeys) -> Result<()> {
    let id = site.id;
    request.validate()?;
    let applied = match grants(host, id)? {
        Some(list) => list.version,
        None => legacy_version(host, id)?,
    };
    if request.version < applied {
        return Ok(());
    }
    let keys = union(host, records, site, Some(&request))?;
    install_keys(host, site, uid, &keys, Some(&request))
}

fn blob(line: &str) -> Option<&str> {
    line.split_ascii_whitespace().nth(1)
}

struct DeveloperKey {
    line: String,
    endpoints: BTreeSet<SocketAddr>,
}

impl DeveloperKey {
    fn authorized_line(&self) -> String {
        let mut options = String::from("restrict,pty");
        if !self.endpoints.is_empty() {
            options.push_str(",port-forwarding");
            for endpoint in &self.endpoints {
                options.push_str(&format!(r#",permitopen="{endpoint}""#));
            }
        }
        format!("{options} {}\n", self.line)
    }
}

// sshd uses the first line for a key. Merge destinations only for the very
// same public key, never across unrelated grants on a shared Unix account.
fn union(
    host: &impl Host,
    records: &[Record],
    site: &SiteTarget,
    request: Option<&SiteKeys>,
) -> Result<Vec<DeveloperKey>> {
    let mut sites = BTreeMap::new();
    if let Some(list) = request {
        sites.insert(site.id, list.clone());
    }
    for other in records.iter().filter(|r| r.site.id != site.id && r.user == site.user) {
        if !host.exists(&registry::removing(other.site.id))?
            && let Some(list) = grants(host, other.site.id)?
        {
            sites.insert(other.site.id, list);
        }
    }
    let mut keys = Vec::new();
    let mut indices = HashMap::new();
    for list in sites.values() {
        for line in &list.keys {
            let identity = blob(line).context("Missing public key")?;
            let index = *indices.entry(identity).or_insert_with(|| {
                keys.push(DeveloperKey {
                    line: line.clone(),
                    endpoints: BTreeSet::new(),
                });
                keys.len() - 1
            });
            if let Some(ip) = list.database_address {
                keys[index]
                    .endpoints
                    .insert(SocketAddr::new(ip, list.database_kind.port()));
            }
        }
    }
    Ok(keys)
}

fn access_revoked(before: &str, after: &str) -> bool {
    let allowed: HashMap<_, _> = after
        .lines()
        .filter_map(|line| {
            let (options, key) = line.split_once(' ')?;
            Some((blob(key)?, options))
        })
        .collect();
    before.lines().any(|line| {
        let Some((options, key)) = line.split_once(' ') else {
            return true;
        };
        let Some(kept) = blob(key).and_then(|id| allowed.get(id)) else {
            return true;
        };
        options
            .split(',')
            .any(|option| !kept.split(',').any(|part| part == option))
    })
}

/// Root-owned, so the site cannot add keys for itself: sshd reads site users' keys only from here
/// (`Match Group sokmo-sites`, written by `configure`). A site with keys gets a login shell; one
/// without goes back to nologin. Taking a key away also ends every open login session of the
/// user and clears its crontab, so a revoked developer leaves nothing running.
fn install_keys(
    host: &impl Host,
    site: &SiteTarget,
    uid: u32,
    keys: &[DeveloperKey],
    request: Option<&SiteKeys>,
) -> Result<()> {
    let path = format!("{KEYS_DIR}/{}", site.user);
    let before = host.config(&path)?;
    let lines: String = keys.iter().map(DeveloperKey::authorized_line).collect();
    let revoked = access_revoked(before.as_deref().unwrap_or_default(), &lines);
    configure_forwarding(host, &site.user, keys)?;
    if !keys.is_empty() {
        deny_cron(host, &site.user)?;
    }
    // Persist the intent before changing sshd's file. A sibling sync must never
    // resurrect a revoked key if closing sessions or saving state is interrupted.
    let pending = format!("{}/{}.revoking", registry::DIR, site.user);
    if revoked {
        host.save(&pending, b"1")?;
    }
    if let Some(list) = request {
        if grants(host, site.id)?.as_ref() != Some(list) {
            host.save(&grants_path(site.id), &serde_json::to_vec(list)?)?;
        }
    } else {
        host.install(&grants_path(site.id), None)?;
    }
    let next = (!keys.is_empty()).then_some(lines.as_str());
    if before.as_deref() != next {
        host.install(&path, next)?;
    }
    let shell = if keys.is_empty() {
        "/usr/sbin/nologin"
    } else {
        "/bin/bash"
    };
    host.exec("/usr/sbin/usermod", &["--shell", shell, &site.user])?;

    if host.config(&pending)?.is_some() {
        // Exit 1: the user had no crontab.
        host.run("/usr/bin/crontab", &["-r", "-u", &site.user], &[], &[0, 1])?;
        end_sessions(host, &site.user, uid)?;
        host.install(&pending, None)?;
        println!("Closed open SSH sessions of {}", site.user);
    }
    println!("{} key(s) may log in as {}", keys.len(), site.user);
    Ok(())
}

/// Ends every login session of `user` and checks that none is left. logind is asked first, then
/// the kernel kills the user's whole login slice, so a failing logind cannot keep a revoked shell
/// open.
fn end_sessions(host: &impl Host, user: &str, uid: u32) -> Result<()> {
    // A forwarding-only connection (ssh -N) can live outside logind's session slice.
    host.run(
        "/usr/bin/pkill",
        &["-KILL", "-x", "-u", &uid.to_string(), "sshd|sshd-session"],
        &[],
        &[0, 1],
    )?;
    // Exit 1: not logged in, or logind is unavailable; the slice check below decides.
    host.run("/usr/bin/loginctl", &["terminate-user", user], &[], &[0, 1])?;
    for _ in 0..20 {
        host.kill_user_slice(uid)?;
        if host.user_slice_processes(uid)? == 0 {
            return Ok(());
        }
        std::thread::sleep(host.session_poll_interval());
    }
    anyhow::bail!("Some login sessions of {user} did not end")
}

/// Site users never get a crontab: on a site with developer keys, a revoked developer could
/// otherwise leave a job behind. Sokmo uses systemd timers. cron reads
/// /etc/cron.deny only when there is no /etc/cron.allow, which allows listed users alone.
fn deny_cron(host: &impl Host, user: &str) -> Result<()> {
    let path = "/etc/cron.deny";
    let current = host.config(path)?.unwrap_or_default();
    if current.lines().any(|line| line.trim() == user) {
        return Ok(());
    }
    let mut next = current;
    if !next.is_empty() && !next.ends_with('\n') {
        next.push('\n');
    }
    next.push_str(user);
    next.push('\n');
    host.install(path, Some(&next))
}

fn site_file(host: &impl Host, web_server: WebServer, file: &SiteFile, install: bool) -> Result<()> {
    system::change(host, [(&*file.path, install.then_some(file.contents.as_str()))], || {
        reload_web_server(host, web_server)
    })
}

fn check_web_server(host: &impl Host, web_server: WebServer) -> Result<()> {
    protection::before_check(host, web_server)?;
    let (program, args) = web_server.check();
    host.exec(program, args)?;
    Ok(())
}

fn reload_web_server(host: &impl Host, web_server: WebServer) -> Result<()> {
    check_web_server(host, web_server)?;
    host.exec(SYSTEMCTL, &["reload", web_server.unit()])?;
    Ok(())
}

/// The copies that go with the database of a site, or `None` when it stays. Only a list says that there is none.
fn goes_too(drop_database: bool, data: &[u8]) -> Result<Option<Vec<AgreedCopy>>> {
    if !drop_database {
        ensure!(data.is_empty(), "Unexpected input");
        return Ok(None);
    }
    ensure!(!data.is_empty(), COPIES_NOT_SAID);
    let agreed: DropDatabase = serde_json::from_slice(data).map_err(|_| anyhow::anyhow!("Invalid request"))?;
    Ok(Some(agreed.copies))
}

/// A removal in a test, where the database has no copy.
#[cfg(test)]
fn unregister(host: &impl Host, records: &[Record], id: u64, drop_database: bool) -> Result<()> {
    remove_site(host, records, id, drop_database.then_some(&[])).map(drop)
}

/// `drop`: the database goes too, with these copies that a person agreed to. `None` keeps it. Returns the names of
/// what it deleted in PostgreSQL.
fn remove_site(host: &impl Host, records: &[Record], id: u64, drop: Option<&[AgreedCopy]>) -> Result<Vec<String>> {
    let marker = registry::removing(id);
    let pending = host.config(&marker)?;
    let recovered;
    let record = if let Some(record) = records.iter().find(|r| r.site.id == id) {
        record
    } else if let Some(record) = interrupted_registration(host, records, id)? {
        recovered = record;
        &recovered
    } else {
        protection::forget(host, id)?;
        if pending.is_some() {
            protection::refresh(host, records)?;
            host.install(&marker, None)?;
        }
        return Ok(Vec::new());
    };
    let _hold = change::hold(host, record)?;
    let site = validate(&record.site, records, registry::panel_port()?)?;
    let database = record.site.database_identity();
    let in_postgresql = database.kind == DatabaseKind::Postgresql;
    let local = !in_postgresql || system::role(host)?.needs("postgresql");
    let close_database = |drop: Option<&[AgreedCopy]>| {
        if !in_postgresql {
            database::sites::revoke(host, &database, drop.is_some()).map(|()| Vec::new())
        } else if local {
            revoke_database(host, &site.database, &record.site.owner, drop)
        } else {
            Ok(Vec::new())
        }
    };
    // Before anything of the site stops.
    if let Some(copies) = drop.filter(|_| local) {
        copies::confirmed(host, &database, copies)?;
    }
    let mut shared = false;
    for other in records.iter().filter(|r| r.site.id != id && r.user == record.user) {
        ensure!(
            !host.exists(&registry::removing(other.site.id))?,
            "Finish removing site {} first",
            other.site.id
        );
        shared = true;
    }
    if let Some(gid) = pending.as_deref().and_then(|state| state.strip_prefix("account:")) {
        ensure!(!shared, "Account is still shared");
        delete_account(host, record, gid.parse()?)?;
    } else {
        ensure!(
            matches!(pending.as_deref(), None | Some("cron" | "timer")),
            "Invalid removal marker"
        );
        let (_, gid) = account(host, &site.user, Some(record.uid), None, !shared)?;
        let files = render(host, &site)?;
        // Like a repair, allow missing managed files after an interrupted setup or removal, and
        // the new ones of a change of PHP version that was cut off.
        let next = change::pending(host, record)?;
        let next = next.as_ref().unwrap_or(&files);
        let legacy = check_files(host, &site, &files, registry::Access::Update(record, next))?;
        let replacement = visitors::after_removal(host, id)?;
        // A site can be for the other program and have stopped before it got a database.
        let nothing_yet = !local && database::other(host)?.is_some();
        ensure!(drop.is_none() || local || nothing_yet, "No local PostgreSQL");
        if pending.is_none() {
            host.save(&marker, if legacy.is_some() { b"cron" } else { b"timer" })?;
        }
        close_database(None)?;
        remove_services(host, records, record, &site, &files, legacy, replacement)?;
        if shared {
            host.exec(
                "/usr/sbin/runuser",
                &[
                    "-u",
                    &site.user,
                    "--",
                    "/usr/bin/rm",
                    "-rf",
                    "--one-file-system",
                    "--",
                    &site.base_dir,
                ],
            )?;
            let others = |r: &&Record| r.site.id != id && r.user == record.user && r.site.php.is_some();
            if site.php.is_some() && records.iter().filter(others).count() == 0 {
                host.exec(
                    "/usr/sbin/runuser",
                    &[
                        "-u",
                        &site.user,
                        "--",
                        php::SETFACL,
                        "-x",
                        &format!("u:{}", files.web_server.user()),
                        "--",
                        &format!("/home/{}", site.user),
                    ],
                )?;
            }
        } else {
            close_account(host, record)?;
            // userdel can remove the private group too. Keep its verified identity across crashes.
            host.save(&marker, format!("account:{gid}").as_bytes())?;
            delete_account(host, record, gid)?;
        }
    }
    system::guard(host, records.iter().filter(|r| r.site.id != id))?;
    let imports = "/var/lib/sokmo/imports";
    if let Some(list) = host.config(imports)? {
        let grant = format!("{id}:{}", record.site.owner);
        let remaining: String = list
            .split_inclusive('\n')
            .filter(|line| line.trim_end() != grant)
            .collect();
        if remaining != list {
            host.save(imports, remaining.as_bytes())?;
        }
    }
    change::forget(host, &site)?;
    host.install(&registry::keys_version_path(id), None)?;
    host.install(&registry::began_path(id), None)?;
    for beside in [
        registry::arrival_path(id),
        registry::horizon_path(id),
        registry::restart_path(id),
    ] {
        if host.config(&beside)?.is_some() {
            host.install(&beside, None)?;
        }
    }
    // Last, because it cannot come back: when something before it fails, the next try can keep it.
    let mut databases = Vec::new();
    if drop.is_some() {
        databases = close_database(drop)?;
    }
    host.install(&registry::creating(id), None)?;
    if site.php.is_some() {
        change::will_share(host)?;
    }
    protection::forget(host, id)?;
    host.forget_builds(id)?;
    host.install(&registry::path(id), None)?;
    let left: Vec<_> = records.iter().filter(|r| r.site.id != id).cloned().collect();
    protection::refresh(host, &left)?;
    host.install(&marker, None)?;
    if site.php.is_some() {
        share_memory(host, None);
    }
    Ok(databases)
}

/// The command itself is done, whatever happens to the other sites.
fn share_memory(host: &impl Host, own: Option<u64>) {
    if let Err(error) = change::share_memory(host, own) {
        eprintln!("Cannot share the memory between the PHP sites: {error:#}");
    }
}

// A pending account has no grants, files or database yet. Only the matching root-owned
// intent and useradd comment can bind it to this ID before the first registry save.
fn interrupted_registration(host: &impl Host, records: &[Record], id: u64) -> Result<Option<Record>> {
    let path = registry::creating(id);
    let Some(data) = host.config(&path)? else {
        return Ok(None);
    };
    let spec: SiteSpec = serde_json::from_str(&data)?;
    ensure!(spec.id == id && spec.share_with.is_none(), "Invalid pending site");
    let user = validate(&spec, records, registry::panel_port()?)?.user;
    let pending = format!("{}/{user}.pending", registry::DIR);
    if let Some(mark) = host.config(&pending)? {
        ensure!(mark == spec.owner, "Site identity changed");
        if !host
            .run("/usr/bin/getent", &["passwd", &user], &[], &[0, 2])?
            .is_empty()
        {
            let (uid, _) = account(host, &user, None, Some(&spec), true)?;
            let record = Record {
                site: spec,
                user,
                uid,
                installed: Default::default(),
                coming: Default::default(),
            };
            record.save(host)?;
            return Ok(Some(record));
        }
        host.install(&pending, None)?;
    }
    host.install(&path, None)?;
    Ok(None)
}

fn remove_services(
    host: &impl Host,
    records: &[Record],
    record: &Record,
    site: &SiteTarget,
    files: &SiteFiles,
    legacy: Option<String>,
    replacement: Option<visitors::Replacement>,
) -> Result<()> {
    system::peer(host, records)?;
    let remaining = union(host, records, site, None)?;
    install_keys(host, site, record.uid, &remaining, None)?;
    if let Some(path) = legacy {
        host.install(&path, None)?;
    }
    if host.exists(&files.timer.path)? {
        host.exec(SYSTEMCTL, &["disable", "--now", &site.scheduler_timer()])?;
    }
    if host.exists(&files.scheduler.path)? {
        let unit = site.scheduler_unit();
        host.exec(SYSTEMCTL, &["stop", &unit])?;
        if files.php.is_some() {
            // Its background tasks outlive a stop. Exit 1: there are none.
            host.run(
                SYSTEMCTL,
                &["kill", "--kill-whom=all", "--signal=KILL", &unit],
                &[],
                &[0, 1],
            )?;
        }
    }
    if files.php.is_some() {
        // Exit 5: none is running.
        host.run(SYSTEMCTL, &["stop", &release::unit(site)], &[], &[0, 5])?;
        change::end_trials(host, site)?;
    }
    // Before the web unit, or a visitor starts that again.
    if let Some(php) = &files.php
        && let Some(socket) = site.socket_unit()
        && host.exists(&php.socket.path)?
    {
        host.exec(SYSTEMCTL, &["disable", "--now", &socket])?;
    }
    // Its service stops with the web unit.
    if let Some(hold) = &files.hold
        && host.exists(&hold.socket.path)?
    {
        host.exec(SYSTEMCTL, &["disable", "--now", &site.hold_socket()])?;
    }
    if host.exists(&files.web.path)? {
        host.exec(SYSTEMCTL, &["disable", "--now", &site.web_unit()])?;
    }
    if host.exists(&files.worker.path)? {
        excess::stop(host, site)?;
        let workers = site.worker_units();
        systemctl(host, &["disable", "--now"], &workers)?;
    }
    redis::take_away(host, site.id, site)?;
    // Before the site's file, or the web server would refuse what is left.
    if let Some(replacement) = replacement {
        replacement.install(host, registry::panel_port()?)?;
    }
    if host.exists(&files.site.path)? {
        site_file(host, files.web_server, &files.site, false)?;
    } else {
        // A previous process could have stopped between unlink and reload.
        reload_web_server(host, files.web_server)?;
    }
    let mut units = Vec::new();
    for (file, names) in [
        (&files.web, vec![site.web_unit()]),
        (&files.worker, site.worker_units()),
        (&files.scheduler, vec![site.scheduler_unit()]),
    ] {
        if host.exists(&file.path)? {
            units.extend(names);
        }
    }
    if files.hold.is_some() {
        units.push(site.hold_unit());
    }
    let uploads = sokmo_engine::uploads::file_path(site.slug());
    for file in registry::units(files).into_iter().filter(|file| file.path != uploads) {
        host.install(&file.path, None)?;
    }
    protection::files::remove(host, record)?;
    host.exec(SYSTEMCTL, &["daemon-reload"])?;
    if !units.is_empty() {
        // systemd remembers a unit that was stopped in the middle of its work as failed, also without its file.
        // Exit 1: it knows none of them any more.
        let args: Vec<&str> = ["reset-failed"]
            .into_iter()
            .chain(units.iter().map(String::as_str))
            .collect();
        host.run(SYSTEMCTL, &args, &[], &[0, 1])?;
    }
    Ok(())
}

/// Closes a site's database in PostgreSQL. `drop`: it goes, with only these copies, and stays while there is
/// another one. `None` keeps it. Returns the names of what it deleted.
fn revoke_database(host: &impl Host, name: &str, owner: &str, drop: Option<&[AgreedCopy]>) -> Result<Vec<String>> {
    let guard = ownership_sql(name, owner, false).map_err(anyhow::Error::msg)?;
    let sql = format!(
        r#"{guard}
SELECT format('ALTER ROLE %I NOLOGIN','{name}') WHERE EXISTS (SELECT FROM pg_roles WHERE rolname='{name}')\gexec
SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE usename='{name}';
"#
    );
    postgres(host, &sql)?;
    // The logins of people go too: without them nothing holds the role, and nobody else can get in.
    let site = DatabaseIdentity {
        name: name.into(),
        owner: owner.into(),
        kind: DatabaseKind::Postgresql,
    };
    logins::remove(host, &site, None)?;
    let Some(copies) = drop else {
        return Ok(Vec::new());
    };
    // A restore can have ended since the first look.
    copies::confirmed(host, &site, copies)?;
    copies::delete(host, &site, copies)
}

fn close_account(host: &impl Host, record: &Record) -> Result<()> {
    let user = &record.user;
    if host
        .exec("/usr/bin/id", &["-nG", user])?
        .split_whitespace()
        .any(|g| g == "sokmo-sites")
    {
        host.exec("/usr/bin/gpasswd", &["--delete", user, "sokmo-sites"])?;
    }
    host.run("/usr/bin/crontab", &["-r", "-u", user], &[], &[0, 1])?;
    end_sessions(host, user, record.uid)?;
    host.run(
        "/usr/bin/pkill",
        &["-KILL", "-u", &record.uid.to_string()],
        &[],
        &[0, 1],
    )?;
    Ok(())
}

fn delete_account(host: &impl Host, record: &Record, gid: u32) -> Result<()> {
    let user = &record.user;
    ensure!(gid != 0, "Invalid private group");
    if !host.run("/usr/bin/getent", &["passwd", user], &[], &[0, 2])?.is_empty() {
        let (_, current) = account(host, user, Some(record.uid), None, true)?;
        ensure!(current == gid, "Private group changed");
        host.exec("/usr/sbin/userdel", &[user])?;
    }
    let group = host.run("/usr/bin/getent", &["group", user], &[], &[0, 2])?;
    if !group.is_empty() {
        let fields: Vec<_> = group.trim_end().split(':').collect();
        ensure!(
            fields.len() == 4 && fields[0] == user && fields[2] == gid.to_string() && fields[3].is_empty(),
            "Private group changed"
        );
        host.exec("/usr/sbin/groupdel", &[user])?;
    }
    let home = format!("/home/{user}");
    if host.exists(&home)? {
        host.check_home(&home, record.uid, gid, false)?;
        host.exec("/usr/bin/rm", &["-rf", "--one-file-system", "--", &home])?;
    }
    let deny = "/etc/cron.deny";
    if let Some(list) = host.config(deny)? {
        let remaining: String = list.split_inclusive('\n').filter(|line| line.trim() != user).collect();
        if remaining != list {
            host.install(deny, Some(&remaining))?;
        }
    }
    host.install(&registry::account_marker(user), None)?;
    host.install(&format!("{}/{user}.pending", registry::DIR), None)?;
    host.install(&format!("{}/{user}.retired", registry::DIR), None)
}

fn systemctl(host: &impl Host, options: &[&str], units: &[String]) -> Result<()> {
    let mut args = options.to_vec();
    args.extend(units.iter().map(String::as_str));
    host.exec(SYSTEMCTL, &args)?;
    Ok(())
}

fn unit(host: &impl Host, site: &SiteTarget, verb: &str, kind: &str) -> Result<()> {
    // The web server can keep sending requests during a reload, and PHP reads the environment again.
    let reload = |host| {
        systemctl(host, &["reload-or-restart"], &[site.web_unit()])
            .map_err(|error| protection::files::why(host, site, error))?;
        protection::files::reloaded(host, site.id);
        Ok(())
    };
    match (verb, kind) {
        ("reload", "web") if site.php.is_some() => return reload(host),
        ("refresh", "web") if site.php.is_some() => return change::handover::refresh(host, site, || reload(host)),
        ("restart", "environment") if site.php.is_some() => {
            let mut units = site.worker_units();
            units.push(site.scheduler_timer());
            systemctl(host, &["restart"], &units)?;
            return reload(host);
        }
        _ => {}
    }
    let mut units = match (verb, kind) {
        (_, "web") => vec![site.web_unit()],
        (_, "workers") => site.worker_units(),
        ("is-active", "all") | ("restart", "environment") => {
            let mut names = site.app_units();
            names.push(site.scheduler_timer());
            names
        }
        (_, "all") => site.app_units(),
        _ => bail!("Unknown unit"),
    };
    // The socket would start the web server again. A restart leaves it open, so visitors wait.
    if verb == "stop" && kind != "workers" {
        units.extend(site.socket_unit());
    }
    match verb {
        "restart" | "start" | "stop" => systemctl(host, &[verb], &units),
        "is-active" => {
            for name in units {
                let state = host.run(SYSTEMCTL, &["is-active", &name], &[], &[0, 3, 4])?;
                println!("{}", state.trim());
            }
            Ok(())
        }
        _ => bail!("Unknown unit operation"),
    }
}

/// What to ask `journalctl` for.
struct Source {
    filters: Vec<String>,
    fields: &'static str,
    /// Without this unit there is nothing to log.
    unit: Option<String>,
    /// For a program that can write a password into its log.
    hide: Option<follow::Hide>,
    /// Older lines are not of this program. In seconds since 1970.
    since: Option<u64>,
}

impl Source {
    fn shown(&self, entries: String) -> String {
        match self.hide {
            Some(hide) => entries.lines().filter_map(hide).map(|line| line + "\n").collect(),
            None => entries,
        }
    }

    /// `journalctl` takes it with a number of lines, but not together with a cursor.
    fn start(&self) -> Option<String> {
        self.since.map(|second| format!("--since=@{second}"))
    }

    /// The entries, as JSON, that are not older than the site.
    fn of_the_site(&self, entries: String) -> String {
        match self.since {
            Some(_) => entries.split_inclusive('\n').filter(|line| self.has(line)).collect(),
            None => entries,
        }
    }

    fn has(&self, entry: &str) -> bool {
        self.since
            .is_none_or(|since| follow::second_of(entry).is_some_and(|at| at >= since))
    }

    fn is_missing(&self, host: &impl Host) -> Result<bool> {
        let Some(unit) = &self.unit else {
            return Ok(false);
        };
        let state = host.exec(SYSTEMCTL, &["show", "--property=LoadState", "--value", unit])?;
        Ok(state.trim() == "not-found")
    }
}

/// `since`: a site of before can have had the same user and name.
fn journal_source(site: &SiteTarget, uid: u32, kind: &str, since: Option<u64>) -> Result<Source> {
    let mut filters = vec![format!("_UID={uid}")];
    let unit = match kind {
        "web" => {
            filters.push(format!("_SYSTEMD_UNIT={}", site.web_unit()));
            // A release that never went live says there why.
            if site.php.is_some() {
                filters.push(format!("_SYSTEMD_UNIT={}", site.trial_unit()));
            }
            site.web_unit()
        }
        "worker" => {
            let units = site.worker_units();
            filters.extend(units.iter().map(|u| format!("_SYSTEMD_UNIT={u}")));
            units.first().context("No workers")?.clone()
        }
        "scheduler" => {
            filters.push(format!("SYSLOG_IDENTIFIER={}-scheduler", site.slug()));
            site.scheduler_unit()
        }
        _ => bail!("Unknown journal"),
    };
    Ok(Source {
        filters,
        fields: "--output-fields=MESSAGE,_SYSTEMD_UNIT",
        unit: Some(unit),
        hide: None,
        since,
    })
}

fn journal(host: &impl Host, source: &Source, lines: u32, options: &[&str]) -> Result<()> {
    let limit = lines.clamp(1, 2000).to_string();
    let format = if options.is_empty() { "short-iso" } else { "json" };
    let mut args = vec!["--no-pager", "-o", format, "-n", &limit];
    let start = source.start();
    if options.len() < 2 {
        args.extend(start.as_deref());
    }
    if !options.is_empty() {
        args.extend(["--quiet", source.fields]);
        if let Some(cursor) = options.get(1) {
            ensure!(sokmo_engine::agent::valid_journal_cursor(cursor), "Invalid cursor");
            args.extend(["--after-cursor", cursor]);
        }
    }
    args.extend(source.filters.iter().map(String::as_str));
    let mut output = host.exec(JOURNALCTL, &args)?;
    if options.len() == 2 {
        output = source.of_the_site(output);
    }
    if options == ["json"] && output.trim().is_empty() && source.is_missing(host)? {
        println!("not-found");
    }
    print!("{}", source.shown(output));
    Ok(())
}

#[cfg(test)]
mod tests;
