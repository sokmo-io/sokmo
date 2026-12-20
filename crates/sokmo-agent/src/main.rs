mod host;
mod registry;
mod system;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use sokmo_engine::{
    SiteFile, SiteFiles, SiteTarget,
    agent::{PROTOCOL, SiteKeys, SiteSpec},
    database::{database_sql, ownership_sql},
};
use std::fs::OpenOptions;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;

use host::{Host, System, account, private_dir};
use registry::{Record, check_files, render, validate};

const SYSTEMCTL: &str = "/usr/bin/systemctl";
const LIMIT: u64 = 64 * 1024;
/// Root-owned authorized_keys files, one per user, outside every home.
const KEYS_DIR: &str = "/etc/ssh/sokmo/authorized_keys";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credentials {
    password: String,
}

fn input(reader: impl Read) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    reader.take(LIMIT + 1).read_to_end(&mut data)?;
    ensure!(data.len() <= LIMIT as usize, "Request exceeds 64 KiB");
    Ok(data)
}

fn main() -> Result<()> {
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
    let data = input(io::stdin().lock())?;
    // Bootstrap holds the main lock across apt. Its postinst takes only the configure lock.
    match args.as_slice() {
        ["version"] if data.is_empty() => {
            // Keep the protocol line last for older panels.
            let state = if system::configured() {
                "configured"
            } else {
                "unconfigured"
            };
            if let Ok(pending) = system::pending(&System) {
                println!("postgres_restart_pending={pending}");
            }
            if let Ok(enabled) = system::reboot_enabled(&System) {
                println!("reboot_window={enabled}");
            }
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
            let since = match options {
                [] => None,
                ["--since", time] => Some(time.parse()?),
                _ => bail!("Expected --since <unix seconds>"),
            };
            // Neither the locks nor the registry directories may be created by this operation.
            System.check_directory("/var/lib/sokmo")?;
            System.check_directory(registry::DIR)?;
            registry::check_parents()?;
            let report = diagnose(&System, &registry::load()?, id.parse()?, since)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            return Ok(());
        }
        ["configure"] if data.is_empty() => return system::configure(),
        ["update"] if data.is_empty() => return system::update(),
        _ => {}
    }
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open("/run/sokmo-agent.lock")?;
    lock.lock()?;
    let _configure = system::configure_lock()?;
    if data.is_empty() {
        match args.as_slice() {
            ["reboot-window", "on"] => return system::reboot_window(&System, true),
            ["reboot-window", "off"] => return system::reboot_window(&System, false),
            ["postgres", "restart"] => return system::restart(&System),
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
    private_dir(registry::DIR)?;
    registry::check_parents()?;
    let records = registry::load()?;
    if args == ["site", "apply"] {
        return apply(&System, serde_json::from_slice(&data)?, &records);
    }
    let id: u64 = match args.as_slice() {
        ["unit", id, _, _]
        | ["journal", id, _, _]
        | ["site", "remove", id]
        | ["site", "keys", id]
        | ["db", "create", id] => id.parse()?,
        _ => bail!("Unknown operation"),
    };
    let (record, site, files, legacy) = registered(&System, &records, id)?;
    if args[0] == "db" {
        return create_database(&System, record, &data);
    }
    if args.as_slice() == ["site", "keys", args[2]] {
        return site_keys(&System, id, &site, record.uid, serde_json::from_slice(&data)?);
    }
    ensure!(data.is_empty(), "Unexpected input");
    match args.as_slice() {
        ["unit", _, verb, kind] => unit(&System, &site, verb, kind),
        ["journal", _, kind, lines] => journal(&System, &site, record.uid, kind, lines.parse()?),
        ["site", "remove", _] => unregister(&System, id, &site, &files, legacy),
        _ => bail!("Unknown operation"),
    }
}

fn registered<'a>(
    host: &impl Host,
    records: &'a [Record],
    id: u64,
) -> Result<(&'a Record, SiteTarget, SiteFiles, Option<String>)> {
    let record = records.iter().find(|r| r.site.id == id).context("Unregistered site")?;
    let site = validate(&record.site, records, registry::panel_port()?)?;
    account(host, &site.user, Some(record.uid), None, false)?;
    let files = render(&site)?;
    let legacy = check_files(host, &site, &files, registry::Access::Registered(record))?;
    Ok((record, site, files, legacy))
}

fn diagnose(host: &impl Host, records: &[Record], id: u64, since: Option<u64>) -> Result<sokmo_engine::Diagnosis> {
    let (record, site, _, _) = registered(host, records, id)?;
    let script = sokmo_engine::diagnosis::script(&site, Some(record.uid), since);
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
    let credentials: Credentials =
        serde_json::from_slice(data).map_err(|_| anyhow::anyhow!("Invalid database request"))?;
    let sql = database_sql(&record.user, &credentials.password, &record.site.owner).map_err(anyhow::Error::msg)?;
    postgres(host, &sql)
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
            "postgres",
        ],
        sql.as_bytes(),
        &[0],
    )?;
    Ok(())
}

