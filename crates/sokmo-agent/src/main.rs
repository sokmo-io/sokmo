mod host;
mod registry;
mod remote_db;
mod system;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use sokmo_engine::{
    SiteFile, SiteFiles, SiteTarget,
    agent::{PROTOCOL, SiteKeys, SiteSpec},
    database::{account_sql, database_sql, unused_role_sql},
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
    let role = system::role(&System)?;
    if role == sokmo_engine::provision::ProvisionRole::Database {
        ensure!(args == ["db", "remote"], "Database server operation required");
        return remote_db::execute(&System, &data);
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
        | ["journal", id, _, _, "json"]
        | ["journal", id, _, _, "json", _]
        | ["site", "remove", id]
        | ["site", "keys", id]
        | ["db", "create", id] => id.parse()?,
        _ => bail!("Unknown operation"),
    };
    if matches!(args.as_slice(), ["site", "remove", _]) {
        ensure!(data.is_empty(), "Unexpected input");
        return unregister(&System, &records, id);
    }
    let (record, site, _, _) = registered(&System, &records, id)?;
    if args[0] == "db" {
        ensure!(role.needs("postgresql"), "No local PostgreSQL");
        return create_database(&System, record, &data);
    }
    if args.as_slice() == ["site", "keys", args[2]] {
        return site_keys(&System, &records, &site, record.uid, serde_json::from_slice(&data)?);
    }
    ensure!(data.is_empty(), "Unexpected input");
    match args.as_slice() {
        ["unit", _, verb, kind] => unit(&System, &site, verb, kind),
        ["journal", _, kind, lines, options @ ..] => journal(&System, &site, record.uid, kind, lines.parse()?, options),
        _ => bail!("Unknown operation"),
    }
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
    let sql = database_sql(&record.site.database_name(), &credentials.password, &record.site.owner)
        .map_err(anyhow::Error::msg)?;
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
    ensure!(!host.exists(&registry::removing(spec.id))?, "Site removal in progress");
    for other in records.iter().filter(|r| r.user == site.user) {
        ensure!(
            !host.exists(&registry::removing(other.site.id))?,
            "Finish removing site {} first",
            other.site.id
        );
    }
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
    let mut record = register(host, spec, records, import)?;
    system::peer(host, records.iter().filter(|r| r.site.id != site.id).chain([&record]))?;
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

fn register(host: &impl Host, spec: SiteSpec, records: &[Record], import: bool) -> Result<Record> {
    let site = validate(&spec, records, None)?;
    let user = site.user.as_str();
    let old = records.iter().find(|r| r.site.id == spec.id);
    if system::role(host)?.needs("postgresql") {
        let mut sql = String::new();
        if old.is_none() && !import {
            sql = unused_role_sql(&site.database).map_err(anyhow::Error::msg)?;
        }
        sql.push_str(&account_sql(&site, &spec.owner, spec.share_with.is_some()).map_err(anyhow::Error::msg)?);
        postgres(host, &sql)?;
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
    let pending = expected.is_none().then_some(spec.owner.as_str());
    let can_join = spec.share_with.is_none() && !records.iter().any(|r| r.user == user && r.site.id != site.id);
    let uid = account(host, user, expected, pending, can_join)?;
    let record = Record {
        site: spec,
        user: user.into(),
        uid,
        installed: Default::default(),
    };
    system::guard(host, records.iter().chain([&record]))?;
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

fn key_options(host: &impl Host, user: &str) -> Result<&'static str> {
    let effective = host.exec(
        "/usr/sbin/sshd",
        &["-T", "-C", &format!("user={user},host=localhost,addr=127.0.0.1")],
    )?;
    let has = |key: &str, value: &str| {
        effective.lines().any(|line| {
            line.split_once(' ')
                .is_some_and(|(name, setting)| name.eq_ignore_ascii_case(key) && setting == value)
        })
    };
    ensure!(
        has("authorizedkeysfile", "/etc/ssh/sokmo/authorized_keys/%u"),
        "sshd does not read {user}'s keys from {KEYS_DIR}. Run `sokmo-agent configure` first."
    );
    // An earlier Match block must never give site keys remote or Unix socket forwarding.
    Ok(
        if has("allowtcpforwarding", "local") && has("allowstreamlocalforwarding", "no") && has("permitlisten", "none")
        {
            SITE_OPTIONS
        } else {
            LEGACY_OPTIONS
        },
    )
}

fn upgrade_site_keys(host: &impl Host, user: &str) -> Result<()> {
    let path = format!("{KEYS_DIR}/{user}");
    let Some(before) = host.config(&path)? else {
        return Ok(());
    };
    let options = key_options(host, user)?;
    let mut after = String::new();
    for line in before.lines() {
        let key = site_key(line).context("Unexpected authorized_keys entry")?;
        after.push_str(&format!("{options}{key}\n"));
    }
    if before != after {
        host.install(&path, Some(&after))?;
    }
    Ok(())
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
    let keys = union(host, records, site, request.keys.clone())?;
    install_keys(host, site, uid, &keys, Some(&request))
}

fn blob(line: &str) -> Option<&str> {
    line.split_ascii_whitespace().nth(1)
}

fn union(host: &impl Host, records: &[Record], site: &SiteTarget, mut keys: Vec<String>) -> Result<Vec<String>> {
    for other in records.iter().filter(|r| r.site.id != site.id && r.user == site.user) {
        if !host.exists(&registry::removing(other.site.id))?
            && let Some(list) = grants(host, other.site.id)?
        {
            keys.extend(list.keys);
        }
    }
    let mut seen = std::collections::HashSet::new();
    keys.retain(|key| seen.insert(blob(key).map(str::to_owned)));
    Ok(keys)
}

/// Root-owned, so the site cannot add keys for itself: sshd reads site users' keys only from here
/// (`Match Group sokmo-sites`, written by `configure`). A site with keys gets a login shell; one
/// without goes back to nologin. Taking a key away also ends every open login session of the
/// user and clears its crontab, so a revoked developer leaves nothing running.
fn install_keys(
    host: &impl Host,
    site: &SiteTarget,
    uid: u32,
    keys: &[String],
    request: Option<&SiteKeys>,
) -> Result<()> {
    let path = format!("{KEYS_DIR}/{}", site.user);
    let before = host.config(&path)?.unwrap_or_default();
    let revoked = before
        .lines()
        .filter_map(|line| line.split_once(' ').map(|(_, key)| key))
        .any(|key| !keys.iter().any(|kept| blob(kept) == blob(key)));

    let mut options = LEGACY_OPTIONS;
    if !keys.is_empty() {
        options = key_options(host, &site.user)?;
        deny_cron(host, &site.user)?;
    }
    // Persist the intent before changing sshd's file. A sibling sync must never
    // resurrect a revoked key if closing sessions or saving state is interrupted.
    let pending = format!("{}/{}.revoking", registry::DIR, site.user);
    if revoked {
        host.save(&pending, b"1")?;
    }
    if let Some(list) = request {
        host.save(&grants_path(site.id), &serde_json::to_vec(list)?)?;
    } else {
        host.install(&grants_path(site.id), None)?;
    }
    if keys.is_empty() {
        host.install(&path, None)?;
        host.exec("/usr/sbin/usermod", &["--shell", "/usr/sbin/nologin", &site.user])?;
    } else {
        let lines: String = keys.iter().map(|key| format!("{options}{key}\n")).collect();
        host.install(&path, Some(&lines))?;
        host.exec("/usr/sbin/usermod", &["--shell", "/bin/bash", &site.user])?;
    }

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

fn unregister(host: &impl Host, records: &[Record], id: u64) -> Result<()> {
    let marker = registry::removing(id);
    let pending = host.config(&marker)?;
    let Some(record) = records.iter().find(|r| r.site.id == id) else {
        // The registry entry is the penultimate deletion.
        ensure!(pending.is_some(), "Unregistered site");
        return host.install(&marker, None);
    };
    let mut shared = false;
    for other in records.iter().filter(|r| r.site.id != id && r.user == record.user) {
        ensure!(
            !host.exists(&registry::removing(other.site.id))?,
            "Finish removing site {} first",
            other.site.id
        );
        shared = true;
    }
    let (site, files, legacy) = if let Some(state) = pending {
        let site = record.site.target()?;
        let files = render(&site)?;
        ensure!(matches!(state.as_str(), "cron" | "timer"), "Invalid removal marker");
        (site, files, state == "cron")
    } else {
        let (_, site, files, cron) = registered(host, records, id)?;
        host.save(&marker, if cron.is_some() { b"cron" } else { b"timer" })?;
        (site, files, cron.is_some())
    };

    if system::role(host)?.needs("postgresql") {
        disable_role(host, record)?;
    }
    system::peer(host, records)?;
    let remaining = union(host, records, &site, Vec::new())?;
    install_keys(host, &site, record.uid, &remaining, None)?;
    if legacy {
        host.install(&sokmo_engine::site::legacy_cron(&site)?.path, None)?;
    } else {
        if host.exists(&files.timer.path)? {
            host.exec(SYSTEMCTL, &["disable", "--now", &site.scheduler_timer()])?;
        }
        if host.exists(&files.scheduler.path)? {
            host.exec(SYSTEMCTL, &["stop", &site.scheduler_unit()])?;
        }
    }
    if host.exists(&files.web.path)? {
        host.exec(SYSTEMCTL, &["disable", "--now", &site.web_unit()])?;
    }
    let workers = site.worker_units();
    if !workers.is_empty() && host.exists(&files.worker.path)? {
        systemctl(host, &["disable", "--now"], &workers)?;
    }
    if host.exists(&files.caddy.path)? {
        caddy(host, &files.caddy, false)?;
    } else {
        // A previous process could have stopped between unlink and reload.
        reload_caddy(host)?;
    }
    for file in [&files.web, &files.worker, &files.scheduler, &files.timer] {
        host.install(&file.path, None)?;
    }
    host.exec(SYSTEMCTL, &["daemon-reload"])?;
    if shared {
        // Leave shared storage and .env intact. Never traverse a writable home as root.
        host.exec(
            "/usr/sbin/runuser",
            &[
                "-u",
                &site.user,
                "--",
                "/usr/bin/rm",
                "-rf",
                "--",
                &format!("{}/releases", site.base_dir),
            ],
        )?;
    } else {
        retire_account(host, record)?;
        system::guard(host, records.iter().filter(|r| r.site.id != id))?;
    }
    host.install(&registry::keys_version_path(id), None)?;
    host.install(&registry::path(id), None)?;
    host.install(&marker, None)
}

fn disable_role(host: &impl Host, record: &Record) -> Result<()> {
    let role = record.site.database_name();
    let owner = &record.site.owner;
    // The database step may never have run. Commit NOLOGIN before ending live connections.
    postgres(
        host,
        &format!(
            r#"DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = '{role}') THEN
        IF (SELECT shobj_description(oid, 'pg_authid') FROM pg_roles WHERE rolname = '{role}')
            IS DISTINCT FROM 'sokmo:{owner}' THEN
            RAISE EXCEPTION 'Sokmo did not make it for this site';
        END IF;
        ALTER ROLE "{role}" NOLOGIN;
    END IF;
END $$;
SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE usename = '{role}';
"#
        ),
    )
}

fn retire_account(host: &impl Host, record: &Record) -> Result<()> {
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
    host.install(&registry::account_marker(user), None)?;
    host.install(&format!("{}/{user}.pending", registry::DIR), None)?;
    host.save(
        &format!("{}/{user}.retired", registry::DIR),
        &serde_json::to_vec(record)?,
    )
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

fn journal(host: &impl Host, site: &SiteTarget, uid: u32, kind: &str, lines: u32, options: &[&str]) -> Result<()> {
    let mut filters = vec![format!("_UID={uid}")];
    let unit = match kind {
        "web" => {
            filters.push(format!("_SYSTEMD_UNIT={}", site.web_unit()));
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
    let limit = lines.clamp(1, 2000).to_string();
    let format = if options.is_empty() { "short-iso" } else { "json" };
    let mut args = vec!["--no-pager", "-o", format, "-n", &limit];
    if !options.is_empty() {
        args.extend(["--quiet", "--output-fields=MESSAGE,_SYSTEMD_UNIT"]);
        if let Some(cursor) = options.get(1) {
            ensure!(sokmo_engine::agent::valid_journal_cursor(cursor), "Invalid cursor");
            args.extend(["--after-cursor", cursor]);
        }
    }
    args.extend(filters.iter().map(String::as_str));
    let output = host.exec("/usr/bin/journalctl", &args)?;
    if options == ["json"]
        && output.trim().is_empty()
        && host
            .exec(SYSTEMCTL, &["show", "--property=LoadState", "--value", &unit])?
            .trim()
            == "not-found"
    {
        println!("not-found");
    }
    print!("{output}");
    Ok(())
}

#[cfg(test)]
mod tests;
