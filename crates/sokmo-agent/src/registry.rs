use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::{SiteFiles, SiteTarget, SiteTemplates, WORKER_STOP_SECS, agent::SiteSpec};

use crate::host::{Host, read};

pub const DIR: &str = "/var/lib/sokmo/sites";

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub site: SiteSpec,
    pub user: String,
    pub uid: u32,
    // Exact bytes from the last successful installation. No secrets live in these files.
    #[serde(default)]
    pub installed: BTreeMap<String, String>,
}

impl Record {
    pub fn remember(&mut self, files: &SiteFiles) {
        self.installed = all(files).map(|f| (f.path.clone(), f.contents.clone())).into();
    }

    pub fn save(&self, host: &impl Host) -> Result<()> {
        host.save(&path(self.site.id), &serde_json::to_vec(self)?)
    }
}

pub fn path(id: u64) -> String {
    format!("{DIR}/{id}.json")
}

/// The panel version of the site's SSH key list the helper applied last.
pub fn keys_version_path(id: u64) -> String {
    format!("{DIR}/{id}.keys-version")
}

pub fn load() -> Result<Vec<Record>> {
    let mut records = Vec::new();
    for entry in fs::read_dir(DIR)? {
        let file = entry?.path();
        if file.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let name = file.to_str().context("bad registry path")?;
        let record: Record = serde_json::from_str(&read(name)?.context("missing registry entry")?)?;
        let target = record.site.target()?;
        ensure!(
            path(record.site.id) == name
                && record.user == target.user
                && record.uid != 0
                && fs::symlink_metadata(name)?.mode() & 0o7777 == 0o600,
            "Invalid registry entry {name}"
        );
        records.push(record);
    }
    Ok(records)
}

pub fn validate(spec: &SiteSpec, records: &[Record], panel_port: Option<u16>) -> Result<SiteTarget> {
    let site = spec.target()?;
    ensure!(Some(site.port) != panel_port, "Port reserved by the panel");
    let names = site.hostnames();
    for other in records {
        let bound = &other.site;
        if spec.id == bound.id {
            ensure!(
                spec.slug == bound.slug && spec.owner == bound.owner,
                "Site identity changed"
            );
        } else {
            ensure!(
                spec.slug != bound.slug
                    && spec.port != bound.port
                    && spec.owner != bound.owner
                    && !bound.target()?.hostnames().iter().any(|name| names.contains(name)),
                "Site name, owner, hostname or port conflicts with site {}",
                bound.id
            );
        }
    }
    Ok(site)
}

pub fn panel_port() -> Result<Option<u16>> {
    let Some(unit) = read("/etc/systemd/system/sokmo-web.service")? else {
        return Ok(None);
    };
    let port = unit
        .split_whitespace()
        .find_map(|part| part.strip_prefix("SERVER_PORT="))
        .context("Cannot determine the panel port")?;
    Ok(Some(port.parse()?))
}

pub fn render(site: &SiteTarget) -> Result<SiteFiles> {
    templates().render(site, WORKER_STOP_SECS).map_err(Into::into)
}

fn templates() -> SiteTemplates {
    SiteTemplates {
        web: include_str!("../../../ops/templates/site-web.service").into(),
        worker: include_str!("../../../ops/templates/site-worker.service").into(),
        scheduler: include_str!("../../../ops/templates/site-scheduler.service").into(),
        timer: include_str!("../../../ops/templates/site-scheduler.timer").into(),
        caddy: include_str!("../../../ops/templates/Caddyfile.site").into(),
    }
}

// The root bootstrap authorizes imports. The agent cannot claim a pre-existing
// account by guessing its name, even if it already has a matching home.
pub fn import_allowed(spec: &SiteSpec) -> Result<bool> {
    let list = read("/var/lib/sokmo/imports")?.unwrap_or_default();
    Ok(list.lines().any(|line| line == format!("{}:{}", spec.id, spec.owner)))
}