fn apply(host: &impl Host, spec: SiteSpec, records: &[Record]) -> Result<()> {
    let site = validate(&spec, records, registry::panel_port()?)?;
    let old = records.iter().find(|r| r.site.id == spec.id);
    let import = old.is_none() && registry::import_allowed(&spec)?;
    let files = render(&site)?;
    let previous = old.map(|r| r.site.target()).transpose()?;
    let before = previous.as_ref().unwrap_or(&site);
    let access = if import {
        registry::Access::Import
    } else if let Some(record) = old {
        registry::Access::Update(record, &files)
    } else {
        registry::Access::Create
    };
    let legacy = check_files(host, before, &render(before)?, access)?;
    let mut record = register(host, spec, &site.user, old, import)?;
    caddy(host, &files.caddy, true)?;
    for file in [&files.web, &files.worker, &files.scheduler, &files.timer] {
        if host.config(&file.path)?.as_ref() != Some(&file.contents) {
            host.install(&file.path, Some(&file.contents))?;
        }
    }
    host.exec(SYSTEMCTL, &["daemon-reload"])?;
    enable_site(host, &site, legacy.as_deref())?;
    record.remember(&files);
    record.save(host)?;
    let units = site.app_units();
    systemctl(host, &["try-restart"], &units)?;
    // Only the site user may resolve paths below its home.
    let current = format!("{}/current", site.base_dir);
    let linked = host.run(
        "/usr/sbin/runuser",
        &["-u", &site.user, "--", "/usr/bin/readlink", "--", &current],
        &[],
        &[0, 1],
    )?;
    if !linked.is_empty() {
        systemctl(host, &["start"], &units)?;
    }
    Ok(())
}

