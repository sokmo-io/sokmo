mod host;
mod registry;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use sokmo_engine::{
    SiteFile, SiteFiles, SiteTarget,
    agent::{PROTOCOL, SiteSpec},
    database::database_sql,
};
use std::fs::OpenOptions;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;

use host::{Host, System, account, private_dir, remove};
use registry::{Record, check_files, render, validate};

const SYSTEMCTL: &str = "/usr/bin/systemctl";
const LIMIT: u64 = 64 * 1024;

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
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open("/run/sokmo-helper.lock")?;
    lock.lock()?;
    if args == ["version"] && data.is_empty() {
        println!("sokmo-helper {} protocol {PROTOCOL}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    private_dir("/var/lib/sokmo")?;
    private_dir(registry::DIR)?;
    registry::check_parents()?;
    let records = registry::load()?;
    if args == ["site", "apply"] {
        return apply(&System, serde_json::from_slice(&data)?, &records);
    }
    let id: u64 = match args.as_slice() {
        ["unit", id, _, _] | ["journal", id, _, _] | ["site", "remove", id] | ["db", "create", id] => id.parse()?,
        _ => bail!("Unknown operation"),
    };
    let record = records.iter().find(|r| r.site.id == id).context("Unregistered site")?;
    let site = validate(&record.site, &records, registry::panel_port()?)?;
    account(&System, &site.user, Some(record.uid), false, false)?;
    let files = render(&site)?;
    let status = matches!(args.as_slice(), ["unit", _, "is-active", "all"]);
    let cron = check_files(&site, &files, registry::Access::Registered { status })?;
    if args[0] == "db" {
        return create_database(&System, record, &data);
    }
    ensure!(data.is_empty(), "Unexpected input");
    match args.as_slice() {
        ["unit", _, verb, kind] => {
            unit(&System, &site, verb, kind)?;
            if status {
                println!("{}", if cron { "active" } else { "inactive" });
            }
            Ok(())
        }
        ["journal", _, kind, lines] => journal(&System, &site, record.uid, kind, lines.parse()?),
        ["site", "remove", _] => unregister(&System, id, &site, &files),
        _ => bail!("Unknown operation"),
    }
}

fn create_database(host: &impl Host, record: &Record, data: &[u8]) -> Result<()> {
    let credentials: Credentials =
        serde_json::from_slice(data).map_err(|_| anyhow::anyhow!("Invalid database request"))?;
    let sql = database_sql(&record.user, &credentials.password, &record.site.owner).map_err(anyhow::Error::msg)?;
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
    } else if old.is_some() {
        registry::Access::Update(&files)
    } else {
        registry::Access::Create
    };
    check_files(before, &render(before)?, access)?;
    let uid = account(host, &site.user, old.map(|r| r.uid), import, true)?;
    let record = Record {
        site: spec,
        user: site.user.clone(),
        uid,
    };
    if old.is_none() {
        record.save()?;
    }
    caddy(host, &files.caddy, true)?;
    for file in [&files.web, &files.worker, &files.cron] {
        host.install(&file.path, Some(&file.contents))?;
    }
    if old.is_some() {
        record.save()?;
    }
    host.exec(SYSTEMCTL, &["daemon-reload"])?;
    for n in site.workers.count + 1..=sokmo_engine::MAX_WORKERS {
        let name = format!("{}-worker@{n}.service", site.slug());
        let state = host.run(SYSTEMCTL, &["is-active", &name], &[], &[0, 3, 4])?;
        let enabled = host.run(SYSTEMCTL, &["is-enabled", &name], &[], &[0, 1, 4])?;
        if state.trim() != "inactive" || enabled.trim().starts_with("enabled") {
            host.exec(SYSTEMCTL, &["disable", "--now", &name])?;
        }
    }
    let units = site.app_units();
    systemctl(host, &["enable"], &units)?;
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

fn caddy(host: &impl Host, file: &SiteFile, install: bool) -> Result<()> {
    let old = host.config(&file.path)?;
    host.install(&file.path, install.then_some(file.contents.as_str()))?;
    let result = host
        .exec(
            "/usr/bin/caddy",
            &["validate", "--config", "/etc/caddy/Caddyfile", "--adapter", "caddyfile"],
        )
        .and_then(|_| host.exec(SYSTEMCTL, &["reload", "caddy"]));
    if let Err(e) = result {
        host.install(&file.path, old.as_deref())?;
        return Err(e.context("Caddy rejected the change, previous file restored"));
    }
    Ok(())
}

fn unregister(host: &impl Host, id: u64, site: &SiteTarget, files: &SiteFiles) -> Result<()> {
    systemctl(host, &["disable", "--now"], &site.app_units())?;
    caddy(host, &files.caddy, false)?;
    for file in [&files.web, &files.worker, &files.cron] {
        host.install(&file.path, None)?;
    }
    host.exec(SYSTEMCTL, &["daemon-reload"])?;
    host.exec("/usr/bin/gpasswd", &["--delete", &site.user, "sokmo-sites"])?;
    remove(&registry::path(id))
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