pub fn check_parents() -> Result<()> {
    for dir in [
        "/home",
        "/etc/systemd/system",
        "/etc/caddy",
        "/etc/caddy/sites",
        "/etc/cron.d",
    ] {
        crate::host::System.check_directory(dir)?;
    }
    Ok(())
}

pub fn all(files: &SiteFiles) -> [&sokmo_engine::SiteFile; 5] {
    [&files.web, &files.worker, &files.scheduler, &files.timer, &files.caddy]
}

// 0.4.0 did not store its renderings. Keep its two units frozen for in-place upgrades.
pub fn previous(site: &SiteTarget) -> Result<SiteFiles> {
    Ok(SiteTemplates {
        web: include_str!("legacy/site-web.service").into(),
        worker: include_str!("legacy/site-worker.service").into(),
        ..templates()
    }
    .render(site, WORKER_STOP_SECS)?)
}

pub enum Access<'a> {
    Create,
    Import,
    Update(&'a Record, &'a SiteFiles),
    Registered(&'a Record),
}

/// Return the path of a verified pre-timer job, if present.
pub fn check_files(
    host: &impl Host,
    site: &SiteTarget,
    files: &SiteFiles,
    access: Access<'_>,
) -> Result<Option<String>> {
    let cron = sokmo_engine::site::legacy_cron(site)?;
    let legacy = host.config(&cron.path)?;
    if let Some(text) = &legacy {
        ensure!(
            !matches!(access, Access::Create) && text == &cron.contents,
            "Unmanaged or modified file {}",
            cron.path
        );
    }
    let old = previous(site)?;
    let mut current = legacy.is_none();
    let mut installed = legacy.is_none();
    let mut pre_timer = legacy.is_some();
    for (file, prior) in all(files).into_iter().zip(all(&old)) {
        let content = host.config(&file.path)?;
        let timer_file = file.path == files.scheduler.path || file.path == files.timer.path;
        let Some(text) = content else {
            match access {
                Access::Create | Access::Update(..) => continue,
                Access::Registered(record) if pre_timer && record.installed.is_empty() && timer_file => {
                    continue;
                }
                Access::Import if legacy.is_some() && timer_file => {
                    continue;
                }
                _ => anyhow::bail!("Missing managed file {}", file.path),
            }
        };
        let previous = prior.contents == text;
        let managed = match access {
            Access::Create => false,
            Access::Registered(record) => {
                // Accept one complete generation, never a mix of old and new files.
                current &= text == file.contents;
                installed &= record.installed.get(&file.path) == Some(&text);
                pre_timer &= record.installed.is_empty() && !timer_file && previous;
                current || installed || pre_timer
            }
            Access::Import => text == file.contents || previous,
            Access::Update(record, next) => {
                text == file.contents
                    || record.installed.get(&file.path) == Some(&text)
                    || (record.installed.is_empty() && previous)
                    || all(next).iter().any(|f| f.path == file.path && f.contents == text)
            }
        };
        ensure!(managed, "Unmanaged or modified file {}", file.path);
    }
    let slug = site.slug();
    let mut names = vec![
        site.web_unit(),
        site.scheduler_unit(),
        site.scheduler_timer(),
        site.worker_template_unit(),
        format!("{slug}-worker.service"),
    ];
    names.extend((1..=sokmo_engine::MAX_WORKERS).map(|i| format!("{slug}-worker@{i}.service")));
    for name in names {
        for dir in [
            "/etc/systemd/system",
            "/run/systemd/system",
            "/usr/lib/systemd/system",
            "/usr/local/lib/systemd/system",
        ] {
            let path = format!("{dir}/{name}");
            if !all(files).iter().any(|f| f.path == path) {
                ensure!(!host.exists(&path)?, "Unmanaged unit {path}");
            }
            ensure!(!host.exists(&format!("{path}.d"))?, "Unexpected overrides for {name}");
        }
    }
    Ok(legacy.map(|_| cron.path))
}