fn register(host: &impl Host, spec: SiteSpec, user: &str, old: Option<&Record>, import: bool) -> Result<Record> {
    let sql = ownership_sql(user, &spec.owner, false).map_err(anyhow::Error::msg)?;
    postgres(host, &sql)?;

    let expected = if import {
        let marker = host
            .config(&format!("/var/lib/sokmo/{user}"))?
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
    let pending = expected.is_none().then_some(spec.owner.as_str());
    let uid = account(host, user, expected, pending, true)?;
    let record = Record {
        site: spec,
        user: user.into(),
        uid,
        installed: Default::default(),
    };
    if old.is_none() {
        record.save(host)?;
    }
    host.install(&format!("{}/{user}.pending", registry::DIR), None)?;
    // A bootstrap interrupted after usermod must already recognize every group member.
    host::grant_access(host, user)?;
    Ok(record)
}

fn enable_site(host: &impl Host, site: &SiteTarget, legacy: Option<&str>) -> Result<()> {
    stop_excess(host, site)?;
    let units = site.app_units();
    let mut disabled = Vec::new();
    for name in units {
        if host.run(SYSTEMCTL, &["is-enabled", &name], &[], &[0, 1, 4])?.trim() != "enabled" {
            disabled.push(name);
        }
    }
    if !disabled.is_empty() {
        systemctl(host, &["enable"], &disabled)?;
    }
    let timer = site.scheduler_timer();
    let start_timer = || {
        if host.run(SYSTEMCTL, &["is-enabled", &timer], &[], &[0, 1, 4])?.trim() != "enabled"
            || host.run(SYSTEMCTL, &["is-active", &timer], &[], &[0, 3, 4])?.trim() != "active"
        {
            host.exec(SYSTEMCTL, &["enable", "--now", &timer])?;
        }
        Ok(())
    };
    match legacy {
        Some(path) => system::change(host, [(path, None)], start_timer),
        None => start_timer(),
    }
}

fn stop_excess(host: &impl Host, site: &SiteTarget) -> Result<()> {
    let mut excess = Vec::new();
    for n in site.workers.count + 1..=sokmo_engine::MAX_WORKERS {
        let name = format!("{}-worker@{n}.service", site.slug());
        let state = host.run(SYSTEMCTL, &["is-active", &name], &[], &[0, 3, 4])?;
        let enabled = host.run(SYSTEMCTL, &["is-enabled", &name], &[], &[0, 1, 4])?;
        if state.trim() != "inactive" || enabled.trim().starts_with("enabled") {
            excess.push(name);
        }
    }
    if !excess.is_empty() {
        systemctl(host, &["disable", "--now"], &excess)?;
    }
    Ok(())
}

/// Root-owned, so the site cannot add keys for itself: sshd reads site users' keys only from here
/// (`Match Group sokmo-sites`, written by `configure`). A site with keys gets a login shell; one
/// without goes back to nologin. Taking a key away also ends every open login session of the
/// user and clears its crontab, so a revoked developer leaves nothing running.
fn site_keys(host: &impl Host, id: u64, site: &SiteTarget, uid: u32, request: SiteKeys) -> Result<()> {
    request.validate()?;
    // Requests run one at a time under the agent's lock; an older list than the last one
    // applied came from a slow request and must not undo a later revoke.
    let stamp = registry::keys_version_path(id);
    let applied: u64 = host
        .config(&stamp)?
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0);
    if request.version < applied {
        println!(
            "Key list version {applied} is already applied; ignored the older version {}",
            request.version
        );
        return Ok(());
    }
    let path = format!("{KEYS_DIR}/{}", site.user);
    let before = host.config(&path)?.unwrap_or_default();
    let revoked = before
        .lines()
        .filter_map(|line| line.split_once(' ').map(|(_, key)| key))
        .any(|key| !request.keys.iter().any(|kept| kept == key));

    if request.keys.is_empty() {
        host.install(&path, None)?;
        host.exec("/usr/sbin/usermod", &["--shell", "/usr/sbin/nologin", &site.user])?;
    } else {
        // A login shell only while sshd reads this user's keys from the root-owned file: with the
        // default ~/.ssh/authorized_keys the site's own code could add a key.
        let effective = host.exec(
            "/usr/sbin/sshd",
            &["-T", "-C", &format!("user={},host=localhost,addr=127.0.0.1", site.user)],
        )?;
        ensure!(
            effective
                .lines()
                .any(|line| line == "authorizedkeysfile /etc/ssh/sokmo/authorized_keys/%u"),
            "sshd does not read {}'s keys from {KEYS_DIR}. Run `sokmo-agent configure` first.",
            site.user
        );
        deny_cron(host, &site.user)?;
        // `restrict` turns off every forwarding, ~/.ssh/rc and anything added to OpenSSH later;
        // `pty` gives the developer a terminal back.
        let lines: String = request.keys.iter().map(|key| format!("restrict,pty {key}\n")).collect();
        host.install(&path, Some(&lines))?;
        host.exec("/usr/sbin/usermod", &["--shell", "/bin/bash", &site.user])?;
    }

    if revoked {
        // Exit 1: the user had no crontab.
        host.run("/usr/bin/crontab", &["-r", "-u", &site.user], &[], &[0, 1])?;
        end_sessions(host, &site.user, uid)?;
        println!("Closed open SSH sessions of {}", site.user);
    }
    host.save(&stamp, format!("{}\n", request.version).as_bytes())?;
    println!("{} key(s) may log in as {}", request.keys.len(), site.user);
    Ok(())
}

