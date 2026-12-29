use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::php::room::PhpRoom;
use sokmo_engine::{
    Arrival, SiteFile, SiteFiles, SiteTarget, SiteTemplates, WORKER_STOP_SECS, WebServer,
    agent::{SiteRemoval, SiteSpec},
    uploads,
};

use crate::host::{Host, read};
use crate::system::{Tuning, web_server};

pub const DIR: &str = "/var/lib/sokmo/sites";
pub const UNFINISHED: Duration = Duration::from_secs(60);

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub site: SiteSpec,
    #[serde(default)]
    pub user: String,
    pub uid: u32,
    // Exact bytes from the last successful installation. No secrets live in these files.
    #[serde(default)]
    pub installed: BTreeMap<String, String>,
    // The files of a change that has begun and is not done. See `system::install_site`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub coming: BTreeMap<String, String>,
}

impl Record {
    /// `beside` is what [`Self::save`] put beside the record. To save one that was read without it would say that
    /// visitors come straight, so whoever reads a record has to say what was there: see [`one`]. The same goes for
    /// Horizon, which the reader adds.
    pub fn decode(text: &str, beside: Option<&str>) -> Result<Self> {
        let mut record: Self = serde_json::from_str(text)?;
        if let Some(beside) = beside {
            record.site.arrival = Some(serde_json::from_str(beside).context("Cannot read how visitors arrive")?);
        }
        if record.user.is_empty() && record.site.user.is_none() {
            record.user = format!("site_{}", record.site.id);
        }
        ensure!(
            record.user == record.site.target()?.user && record.uid != 0,
            "Invalid registered account"
        );
        Ok(record)
    }

    /// `known` is the site as it was. A file of somebody else that was left out does not become ours.
    pub fn remember(&mut self, files: &SiteFiles, known: &Self) {
        let foreign = crate::protection::files::left_out(files).filter(|path| {
            ![&known.installed, &known.coming]
                .iter()
                .any(|ours| ours.contains_key(*path))
        });
        self.installed = all(files)
            .into_iter()
            .filter(|file| Some(file.path.as_str()) != foreign)
            .map(|f| (f.path.clone(), f.contents.clone()))
            .collect();
    }

    /// Whether Sokmo wrote this file, also in a change that was cut off, or before the package was purged.
    pub fn wrote(&self, path: &str, text: &str) -> bool {
        [&self.installed, &self.coming]
            .iter()
            .filter_map(|files| files.get(path))
            .any(|known| same(known, text) || crate::usage::uncounted(known) == text)
    }

    /// `beside` is what stands beside the record for a site with Horizon. After an older agent it can be from another
    /// site that had the same number.
    pub fn with_horizon(mut self, beside: Option<&str>) -> Self {
        self.site.horizon = beside == Some(self.site.owner.as_str());
        self
    }

    pub fn save(&self, host: &impl Host) -> Result<()> {
        let beside = arrival_path(self.site.id);
        let mut record = self.clone();
        match record.site.arrival.take() {
            Some(arrival) if arrival != Arrival::Direct => host.save(&beside, &serde_json::to_vec(&arrival)?)?,
            _ if host.config(&beside)?.is_some() => host.install(&beside, None)?,
            _ => {}
        }
        let beside = horizon_path(self.site.id);
        let (owner, there) = (&self.site.owner, host.config(&beside)?);
        match std::mem::take(&mut record.site.horizon) {
            true if there.as_ref() != Some(owner) => host.save(&beside, owner.as_bytes())?,
            false if there.is_some() => host.install(&beside, None)?,
            _ => {}
        }
        host.save(&path(self.site.id), &serde_json::to_vec(&record)?)
    }
}

/// Whether this is the file that Sokmo wrote. A pool can have lost the name of a file since: see
/// [`crate::protection::files::ready`].
fn same(known: &str, text: &str) -> bool {
    known == text || uploads::without(known) == text
}

pub fn path(id: u64) -> String {
    format!("{DIR}/{id}.json")
}

pub fn creating(id: u64) -> String {
    format!("{DIR}/{id}.creating")
}

pub fn removing(id: u64) -> String {
    format!("{DIR}/{id}.removing")
}

/// The record can already be gone while the last step of removal still waits.
pub fn removal(host: &impl Host, id: u64, owner: Option<&str>) -> Result<SiteRemoval> {
    ensure!(owner.is_some(), "Name the owner");
    host.check_directory("/var/lib/sokmo")?;
    host.check_directory(DIR)?;
    let record = one(host, id)?;
    crate::same_owner(host, record.as_slice(), id, owner)?;
    Ok(SiteRemoval {
        begun: host.exists(&removing(id))?,
        registered: record.is_some(),
    })
}

/// A change of PHP version that has begun. See [`crate::change`].
pub fn changing(id: u64) -> String {
    format!("{DIR}/{id}.changing")
}

