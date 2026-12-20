use std::fs;
use std::os::unix::fs::MetadataExt;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::{SiteFiles, SiteTarget, SiteTemplates, WORKER_STOP_SECS, agent::SiteSpec};

use crate::host::{Host, metadata, read};

pub const DIR: &str = "/var/lib/sokmo/sites";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub site: SiteSpec,
    pub user: String,
    pub uid: u32,
}

impl Record {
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
    let templates = SiteTemplates {
        web: include_str!("../../../ops/templates/site-web.service").into(),
        worker: include_str!("../../../ops/templates/site-worker.service").into(),
        cron: include_str!("../../../ops/templates/cron.scheduler").into(),
        caddy: include_str!("../../../ops/templates/Caddyfile.site").into(),
    };
    Ok(templates.render(site, WORKER_STOP_SECS)?)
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
        let m = fs::symlink_metadata(dir).with_context(|| dir)?;
        ensure!(
            m.is_dir() && m.uid() == 0 && m.mode() & 0o022 == 0,
            "Unsafe directory {dir}"
        );
    }
    Ok(())
}

pub enum Access<'a> {
    Create,
    Import,
    Update(&'a SiteFiles),
    Registered { status: bool },
}

pub fn check_files(site: &SiteTarget, files: &SiteFiles, access: Access<'_>) -> Result<bool> {
    let mut cron = true;
    for file in [&files.web, &files.worker, &files.caddy, &files.cron] {
        let Some(text) = read(&file.path)? else {
            match access {
                Access::Create | Access::Update(_) => continue,
                Access::Registered { status: true } if file.path == files.cron.path => {
                    cron = false;
                    continue;
                }
                _ => anyhow::bail!("Missing managed file {}", file.path),
            }
        };
        // If an update was interrupted, a file may already have its requested contents.
        let updated = matches!(access,Access::Update(new) if [&new.web,&new.worker,&new.caddy,&new.cron]
            .iter().any(|next|next.path==file.path && next.contents==text));
        ensure!(
            !matches!(access, Access::Create) && (updated || matches_template(&text, &file.contents, site)),
            "Unmanaged or modified file {}",
            file.path
        );
    }
    let slug = site.slug();
    let mut names = vec![
        site.web_unit(),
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
            if path != files.web.path && path != files.worker.path {
                ensure!(metadata(&path)?.is_none(), "Unmanaged unit {path}");
            }
            ensure!(
                metadata(&format!("{path}.d"))?.is_none(),
                "Unexpected overrides for {name}"
            );
        }
    }
    Ok(cron)
}

fn matches_template(text: &str, expected: &str, site: &SiteTarget) -> bool {
    if text == expected {
        return true;
    }
    // The previous release mounted paths below a site-writable directory.
    let home = format!("/home/{}", site.user);
    let base = &site.base_dir;
    let mounts = format!("ReadWritePaths={home}\nProtectHome=tmpfs\nBindPaths={home}\n");
    let legacy = format!(
        "ReadWritePaths={base}/shared/storage\n\
         # Other users' homes are hidden: /home is empty except this site's directory.\n\
         ProtectHome=tmpfs\nBindReadOnlyPaths={base}\nBindPaths={base}/shared/storage\n"
    );
    text == expected.replace(&mounts, &legacy).replace(
        "# Hardening. Only the site's own home is visible under /home.",
        "# Hardening. The app may write only to its shared storage directory.",
    )
}