/// Ends every login session of `user` and checks that none is left. logind is asked first, then
/// the kernel kills the user's whole login slice, so a failing logind cannot keep a revoked shell
/// open.
fn end_sessions(host: &impl Host, user: &str, uid: u32) -> Result<()> {
    // Exit 1: not logged in, or logind is unavailable; the slice check below decides.
    host.run("/usr/bin/loginctl", &["terminate-user", user], &[], &[0, 1])?;
    for _ in 0..20 {
        host.kill_user_slice(uid)?;
        if host.user_slice_processes(uid)? == 0 {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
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

fn caddy(host: &impl Host, file: &SiteFile, install: bool) -> Result<()> {
    system::change(host, [(&*file.path, install.then_some(file.contents.as_str()))], || {
        reload_caddy(host)
    })
}

fn reload_caddy(host: &impl Host) -> Result<()> {
    host.exec(
        "/usr/bin/caddy",
        &["validate", "--config", "/etc/caddy/Caddyfile", "--adapter", "caddyfile"],
    )?;
    host.exec(SYSTEMCTL, &["reload", "caddy"])?;
    Ok(())
}

fn unregister(host: &impl Host, id: u64, site: &SiteTarget, files: &SiteFiles, legacy: Option<String>) -> Result<()> {
    if let Some(path) = legacy {
        host.install(&path, None)?;
    } else {
        host.exec(SYSTEMCTL, &["disable", "--now", &site.scheduler_timer()])?;
        host.exec(SYSTEMCTL, &["stop", &site.scheduler_unit()])?;
    }
    systemctl(host, &["disable", "--now"], &site.app_units())?;
    caddy(host, &files.caddy, false)?;
    for file in [&files.web, &files.worker, &files.scheduler, &files.timer] {
        host.install(&file.path, None)?;
    }
    host.exec(SYSTEMCTL, &["daemon-reload"])?;
    host.install(&format!("{KEYS_DIR}/{}", site.user), None)?;
    host.install(&registry::keys_version_path(id), None)?;
    host.exec("/usr/sbin/usermod", &["--shell", "/usr/sbin/nologin", &site.user])?;
    host.exec("/usr/bin/gpasswd", &["--delete", &site.user, "sokmo-sites"])?;
    host.install(&registry::path(id), None)
}

fn systemctl(host: &impl Host, options: &[&str], units: &[String]) -> Result<()> {
    let mut args = options.to_vec();
    args.extend(units.iter().map(String::as_str));
    host.exec(SYSTEMCTL, &args)?;
    Ok(())
}

fn unit(host: &impl Host, site: &SiteTarget, verb: &str, kind: &str) -> Result<()> {
    let units = match kind {
        "web" => vec![site.web_unit()],
        "workers" => site.worker_units(),
        "all" if verb == "is-active" => {
            let mut names = site.app_units();
            names.push(site.scheduler_timer());
            names
        }
        "all" => site.app_units(),
        _ => bail!("Unknown unit"),
    };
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

fn journal(host: &impl Host, site: &SiteTarget, uid: u32, kind: &str, lines: u32) -> Result<()> {
    let mut filters = vec![format!("_UID={uid}")];
    match kind {
        "web" => filters.push(format!("_SYSTEMD_UNIT={}", site.web_unit())),
        "worker" => filters.extend(site.worker_units().iter().map(|u| format!("_SYSTEMD_UNIT={u}"))),
        "scheduler" => filters.push(format!("SYSLOG_IDENTIFIER={}-scheduler", site.slug())),
        _ => bail!("Unknown journal"),
    }
    let limit = lines.clamp(1, 2000).to_string();
    let mut args = vec!["--no-pager", "-o", "short-iso", "-n", &limit];
    args.extend(filters.iter().map(String::as_str));
    print!("{}", host.exec("/usr/bin/journalctl", &args)?);
    Ok(())
}

#[cfg(test)]
mod tests;