/// PHP may have loaded something else than the disk has. See [`crate::protection::files::owes_reload`].
pub fn unloaded(id: u64) -> String {
    format!("{DIR}/{id}.unloaded")
}

/// The releases that the running PHP was given since its last reload. See [`crate::change::handover`].
pub fn given(id: u64) -> String {
    format!("{DIR}/{id}.given")
}

/// The Redis of the site, when it has one. See [`crate::redis`].
pub fn redis_path(id: u64) -> String {
    format!("{DIR}/{id}.redis")
}

/// Until when a deploy may be between two of its commands, in seconds since 1970.
pub fn deploying(id: u64) -> String {
    format!("{DIR}/{id}.deploying")
}

pub fn account_marker(user: &str) -> String {
    if user.starts_with("site_") {
        format!("/var/lib/sokmo/{user}")
    } else {
        format!("/var/lib/sokmo/account.{user}")
    }
}

/// The panel version of the site's SSH key list the helper applied last.
pub fn keys_version_path(id: u64) -> String {
    format!("{DIR}/{id}.keys-version")
}

/// When the site was set up here, in seconds since 1970. A file of its own, because an older agent has to
/// read the record. Older sites have none.
pub fn began_path(id: u64) -> String {
    format!("{DIR}/{id}.began")
}

/// How the visitors of the site arrive, when not straight. A file of its own for the same reason: one
/// record that an older agent refuses would stop its work on every site of the server.
pub fn arrival_path(id: u64) -> String {
    format!("{DIR}/{id}.arrival")
}

/// The owner of the site when it has Horizon. A file of its own, also for that reason.
pub fn horizon_path(id: u64) -> String {
    format!("{DIR}/{id}.horizon")
}

pub fn began(host: &impl Host, id: u64) -> Result<Option<u64>> {
    Ok(host.config(&began_path(id))?.and_then(|text| text.trim().parse().ok()))
}

/// Takes away what a command left when it was killed while it wrote a file here.
pub fn tidy(dir: &Path) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let old = |meta: fs::Metadata| {
            // A younger one may be in use: writing takes no lock.
            meta.is_file()
                && meta
                    .modified()
                    .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > UNFINISHED))
        };
        if entry.file_name().to_string_lossy().starts_with(".tmp") && entry.metadata().is_ok_and(old) {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

/// The record of one site, for whoever has its lock and reads it once more.
pub fn one(host: &impl Host, id: u64) -> Result<Option<Record>> {
    let beside = host.config(&arrival_path(id))?;
    let Some(text) = host.config(&path(id))? else {
        return Ok(None);
    };
    let record = Record::decode(&text, beside.as_deref())?;
    let record = record.with_horizon(host.config(&horizon_path(id))?.as_deref());
    ensure!(record.site.id == id, "Invalid registry entry {}", path(id));
    Ok(Some(record))
}

pub fn load() -> Result<Vec<Record>> {
    entries(DIR.as_ref(), read)?
        .into_iter()
        .map(|(_, record)| record)
        .collect()
}

/// The name of each entry, and what is in it.
pub fn entries(dir: &Path, read: impl Fn(&str) -> Result<Option<String>>) -> Result<Vec<(String, Result<Record>)>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir)? {
        let file = entry?.path();
        if file.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let record = (|| {
            let name = file.to_str().context("bad registry path")?;
            let arrival = read(file.with_extension("arrival").to_str().context("bad registry path")?)?;
            let horizon = read(file.with_extension("horizon").to_str().context("bad registry path")?)?;
            let record = Record::decode(&read(name)?.context("missing registry entry")?, arrival.as_deref())?;
            let record = record.with_horizon(horizon.as_deref());
            ensure!(
                file == dir.join(format!("{}.json", record.site.id))
                    && fs::symlink_metadata(name)?.mode() & 0o7777 == 0o600,
                "Invalid registry entry {name}"
            );
            Ok(record)
        })();
        entries.push((file.to_string_lossy().into_owned(), record));
    }
    Ok(entries)
}

pub fn validate(spec: &SiteSpec, records: &[Record], panel_port: Option<u16>) -> Result<SiteTarget> {
    let site = spec.target()?;
    ensure!(Some(site.port) != panel_port, "Port reserved by the panel");
    let names = site.hostnames();
    let old = records.iter().find(|record| record.site.id == spec.id);
    if old.is_none() {
        sokmo_engine::agent::validate_port(site.port)?;
        if let Some(owner) = &spec.share_with {
            ensure!(
                records.iter().any(|r| r.site.owner == *owner && r.user == site.user),
                "No registered site for this shared user"
            );
        } else {
            ensure!(!records.iter().any(|r| r.user == site.user), "User already registered");
            ensure!(
                !site.user.starts_with("site_") || site.user == format!("site_{}", spec.id),
                "Wrong legacy user"
            );
        }
    }
    ensure!(
        spec.share_with.is_none() || site.database != site.user,
        "Shared sites require a separate role"
    );
    for other in records {
        let bound = &other.site;
        if spec.id == bound.id {
            ensure!(
                spec.slug == bound.slug
                    && spec.owner == bound.owner
                    && site.user == other.user
                    && site.database == bound.database_name()
                    && spec.share_with == bound.share_with,
                "Site identity changed"
            );
            ensure!(
                site.php.is_some() == bound.php.is_some(),
                "The kind of a site cannot change"
            );
            ensure!(
                site.php == bound.php,
                "The PHP version of a site changes only with a job, which tries the new one first"
            );
        } else {
            ensure!(
                site.database != bound.database_name()
                    && (site.user == other.user || (site.database != other.user && site.user != bound.database_name()))
                    && (site.user != other.user || old.is_none_or(|r| r.uid == other.uid))
                    && spec.slug != bound.slug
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

pub fn render(host: &impl Host, site: &SiteTarget) -> Result<SiteFiles> {
    let web_server = web_server(host)?;
    let known = one(host, site.id)?;
    // While the settings cannot be read, the file that works is the right one.
    let (protection, kept) = match crate::protection::saved(host, web_server, site.id, site.slug())? {
        Ok(protection) => (protection, None),
        Err(_) => (
            crate::protection::unread(host, site.id, site.slug())?,
            Some((
                host.config(&web_server.site_path(site.slug()))?,
                known
                    .as_ref()
                    .and_then(|record| crate::protection::files::last_good(host, record)),
            )),
        ),
    };
    let site = &SiteTarget {
        protection,
        ..site.clone()
    };
    let pool = match site.php {
        Some(_) => {
            let others = host.records()?;
            let others = others.iter().filter(|r| r.site.php.is_some() && r.site.id != site.id);
            let (other, redis) = (crate::database::other(host)?, crate::redis::kept_free(host)?);
            let room = PhpRoom::beside_redis(Tuning::memory(host)?, other, redis);
            Some(room.pool(others.count() as u64 + 1))
        }
        None => None,
    };
    let mut files = templates(web_server).render(site, WORKER_STOP_SECS, pool)?;
    if let Some((front, check)) = kept {
        if let Some(front) = front {
            files.site.contents = front;
        }
        let file = files.php.as_mut().and_then(|php| php.uploads.as_mut());
        if let (Some(file), Some(check)) = (file, check) {
            file.contents = check;
        }
    }
    if let Some(php) = &mut files.php {
        let (text, next) = (&php.pool.contents, php.uploads.as_ref());
        php.pool.contents = crate::protection::files::pool(host, known.as_ref(), site.slug(), text, next)?;
    }
    Ok(files)
}

/// The same for whoever writes them now. What PHP loads before each request comes first, or the pool would not
/// name it.
pub fn render_to_write(host: &impl Host, site: &SiteTarget, known: Option<&Record>) -> Result<SiteFiles> {
    let files = render(host, site)?;
    let Some(file) = files.php.as_ref().and_then(|php| php.uploads.as_ref()) else {
        return Ok(files);
    };
    crate::protection::files::place(host, site.slug(), file, known)?;
    render(host, site)
}

fn templates(web_server: WebServer) -> SiteTemplates {
    let [site, php_site] = match web_server {
        WebServer::Caddy => [
            include_str!("../../../ops/templates/Caddyfile.site"),
            include_str!("../../../ops/templates/Caddyfile.php"),
        ],
        WebServer::Nginx => [
            include_str!("../../../ops/templates/nginx-site.conf"),
            include_str!("../../../ops/templates/nginx-php.conf"),
        ],
    };
    SiteTemplates {
        web_server,
        web: include_str!("../../../ops/templates/site-web.service").into(),
        worker: include_str!("../../../ops/templates/site-worker.service").into(),
        scheduler: include_str!("../../../ops/templates/site-scheduler.service").into(),
        timer: include_str!("../../../ops/templates/site-scheduler.timer").into(),
        site: site.into(),
        php_web: include_str!("../../../ops/templates/site-php-web.service").into(),
        php_socket: include_str!("../../../ops/templates/site-php-web.socket").into(),
        php_pool: include_str!("../../../ops/templates/site-php-web.conf").into(),
        php_site: php_site.into(),
        hold_socket: include_str!("../../../ops/templates/site-hold.socket").into(),
        hold_service: include_str!("../../../ops/templates/site-hold.service").into(),
    }
}

// The root bootstrap authorizes imports. The agent cannot claim a pre-existing
// account by guessing its name, even if it already has a matching home.
pub fn import_allowed(spec: &SiteSpec) -> Result<bool> {
    let list = read("/var/lib/sokmo/imports")?.unwrap_or_default();
    Ok(list.lines().any(|line| line == format!("{}:{}", spec.id, spec.owner)))
}

pub fn check_parents() -> Result<()> {
    let host = crate::host::System;
    let [config, sites] = web_server(&host)?.folders();
    for dir in ["/home", "/etc/systemd/system", config, sites, "/etc/cron.d"] {
        host.check_directory(dir)?;
    }
    Ok(())
}

pub fn all(files: &SiteFiles) -> Vec<&SiteFile> {
    let mut all = units(files);
    all.push(&files.site);
    all
}

/// Everything in /etc/systemd/system.
pub fn units(files: &SiteFiles) -> Vec<&SiteFile> {
    // First what PHP answers nothing without. The others name it.
    let mut units: Vec<_> = files.php.iter().filter_map(|php| php.uploads.as_ref()).collect();
    units.extend([&files.web, &files.worker, &files.scheduler, &files.timer]);
    if let Some(php) = &files.php {
        units.extend([&php.socket, &php.pool]);
    }
    if let Some(hold) = &files.hold {
        units.extend([&hold.socket, &hold.service]);
    }
    units
}

// 0.4.0 did not store its renderings, and knew only Caddy. Keep its files frozen for in-place upgrades.
pub fn previous(site: &SiteTarget) -> Result<SiteFiles> {
    let mut files = before_the_longer_wait(site)?;
    // Redirects had no header.
    files.site.contents = files.site.contents.replace("\theader Cache-Control no-cache\n", "");
    Ok(files)
}

/// The two units of 0.4.0, and the file for Caddy as it was up to 0.16.0. A panel over SSH as root wrote that
/// one without a record too.
pub fn before_the_longer_wait(site: &SiteTarget) -> Result<SiteFiles> {
    Ok(SiteTemplates {
        web: include_str!("legacy/site-web.service").into(),
        worker: include_str!("legacy/site-worker.service").into(),
        site: include_str!("legacy/Caddyfile.site").into(),
        ..templates(WebServer::Caddy)
    }
    .render(site, WORKER_STOP_SECS, None)?)
}

/// The web service and the workers of a site without PHP, as they were up to 0.15.0. A panel over SSH
/// as root wrote them without a record. The next change of these templates needs that text as a file.
fn without_condition(site: &SiteTarget, files: &SiteFiles, path: &str) -> Option<String> {
    let units = site.php.is_none().then_some([&files.web, &files.worker])?;
    let unit = units.into_iter().find(|file| file.path == path)?;
    let added = |line: &&str| {
        line.starts_with("ConditionPathExists=") || *line == "# Without a release there is nothing to start.\n"
    };
    Some(
        unit.contents
            .split_inclusive('\n')
            .filter(|line| !added(line))
            .collect(),
    )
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
    // PHP sites came later.
    let old = match site.php {
        None => vec![previous(site)?, before_the_longer_wait(site)?],
        Some(_) => Vec::new(),
    };
    let old: Vec<_> = old.iter().flat_map(all).collect();
    let mut current = legacy.is_none();
    let mut installed = legacy.is_none();
    let mut pre_timer = legacy.is_some();
    for file in all(files) {
        // It is put back wherever it is missing or another one, and that stops nobody.
        if file.path == uploads::file_path(site.slug()) {
            continue;
        }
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
        let previous = old.iter().any(|f| f.path == file.path && f.contents == text);
        let managed = match access {
            Access::Create => false,
            Access::Registered(record) => {
                // Accept one complete generation, never a mix of old and new files.
                current &= text == file.contents;
                installed &= record.installed.get(&file.path).is_some_and(|known| same(known, &text));
                pre_timer &= record.installed.is_empty() && !timer_file && previous;
                current || installed || pre_timer
            }
            Access::Import => {
                text == file.contents || previous || without_condition(site, files, &file.path) == Some(text)
            }
            Access::Update(record, next) => {
                text == file.contents
                    || record.wrote(&file.path, &text)
                    // An import that was cut off after its first save.
                    || (record.installed.is_empty()
                        && (previous || without_condition(site, files, &file.path).as_ref() == Some(&text)))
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
    names.extend(site.socket_unit());
    if files.hold.is_some() {
        names.extend([site.hold_socket(), site.hold_unit()]);
    }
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

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    #[test]
    fn only_old_unfinished_files_are_taken_away() {
        let dir = tempfile::tempdir().unwrap();
        for (name, age) in [
            (".tmpOld123", 61),
            (".tmpNew123", 5),
            ("1.json", 900),
            ("1.changing", 900),
        ] {
            let file = fs::File::create(dir.path().join(name)).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
        }
        fs::create_dir(dir.path().join(".tmpFolder")).unwrap();
        tidy(dir.path()).unwrap();
        let mut left: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, [".tmpFolder", ".tmpNew123", "1.changing", "1.json"]);
    }
}
