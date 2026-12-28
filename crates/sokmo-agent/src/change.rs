//! Moves a live PHP site to another PHP version or gives it other settings or extensions, as a job.
//!
//! A second PHP-FPM shows first that the live release works like that. Then the files are written, and
//! the old ones come back if anything fails. The site's record changes last. Until then a marker beside
//! it says what comes, so whoever comes next after a crash can put the site back: the end of the job, the next command for the site, `configure`, or the next start of the
//! server.
//!
//! The change holds a lock of its own for the site. Commands that change the site refuse while it is
//! held, and other sites wait for nothing.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::job::{JobProblem, JobStep, OldPhp};
use sokmo_engine::laravel_php::{self, ReleaseTask};
use sokmo_engine::php::PhpVersion;
use sokmo_engine::php::extensions::{Extension, PhpExtensions};
use sokmo_engine::php::jobs;
use sokmo_engine::php::settings::PhpSettings;
use sokmo_engine::{SiteFiles, SiteTarget};

use crate::fastcgi::Page;
use crate::host::{self, Host, Lock, site_locks};
use crate::php::{self, Php, extensions};
use crate::protection::files;
use crate::registry::{self, Record};
use crate::{SYSTEMCTL, release, systemctl};

pub mod handover;
pub mod trial;

const SYSTEMD_RUN: &str = "/usr/bin/systemd-run";

/// How often the live site must answer in a row, the pause between, and for how long to try. The
/// same as in a deploy.
const PASSES: u32 = 3;
const PAUSE: Duration = Duration::from_secs(2);
const PATIENCE: Duration = Duration::from_secs(30);
const ANSWER: Duration = Duration::from_secs(10);

/// How long a deploy may be silent between two of its commands. Its health check takes up to 30 s.
pub const BETWEEN_COMMANDS: Duration = Duration::from_secs(120);
/// After a reload (or once PHP goes on without one) or a failed task a deploy is over, or it goes back to the
/// release before. A rollback checks the health only after the reload.
pub const LAST_COMMAND: Duration = Duration::from_secs(40);

const REPAIR_NAME: &str = "sokmo-php-repair.service";
const REPAIR_PATH: &str = "/etc/systemd/system/sokmo-php-repair.service";
const REPAIR: &str = "# Managed by the sokmo-agent package.
[Unit]
Description=Put back a site whose change of PHP was cut off
ConditionPathExistsGlob=/var/lib/sokmo/sites/*.changing

[Service]
Type=oneshot
ExecStart=/usr/sbin/sokmo-agent php repair
StandardInput=null
TimeoutStartSec=15min

[Install]
WantedBy=multi-user.target
";

/// Written before the first unit file changes, removed when the site is whole again. A PHP version
/// that is named here counts as used, like one in a record.
#[derive(Clone, Copy, Serialize, Deserialize)]
struct Marker {
    php: PhpVersion,
    /// Absent, the settings stay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    settings: Option<PhpSettings>,
    /// Absent, the extensions stay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    extensions: Option<Chosen>,
    /// The ones that are held back afterwards. Absent, they stay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    held: Option<PhpExtensions>,
}

/// Extensions, and when the temporary ones among them end, in seconds since 1970.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chosen {
    pub on: PhpExtensions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
}

impl Marker {
    fn done(&self, record: &Record) -> bool {
        record.site.php == Some(self.php)
            && self
                .settings
                .is_none_or(|settings| settings == record.site.php_settings)
            && self.extensions.is_none_or(|chosen| chosen == Chosen::of(record))
            && self.held.is_none_or(|held| held == record.site.php_extensions_held)
    }

    /// Whether only the end of the temporary ones moves, which no process reads.
    fn only_time(mut self, record: &Record) -> bool {
        let Some(chosen) = &mut self.extensions else {
            return false;
        };
        let moves = chosen.until != record.site.php_extensions_until;
        chosen.until = record.site.php_extensions_until;
        moves && self.done(record)
    }

    /// Whether only background work gets another value. No web page reads it, so there is nothing to try
    /// and the web part goes on.
    fn only_jobs(mut self, record: &Record) -> bool {
        let Some(settings) = &mut self.settings else {
            return false;
        };
        let moves = settings.job_memory != record.site.php_settings.job_memory;
        settings.job_memory = record.site.php_settings.job_memory;
        moves && self.done(record)
    }

    /// Whether workers have to start again. The other settings are only for web pages.
    fn moves_workers(&self, record: &Record) -> bool {
        record.site.php != Some(self.php)
            || self
                .extensions
                .is_some_and(|chosen| chosen.on != record.site.php_extensions)
            || self.held.is_some_and(|held| held != record.site.php_extensions_held)
            || self
                .settings
                .is_some_and(|settings| settings.job_memory != record.site.php_settings.job_memory)
    }
}

impl Chosen {
    fn of(record: &Record) -> Self {
        Self {
            on: record.site.php_extensions,
            until: record.site.php_extensions_until,
        }
    }
}

pub struct Wanted<'a> {
    pub site: u64,
    pub owner: &'a str,
    pub version: PhpVersion,
    /// `None` keeps the ones the site has.
    pub settings: Option<PhpSettings>,
    /// `None` keeps the ones the site has. Without a time, the time that the site has stays too.
    pub extensions: Option<Chosen>,
    /// Those that PHP does not load, to try them again. All else stays as it is.
    pub again: PhpExtensions,
    pub health_path: &'a str,
}

impl Wanted<'_> {
    fn marker(&self, record: &Record) -> Marker {
        let until = |chosen: Chosen| {
            let until = chosen.until.or(record.site.php_extensions_until);
            until.filter(|_| chosen.on.temporary())
        };
        Marker {
            php: self.version,
            settings: self.settings,
            extensions: self.extensions.map(|chosen| Chosen {
                on: chosen.on,
                until: until(chosen),
            }),
            held: self.held(record),
        }
    }

    /// A choice keeps those that are held back and that it still has. Another version tries all of them.
    fn held(&self, record: &Record) -> Option<PhpExtensions> {
        let held = record.site.php_extensions_held;
        let on = self.extensions.map_or(record.site.php_extensions, |chosen| chosen.on);
        let next = if record.site.php == Some(self.version) {
            held.without(self.retried(record)).within(on)
        } else {
            PhpExtensions::none()
        };
        (next != held).then_some(next)
    }

    /// Those that are held back and come back: also what they need, and what needs them.
    fn retried(&self, record: &Record) -> PhpExtensions {
        let held = record.site.php_extensions_held;
        self.again.with_needs().with_users(held).within(held)
    }
}

/// What the health page answered before a change.
#[derive(Clone, Copy, PartialEq)]
enum Before {
    Well,
    /// Only a retry goes on then: a missing extension can be the reason.
    Badly(Option<u16>),
}

impl Before {
    /// Whether the site is at least as good as it was.
    fn allows(self, status: Option<u16>) -> bool {
        status == Some(200)
            || match self {
                Self::Well => false,
                Self::Badly(None) => status.is_some(),
                Self::Badly(before) => status == before,
            }
    }
}

/// What a change reports on its way.
pub enum Told {
    Step(JobStep),
    Missing(Vec<String>),
    Health(Option<u16>),
    OldPhp(OldPhp),
}

type Tell<'a> = &'a mut dyn FnMut(Told) -> Result<()>;

/// After a server restart in the middle of a change, no job is there to put the site back.
pub fn configure(host: &impl Host) -> Result<()> {
    crate::system::install_files(host, [(REPAIR_PATH, Some(REPAIR))], |changed| {
        if changed {
            host.exec(SYSTEMCTL, &["daemon-reload"])?;
        }
        // Only for the next start of the server. Right now a change can be going on.
        if changed || !crate::system::enabled(host, REPAIR_NAME)? {
            host.exec(SYSTEMCTL, &["enable", REPAIR_NAME])?;
        }
        Ok(())
    })
}

/// The file through which the units for background work give PHP their limit, when these have one.
/// Without it they would run without a limit, and nobody would know.
pub fn offer_job_memory(host: &impl Host, files: &SiteFiles) -> Result<()> {
    if !files.worker.contents.contains(jobs::FOLDER) || host.config(jobs::FILE)?.as_deref() == Some(jobs::INI) {
        return Ok(());
    }
    // Workers of every site read it, whatever the umask is.
    host.exec("/usr/bin/install", &["-d", "-m", "0755", jobs::FOLDER])?;
    host.install(jobs::FILE, Some(jobs::INI))
}

/// What can be refused at once. It changes nothing and waits for nothing.
pub fn check(host: &impl Host, wanted: &Wanted) -> Result<()> {
    find(host, wanted)?;
    let needed = match wanted.again.is_empty() {
        true => wanted_extensions(host, wanted)?,
        false => wanted.again,
    };
    let missing = extensions::unavailable(host, wanted.version, needed)?;
    ensure!(
        missing.is_empty(),
        "The server cannot install {} for PHP {}. Nothing was changed",
        missing.join(", "),
        wanted.version
    );
    Ok(())
}

/// The extensions whose packages the change needs: all that the site has afterwards, or those that it
/// tries again.
pub fn wanted_extensions(host: &impl Host, wanted: &Wanted) -> Result<PhpExtensions> {
    let records = host.records()?;
    let record = records.iter().find(|record| record.site.id == wanted.site);
    if !wanted.again.is_empty() {
        return Ok(record.map(|record| wanted.retried(record)).unwrap_or_default());
    }
    Ok(match wanted.extensions {
        Some(chosen) => chosen.on,
        None => record.map(|record| record.site.php_extensions).unwrap_or_default(),
    })
}

fn find(host: &impl Host, wanted: &Wanted) -> Result<(Record, SiteTarget, Option<String>)> {
    let id = wanted.site;
    php::supported(host)?;
    let records = host.records()?;
    let record = records
        .iter()
        .find(|r| r.site.id == id && r.site.owner == wanted.owner)
        .context("This server has no such site")?;
    let now = record.site.php.context("Only a Laravel PHP site has a PHP version")?;
    let marker = wanted.marker(record);
    if !wanted.again.is_empty() {
        let same = Marker { held: None, ..marker };
        ensure!(
            same.done(record) && wanted.again.without(record.site.php_extensions).is_empty(),
            JobProblem::SiteChanged
        );
    }
    ensure!(
        !marker.done(record) || !wanted.again.is_empty(),
        "This site already runs PHP {now} with these settings"
    );
    ensure!(
        !marker
            .extensions
            .is_some_and(|chosen| chosen.on.temporary() && chosen.until.is_none()),
        "Xdebug and PCOV need a time after which they end"
    );
    let (_, site, _, _) = crate::registered(host, &records, id)?;
    crate::protection::check(host, &site)?;
    ensure!(!busy(host, &site)?, JobProblem::SiteBusy);
    let folder = release::live(host, &site)?;
    // The first deploy can need an extension, and there is nothing yet that a change could break.
    ensure!(
        folder.is_some() || (wanted.version == now && wanted.settings.is_none()),
        "This site has no live release yet. Deploy it first"
    );
    Ok((record.clone(), site, folder))
}

/// Whether a release task runs, or a deploy is between two of its commands.
pub fn busy(host: &impl Host, site: &SiteTarget) -> Result<bool> {
    Ok(deploying(host, site.id)? || release::runs(host, site)?)
}

fn deploying(host: &impl Host, id: u64) -> Result<bool> {
    let until = host
        .config(&registry::deploying(id))?
        .and_then(|text| text.trim().parse().ok())
        .map(Duration::from_secs);
    let now = now();
    // A clock that was set back must not keep the site busy for days.
    Ok(until.is_some_and(|until| until > now && until - now < Duration::from_secs(60 * 60)))
}

/// A deploy is many commands, and its switch does not go through the agent. So each command says how
/// long the next one may take to come.
pub fn deploy_goes_on(host: &impl Host, id: u64, silent: Duration) -> Result<()> {
    // A task ends without the locks, and its site can be gone by then.
    if !host.exists(&registry::path(id))? {
        return Ok(());
    }
    let until = now() + silent;
    host.save(&registry::deploying(id), until.as_secs().to_string().as_bytes())
}

/// Runs a unit command. Only a deploy that goes on when it starts goes on after it: a restart alone
/// does not begin one, and a slow restart does not end one.
pub fn with_unit(host: &impl Host, id: u64, verb: &str, kind: &str, run: impl FnOnce() -> Result<()>) -> Result<()> {
    let goes_on = deploying(host, id)?;
    let done = run();
    if goes_on {
        let last = matches!((verb, kind), ("reload" | "refresh", "web"));
        // What the command said matters more.
        let _ = deploy_goes_on(host, id, if last { LAST_COMMAND } else { BETWEEN_COMMANDS });
    }
    done
}

/// The files that a begun change writes. During one, or after a crash, a site can have some of each.
pub fn pending(host: &impl Host, record: &Record) -> Result<Option<SiteFiles>> {
    if record.site.php.is_none() {
        return Ok(None);
    }
    marker(host, record.site.id)?
        .map(|marker| Ok(on(host, record, marker)?.1))
        .transpose()
}

/// The site as its record says, and as it is after a change that has begun, each with the extensions
/// that are held back.
pub fn possible(host: &impl Host, record: &Record) -> Result<Vec<(SiteTarget, PhpExtensions)>> {
    let mut sites = vec![(record.site.target()?, record.site.php_extensions_held)];
    if let Some(marker) = marker(host, record.site.id)? {
        let next = after(record, marker).site;
        sites.push((next.target()?, next.php_extensions_held));
    }
    Ok(sites)
}

fn marker(host: &impl Host, id: u64) -> Result<Option<Marker>> {
    host.config(&registry::changing(id))?
        .map(|text| serde_json::from_str(&text).context("Damaged marker of a PHP change"))
        .transpose()
}

/// The site as it is after the change.
fn on(host: &impl Host, record: &Record, marker: Marker) -> Result<(Record, SiteFiles)> {
    let mut next = after(record, marker);
    let mut files = registry::render(host, &next.site.target()?)?;
    // The web part goes on, so a pool that still has to follow in `share_memory` stays as PHP knows it.
    if marker.only_jobs(record)
        && let Some(php) = &mut files.php
        && let Some(live) = record.installed.get(&php.pool.path)
    {
        php.pool.contents = files::pool(host, Some(record), &record.site.slug, live, php.uploads.as_ref())?;
    }
    next.remember(&files, record);
    Ok((next, files))
}

fn after(record: &Record, marker: Marker) -> Record {
    let mut next = record.clone();
    next.site.php = Some(marker.php);
    if let Some(settings) = marker.settings {
        next.site.php_settings = settings;
    }
    if let Some(chosen) = marker.extensions {
        next.site.php_extensions = chosen.on;
        next.site.php_extensions_until = chosen.until;
    }
    if let Some(held) = marker.held {
        next.site.php_extensions_held = held;
    }
    next
}

/// No change of this site can begin or go on while the caller keeps the lock.
pub fn hold(host: &impl Host, record: &Record) -> Result<Option<Lock>> {
    if record.site.php.is_none() {
        return Ok(None);
    }
    try_hold(host, record.site.id)?
        .context("The PHP of this site is being changed. Try again in a few minutes.")
        .map(Some)
}

fn try_hold(host: &impl Host, id: u64) -> Result<Option<Lock>> {
    host::try_lock(host.lock_dir().join(format!("sokmo-php-change-{id}.lock")))
}

/// There while PHP sites still have to follow in [`share_memory`].
const LEFT: &str = "/var/lib/sokmo/php-memory-left";

/// Before a PHP site comes or goes or a database program is ready, so that a cut right after it leaves
/// the work to [`share_left`].
pub fn will_share(host: &impl Host) -> Result<()> {
    host.save(LEFT, b"")
}

/// How a PHP site keeps its processes depends on how many of them the server has. So this follows
/// after a site came or went. It only reloads, so requests of up to 10 seconds finish. The caller's `own`
/// new site is right already, and the caller has its lock.
pub fn share_memory(host: &impl Host, own: Option<u64>) -> Result<()> {
    let (mut failed, mut left) = (Vec::new(), false);
    for record in host.records()?.iter().filter(|record| record.site.php.is_some()) {
        let id = record.site.id;
        if own == Some(id) || host.exists(&registry::removing(id))? {
            continue;
        }
        // While its PHP changes or its units restart, a site keeps what it has, and `share_left` does it
        // later.
        let (Some(_own), Some(_hold)) = (host::try_own_lock(host, id)?, try_hold(host, id)?) else {
            left = true;
            continue;
        };
        if host.exists(&registry::changing(id))? {
            left = true;
            continue;
        }
        if let Err(error) = share_with(host, record) {
            failed.push(format!("site {id}: {error:#}"));
        }
    }
    if left || !failed.is_empty() {
        will_share(host)?;
    } else if host.exists(LEFT)? {
        host.install(LEFT, None)?;
    }
    ensure!(failed.is_empty(), "Not changed: {}", failed.join("; "));
    Ok(())
}

/// The sites that did not follow in [`share_memory`]. The count of every five minutes comes here.
pub fn share_left(host: &impl Host) -> Result<()> {
    if !host.exists(LEFT)? {
        return Ok(());
    }
    let _locks = site_locks(host)?;
    share_memory(host, None)
}

/// Writes the pool of a site as it has to be now, and PHP loads it. The caller has the lock of the site.
pub fn share_with(host: &impl Host, record: &Record) -> Result<()> {
    let site = record.site.target()?;
    let pool = registry::render(host, &site)?.php.context("Not a PHP site")?.pool;
    let live = host.config(&pool.path)?.unwrap_or_default();
    if live == pool.contents && !record.coming.contains_key(&pool.path) {
        return Ok(());
    }
    ensure!(
        record.wrote(&pool.path, &live),
        "Unmanaged or modified file {}",
        pool.path
    );
    // As with a whole site: until the pool is loaded, the record knows both.
    let mut updated = record.clone();
    updated.installed.insert(pool.path.clone(), live);
    updated.coming.insert(pool.path.clone(), pool.contents.clone());
    updated.save(host)?;
    crate::system::install_files(host, [(pool.path.as_str(), Some(pool.contents.as_str()))], |_| {
        reload(host, &site)
    })?;
    updated.coming.remove(&pool.path);
    updated.installed.insert(pool.path, pool.contents);
    updated.save(host)
}

/// PHP-FPM reads its pool file again. Requests go on, and a site without a release stays as it is.
pub fn reload(host: &impl Host, site: &SiteTarget) -> Result<()> {
    systemctl(host, &["try-reload-or-restart"], &[site.web_unit()]).map_err(|error| files::why(host, site, error))?;
    files::reloaded(host, site.id);
    Ok(())
}

/// For every command that changes a site: refuses during a change, and first repairs one that was
/// cut off. The caller has the locks for sites, so no change can begin before it is done.
pub fn settle(host: &impl Host, record: &Record) -> Result<()> {
    match hold(host, record)? {
        Some(_hold) => repair(host, record),
        None => Ok(()),
    }
}

/// Repairs every site whose change was cut off.
pub fn repair_all(host: &impl Host) -> Result<()> {
    let mut failed = Vec::new();
    // A site that is removed at this moment would make the whole list unreadable.
    let locks = site_locks(host)?;
    let records = host.records()?;
    drop(locks);
    for record in records.iter().filter(|record| record.site.php.is_some()) {
        let id = record.site.id;
        // A restart of a site can take minutes. Only one that needs a repair waits for it.
        if !host.exists(&registry::changing(id))? && !trial_left(host, &record.site.target()?)? {
            continue;
        }
        let _own = host::own_lock(host, id)?;
        let _locks = site_locks(host)?;
        let Some(_hold) = try_hold(host, id)? else { continue };
        // The command before this one can have changed it.
        let records = host.records()?;
        let Some(record) = records.iter().find(|record| record.site.id == id) else {
            continue;
        };
        if let Err(error) = repair(host, record) {
            failed.push(format!("site {id}: {error:#}"));
        }
    }
    ensure!(failed.is_empty(), "Not repaired: {}", failed.join("; "));
    Ok(())
}

fn repair(host: &impl Host, record: &Record) -> Result<()> {
    // The removal takes everything away by itself.
    if host.exists(&registry::removing(record.site.id))? {
        return Ok(());
    }
    let site = record.site.target()?;
    end_trials(host, &site)?;
    undo(host, record, &site)
}

/// Puts the old files back and restarts the units. Does nothing without a marker.
fn undo(host: &impl Host, record: &Record, site: &SiteTarget) -> Result<()> {
    let Some(marker) = marker(host, site.id)? else {
        return Ok(());
    };
    let mut restarted = Ok(());
    // Otherwise only the end was cut off, after the record was saved.
    if !marker.done(record) {
        let files = registry::render(host, site)?;
        if marker.settings.is_some() {
            let old = record.installed.get(&files.site.path).unwrap_or(&files.site.contents);
            host.install(&files.site.path, Some(old))?;
            // Always, because a repair can be cut off right before. When somebody broke another part of
            // the web server's configuration, it goes on with what it has.
            let _ = crate::reload_web_server(host, files.web_server);
        }
        let check = sokmo_engine::uploads::file_path(site.slug());
        for file in registry::units(&files) {
            // The way back does not wait for it, and it can be a file of somebody else.
            if file.path == check {
                files::put_back(host, record);
                continue;
            }
            // Another version of the agent may have written them.
            let old = record.installed.get(&file.path).unwrap_or(&file.contents);
            // The pool comes later, and names the check only when it is there.
            let old = &files::pool(host, Some(record), site.slug(), old, None)?;
            if host.config(&file.path)?.as_ref() != Some(old) {
                host.install(&file.path, Some(old))?;
            }
        }
        if marker.held.is_some() {
            extensions::link(host, site, record.site.php_extensions_held)?;
        }
        host.exec(SYSTEMCTL, &["daemon-reload"])?;
        let verb = restart(release::live(host, site).is_ok_and(|folder| folder.is_none()));
        if !marker.only_jobs(record) {
            restarted = systemctl(host, &[verb], &[site.web_unit()]);
        }
        if marker.moves_workers(record) {
            // They finish their jobs first, and nobody has to wait for that.
            restarted = restarted.and(systemctl(host, &["--no-block", verb], &site.worker_units()));
        }
    }
    // Also after a failed restart, which systemd tries again. The files are back, and a marker that
    // stays would block every later command of the site.
    host.install(&registry::changing(site.id), None)?;
    restarted
}

/// Without a release, a unit that does not run has nothing to start.
fn restart(empty: bool) -> &'static str {
    if empty { "try-restart" } else { "restart" }
}

/// Takes the temporary extensions away from a site when their time is over. There is no trial: the site
/// ran without them before, and nothing may keep them on.
pub fn end_temporary(host: &impl Host, id: u64) -> Result<()> {
    // The next minute tries again.
    let Some(_own) = host::try_own_lock(host, id)? else {
        return Ok(());
    };
    let _locks = site_locks(host)?;
    let Some(_hold) = try_hold(host, id)? else {
        return Ok(());
    };
    let records = host.records()?;
    let Some(record) = records.iter().find(|record| record.site.id == id) else {
        return Ok(());
    };
    if host.exists(&registry::removing(id))? {
        return Ok(());
    }
    repair(host, record)?;
    let (record, site, _, _) = crate::registered(host, &records, id)?;
    // A deploy checks its release soon. The next minute tries again.
    if busy(host, &site)? {
        return Ok(());
    }
    let (lasting, held) = (record.site.php_extensions.lasting(), record.site.php_extensions_held);
    let marker = Marker {
        php: record.site.php.context("Not a PHP site")?,
        settings: None,
        extensions: Some(Chosen {
            on: lasting,
            until: None,
        }),
        held: (held.within(lasting) != held).then_some(held.within(lasting)),
    };
    let (next, files) = on(host, record, marker)?;
    extensions::link(host, &next.site.target()?, next.site.php_extensions_held)?;
    write(host, id, marker, &files)?;
    // PHP-FPM ends its requests first, and visitors wait on the socket.
    let restarted = systemctl(host, &["try-restart"], &[site.web_unit()]).and(systemctl(
        host,
        &["--no-block", "try-restart"],
        &site.worker_units(),
    ));
    next.save(host)?;
    let _ = host.install(&registry::changing(id), None);
    restarted
}

/// The marker, then every unit that differs.
fn write(host: &impl Host, id: u64, marker: Marker, files: &SiteFiles) -> Result<()> {
    offer_job_memory(host, files)?;
    host.save(&registry::changing(id), &serde_json::to_vec(&marker)?)?;
    let left_out = files::left_out(files);
    let mut units = registry::units(files);
    units.retain(|file| Some(file.path.as_str()) != left_out);
    for file in units {
        if host.config(&file.path)?.as_ref() != Some(&file.contents) {
            host.install(&file.path, Some(&file.contents))?;
        }
    }
    host.exec(SYSTEMCTL, &["daemon-reload"])?;
    Ok(())
}

/// Whether the server is shutting down. Then nothing starts any more, which says nothing about a site.
pub fn server_stops(host: &impl Host) -> bool {
    // Its exit code says only whether every unit runs.
    host.run(SYSTEMCTL, &["is-system-running"], &[], &[0, 1])
        .is_ok_and(|state| state.trim() == "stopping")
}

/// Takes away what a change and a deploy keep, when the site itself goes away.
pub fn forget(host: &impl Host, site: &SiteTarget) -> Result<()> {
    extensions::forget(host, site)?;
    host.install(&pool_path(&trial_name(site)), None)?;
    host.install(&pool_path(&old_trial_name(site)), None)?;
    host.install(&registry::changing(site.id), None)?;
    files::reloaded(host, site.id);
    host.install(&registry::given(site.id), None)?;
    host.install(&registry::deploying(site.id), None)
}

/// What the services, the files and the folder of a trial begin with. No site can have `_` in its name,
/// so none of them is ever the service of another site.
fn trial_name(site: &SiteTarget) -> String {
    format!("{}_trial", site.slug())
}

/// The name up to agent 0.15.0, for a trial that was cut off.
fn old_trial_name(site: &SiteTarget) -> String {
    format!("{}-trial", site.slug())
}

fn pool_path(trial: &str) -> String {
    format!("/run/{trial}.conf")
}

/// Whether a trial was cut off, also one of agent 0.15.0.
fn trial_left(host: &impl Host, site: &SiteTarget) -> Result<bool> {
    Ok(host.exists(&pool_path(&trial_name(site)))? || host.exists(&pool_path(&old_trial_name(site)))?)
}

fn trial_socket(site: &SiteTarget) -> String {
    format!("/run/{}/web.sock", trial_name(site))
}

/// Ends what a cut left. Without its pool file, a service with such a name is not from Sokmo.
pub fn end_trials(host: &impl Host, site: &SiteTarget) -> Result<()> {
    for name in [trial_name(site), old_trial_name(site)] {
        if host.exists(&pool_path(&name))? {
            end_trial(host, &name)?;
        }
    }
    Ok(())
}

fn end_trial(host: &impl Host, trial: &str) -> Result<()> {
    let unit = format!("{trial}.service");
    // A trial has no unit file. Whoever else has the name does, when a cut came before systemd refused it.
    let transient = host.run(
        SYSTEMCTL,
        &["show", "--property=Transient", "--value", &unit],
        &[],
        &[0],
    )?;
    if transient.trim() == "yes" {
        // Exit 5: it is already gone.
        host.run(SYSTEMCTL, &["stop", &unit], &[], &[0, 5])?;
    }
    host.install(&pool_path(trial), None)
}

/// The site's own pool, on other sockets and with one process.
fn trial_pool(site: &SiteTarget, pool: &str) -> Result<String> {
    let (slug, name) = (site.slug(), trial_name(site));
    let mut trial = pool.to_owned();
    for (live, own) in [
        (format!("/run/{slug}-web.sock"), trial_socket(site)),
        (
            format!("/run/{slug}-web/status.sock"),
            format!("/run/{name}/status.sock"),
        ),
        (
            format!("/run/{slug}-web/requests.log"),
            format!("/run/{name}/requests.log"),
        ),
    ] {
        ensure!(trial.contains(&live), "The pool has no {live}");
        trial = trial.replace(&live, &own);
    }
    let count = trial
        .lines()
        .find(|line| line.starts_with("pm.max_children = "))
        .context("The pool has no number of processes")?
        .to_owned();
    Ok(trial.replace(&count, "pm.max_children = 1"))
}

fn trial_args(site: &SiteTarget, version: PhpVersion, web: &str, job: Option<&str>) -> Result<Vec<String>> {
    let command = web
        .lines()
        .find_map(|line| line.strip_prefix("ExecStart="))
        .context("The unit has no command")?;
    let (program, pool) = command
        .rsplit_once(' ')
        .filter(|(program, _)| program.ends_with(" --fpm-config"))
        .context("The unit does not end with its pool file")?;
    ensure!(pool.ends_with("-web.conf"), "Unknown pool file {pool}");
    // `notify` waits until PHP-FPM says that it is ready.
    let mut args = sandbox_args(site, version, web, job, &site.trial_unit(), &["--service-type=notify"])?;
    args.extend(program.split(' ').map(String::from));
    args.push(pool_path(&trial_name(site)));
    Ok(args)
}

/// Like the web unit, up to the program. It ends with the job, whatever ends that.
fn sandbox_args(
    site: &SiteTarget,
    version: PhpVersion,
    web: &str,
    job: Option<&str>,
    unit: &str,
    kind: &[&str],
) -> Result<Vec<String>> {
    let name = trial_name(site);
    let mut args: Vec<String> = ["--quiet", "--collect", "--expand-environment=no"]
        .iter()
        .chain(kind)
        .map(|arg| arg.to_string())
        .collect();
    args.extend([
        format!("--unit={unit}"),
        format!("--description={} trial of PHP {version} (Sokmo)", site.domain),
        format!("--uid={}", site.user),
        format!("--gid={}", site.user),
        format!("--working-directory={}", site.base_dir),
    ]);
    if let Some(job) = job {
        args.extend([format!("--property=BindsTo={job}"), format!("--property=After={job}")]);
    }
    let own = [
        "RuntimeMaxSec=120".into(),
        "TimeoutStartSec=30".into(),
        "TimeoutStopSec=15".into(),
        "KillSignal=SIGQUIT".into(),
        "KillMode=mixed".into(),
        format!("RuntimeDirectory={name}"),
        "RuntimeDirectoryMode=0700".into(),
        format!("SyslogIdentifier={name}"),
    ];
    args.extend(own.iter().map(|line| format!("--property={line}")));
    args.extend(release::protections(web)?.map(|line| format!("--property={line}")));
    args.extend(release::extensions(web));
    args.push("--".into());
    Ok(args)
}

/// Before and after what a PHP says in a trial, with its exit code at the end.
const TRIAL_STARTED: &str = "sokmo:started";
const TRIAL_ENDED: &str = "sokmo:ended";

pub struct Change<'a, H> {
    host: &'a H,
    /// The unit this runs in.
    job: String,
    pause: Duration,
    patience: Duration,
}

/// A site that nothing else changes until this is dropped.
struct Begun {
    record: Record,
    site: SiteTarget,
    /// The live release's folder name. `None` before the first deploy.
    folder: Option<String>,
    next: Record,
    files: SiteFiles,
    /// The web unit as the trial runs it. It can read another folder of extensions.
    trial: String,
    only_jobs: bool,
    _hold: Lock,
}

impl Begun {
    fn release(&self) -> Option<String> {
        let folder = self.folder.as_ref()?;
        Some(format!("{}/releases/{folder}", self.site.base_dir))
    }
}

impl<'a, H: Host> Change<'a, H> {
    pub fn new(host: &'a H, job: String) -> Self {
        Self {
            host,
            job,
            pause: PAUSE,
            patience: PATIENCE,
        }
    }

    /// The version is installed already. Every error has its [`JobProblem`].
    pub fn run(&self, wanted: &Wanted, tell: Tell) -> Result<()> {
        tell(Told::Step(JobStep::Checking))?;
        let begun = self.begin(wanted).map_err(|error| or(error, JobProblem::SiteChanged))?;
        let Some(begun) = begun else { return Ok(()) };
        let before = match self.ask_first(&begun, wanted) {
            Ok(_) => Before::Well,
            Err(status) if !wanted.again.is_empty() => Before::Badly(status),
            // Otherwise the new version gets the blame for what is already broken.
            Err(status) => {
                tell(Told::Health(status))?;
                return Err(JobProblem::SiteUnhealthy.into());
            }
        };
        let old = begun.record.site.php.context("Not a PHP site")?;
        if old != wanted.version {
            self.check_release(&begun, wanted.version, tell)
                .map_err(|error| or(error, JobProblem::CheckFailed))?;
        } else {
            self.check_removed(&begun, tell)
                .map_err(|error| or(error, JobProblem::CheckFailed))?;
        }
        if !begun.only_jobs {
            tell(Told::Step(JobStep::Trying))?;
            self.try_out(&begun, wanted, before, tell)
                .map_err(|error| or(error, JobProblem::TrialFailed))?;
        }
        tell(Told::Step(JobStep::Changing))?;
        if let Err(error) = self.switch(&begun, wanted, before, tell) {
            // Without a marker nothing was written yet.
            if !self.host.exists(&registry::changing(wanted.site)).unwrap_or(true) {
                return Err(or(error, JobProblem::SiteChanged));
            }
            let _ = tell(Told::Step(JobStep::Restoring));
            let back = self.go_back(&begun, wanted, before);
            return Err(error.context(back.map_or(JobProblem::PhpNotRestored, |()| JobProblem::PhpUndone)));
        }
        if old != wanted.version
            && let Ok(left) = Php::new(self.host, Duration::ZERO).left(old, &begun.site, begun.record.uid)
        {
            // The change is done, whether or not this can be told.
            let _ = tell(Told::OldPhp(left));
        }
        Ok(())
    }

    /// Before the packages of a retry: takes what PHP does not load out of the folder that the site
    /// reads. From here on a new file of theirs cannot reach the live site, also not with a restart,
    /// before a trial. Returns whether there is something to try again.
    pub fn hold_back(&self, wanted: &Wanted) -> Result<bool> {
        self.take_out(wanted)
            .map_err(|error| or(error, JobProblem::SiteChanged))
    }

    fn take_out(&self, wanted: &Wanted) -> Result<bool> {
        let _own = host::own_lock(self.host, wanted.site)?;
        let _locks = site_locks(self.host)?;
        let _hold = self.repaired(wanted)?;
        let (mut record, site, _) = find(self.host, wanted)?;
        let held = record.site.php_extensions_held;
        let broken = extensions::broken(self.host, &site, held)?;
        let all = held.and(broken).with_users(site.php_extensions);
        if all != held {
            record.site.php_extensions_held = all;
            record.save(self.host)?;
        }
        extensions::link(self.host, &site, all)?;
        Ok(!wanted.retried(&record).is_empty())
    }

    /// The caller has the locks for sites.
    fn repaired(&self, wanted: &Wanted) -> Result<Lock> {
        let hold = try_hold(self.host, wanted.site)?.context(JobProblem::SiteBusy)?;
        if let Some(record) = self.host.records()?.iter().find(|r| r.site.id == wanted.site) {
            repair(self.host, record)?;
        }
        Ok(hold)
    }

    /// `None`: it is done already.
    fn begin(&self, wanted: &Wanted) -> Result<Option<Begun>> {
        let _own = host::own_lock(self.host, wanted.site)?;
        let _locks = site_locks(self.host)?;
        let hold = self.repaired(wanted)?;
        let (record, site, folder) = find(self.host, wanted)?;
        let marker = wanted.marker(&record);
        if marker.only_time(&record) {
            after(&record, marker).save(self.host)?;
            return Ok(None);
        }
        let _installed = Php::new(self.host, Duration::ZERO).reserve(wanted.version)?;
        files::check(self.host, &record);
        let (next, files) = on(self.host, &record, marker)?;
        let target = next.site.target()?;
        let held = next.site.php_extensions_held;
        let mut trial = files.web.contents.clone();
        // The live site reads this folder, so the trial gets one of its own.
        let only_jobs = marker.only_jobs(&record);
        let linked = match target.php_ini_folder() {
            _ if only_jobs => Ok(()),
            Some(live) if site.php_ini_folder().as_ref() == Some(&live) => {
                let own = extensions::trial_folder(&site);
                trial = trial.replace(&live, &own);
                extensions::link_in(self.host, &target, &own, target.php_extensions.without(held))
            }
            _ => extensions::link(self.host, &target, held),
        };
        linked.context(JobProblem::ExtensionsNotLoaded)?;
        Ok(Some(Begun {
            record,
            site,
            folder,
            next,
            files,
            trial,
            only_jobs,
            _hold: hold,
        }))
    }

    /// Composer's own check and the extensions of every package, in the live release, with the PHP that
    /// comes. `None`: it can run.
    fn refuses(&self, begun: &Begun) -> Result<Option<String>> {
        let site = begun.next.site.target()?;
        let task = ReleaseTask::Check.as_str();
        let folder = begun.folder.as_ref().context("No release")?;
        let args = release::prepare(self.host, &site, &begun.files, folder, task)?.context("No release")?;
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        let (passed, errors) = self.host.outcome(SYSTEMD_RUN, &args)?;
        Ok((!passed).then_some(errors))
    }

    /// The health page can answer without an extension that another page needs, so the live release is
    /// asked. What it lacks already, or for another reason, keeps nobody from a change. A check that
    /// ended without a reason does: every release passed it before it went live.
    fn check_removed(&self, begun: &Begun, tell: Tell) -> Result<()> {
        let loads = |record: &Record| record.site.php_extensions.without(record.site.php_extensions_held);
        let gone = loads(&begun.record).lasting().without(loads(&begun.next));
        if gone.is_empty() || begun.folder.is_none() {
            return Ok(());
        }
        let Some(errors) = self.refuses(begun)? else {
            return Ok(());
        };
        let mut missing = laravel_php::missing(&errors);
        if missing.is_empty() && !laravel_php::needs_newer(&errors) {
            return Err(anyhow::anyhow!("The check of the release did not end").context(JobProblem::CheckFailed));
        }
        missing.retain(|name| Extension::of_composer(name).is_some_and(|one| gone.contains(one.id)));
        if missing.is_empty() {
            return Ok(());
        }
        tell(Told::Missing(missing))?;
        Err(anyhow::anyhow!("The release needs an extension that goes away").context(JobProblem::MissingExtensions))
    }

    fn check_release(&self, begun: &Begun, version: PhpVersion, tell: Tell) -> Result<()> {
        let Some(errors) = self.refuses(begun)? else {
            return Ok(());
        };
        let missing = laravel_php::missing(&errors);
        let problem = if laravel_php::needs_newer(&errors) {
            JobProblem::NeedsNewerPhp
        } else if missing.is_empty() {
            JobProblem::CheckFailed
        } else {
            JobProblem::MissingExtensions
        };
        tell(Told::Missing(missing))?;
        Err(anyhow::anyhow!("The release cannot run on PHP {version}").context(problem))
    }

    /// PHP starts without an extension that does not load, and the health page can still answer. So the
    /// extensions are asked for by name, from the PHP of the web pages and from that of the workers and
    /// the terminal.
    fn check_extensions(&self, begun: &Begun, version: PhpVersion, tell: Tell) -> Result<()> {
        let on = begun
            .next
            .site
            .php_extensions
            .without(begun.next.site.php_extensions_held);
        if on.is_empty() {
            return Ok(());
        }
        let mut failing = Vec::new();
        // Each has a unit of its own, because systemd can need a moment to forget one.
        for (program, name) in [("/usr/sbin/php-fpm", "web"), ("/usr/bin/php", "terminal")] {
            let unit = format!("{}-{name}.service", trial_name(&begun.site));
            let kind = ["--pipe", "--wait", "--service-type=exec"];
            let mut args = sandbox_args(&begun.site, version, &begun.trial, Some(&self.job), &unit, &kind)?;
            // The first line tells a PHP that crashes from a service that systemd did not start.
            let say = format!("echo {TRIAL_STARTED}; \"$@\"; echo {TRIAL_ENDED} $?");
            args.extend(["/usr/bin/dash".into(), "-c".into(), say, "sh".into()]);
            args.extend([format!("{program}{version}"), "-m".into()]);
            let args: Vec<_> = args.iter().map(String::as_str).collect();
            // With any exit code, for what it said before the service was killed.
            let any: Vec<_> = (0..=255).collect();
            let said = self.host.run(SYSTEMD_RUN, &args, &[], &any).unwrap_or_default();
            let said = said.strip_prefix(TRIAL_STARTED).context(JobProblem::TrialNotStarted)?;
            // The shell found no PHP, or may not run it.
            let ended = said.trim_end().rsplit_once(&format!("{TRIAL_ENDED} "));
            ensure!(
                !ended.is_some_and(|(_, code)| matches!(code, "126" | "127")),
                JobProblem::TrialNotStarted
            );
            // The list of a PHP that failed does not count.
            let modules = said
                .trim_end()
                .strip_suffix(&format!("{TRIAL_ENDED} 0"))
                .unwrap_or_default();
            failing.extend(extensions::not_loaded(on, modules));
        }
        failing.sort();
        failing.dedup();
        if failing.is_empty() {
            return Ok(());
        }
        tell(Told::Missing(failing))?;
        Err(JobProblem::ExtensionsNotLoaded.into())
    }

    fn try_out(&self, begun: &Begun, wanted: &Wanted, before: Before, tell: Tell) -> Result<()> {
        let result = self
            .check_extensions(begun, wanted.version, tell)
            .and_then(|()| match begun.folder {
                Some(_) => self.try_page(begun, wanted, before, tell),
                None => Ok(()),
            });
        let tidied = self
            .host
            .link(&extensions::trial_folder(&begun.site), &Default::default());
        result.and(tidied)
    }

    fn try_page(&self, begun: &Begun, wanted: &Wanted, before: Before, tell: Tell) -> Result<()> {
        let Begun { site, files, .. } = begun;
        let name = trial_name(site);
        let start = || -> Result<bool> {
            let pool = &files.php.as_ref().context("Not a PHP site")?.pool;
            self.host
                .install(&pool_path(&name), Some(&trial_pool(site, &pool.contents)?))?;
            let args = trial_args(site, wanted.version, &begun.trial, Some(&self.job))?;
            let args: Vec<_> = args.iter().map(String::as_str).collect();
            let (started, errors) = self.host.outcome(SYSTEMD_RUN, &args)?;
            // With --quiet it says nothing when PHP-FPM itself fails.
            ensure!(started || !errors.contains("Failed to "), "{}", errors.trim());
            Ok(started)
        };
        let started = match start() {
            Ok(started) => started,
            // Nothing of ours runs, and the name can be in use by another service.
            Err(error) => {
                self.host.install(&pool_path(&name), None)?;
                return Err(or(error, JobProblem::TrialNotStarted));
            }
        };
        let result = if started {
            let socket = (trial_socket(site), begun.record.uid);
            self.healthy(begun, wanted, Some(socket), 1, before, tell, JobProblem::TrialFailed)
        } else {
            Err(JobProblem::TrialFailed.into())
        };
        let ended = end_trial(self.host, &name);
        result.and(ended)
    }

    fn switch(&self, begun: &Begun, wanted: &Wanted, before: Before, tell: Tell) -> Result<()> {
        let Begun { site, files, next, .. } = begun;
        {
            // `configure` can have run since, and a developer with a login can move `current`.
            let _locks = site_locks(self.host)?;
            let (record, _, folder) = find(self.host, wanted)?;
            ensure!(
                folder == begun.folder && serde_json::to_string(&record)? == serde_json::to_string(&begun.record)?,
                JobProblem::SiteChanged
            );
            write(self.host, site.id, wanted.marker(&record), files)?;
            extensions::link(self.host, &next.site.target()?, next.site.php_extensions_held)?;
        }
        // systemd holds the socket meanwhile, so visitors wait.
        let verb = restart(begun.folder.is_none());
        if !begun.only_jobs {
            systemctl(self.host, &[verb], &[site.web_unit()])?;
            self.healthy(begun, wanted, None, PASSES, before, tell, JobProblem::PhpUndone)?;
        }
        if wanted.marker(&begun.record).moves_workers(&begun.record) {
            tell(Told::Step(JobStep::RestartingWorkers))?;
            systemctl(self.host, &[verb], &site.worker_units())?;
            // The scheduler's next run reads the new unit by itself.
        }

        let _locks = site_locks(self.host)?;
        // Last, because a larger upload helps nobody before PHP takes it.
        if self.host.config(&files.site.path)?.as_ref() != Some(&files.site.contents) {
            crate::site_file(self.host, files.web_server, &files.site, true)?;
        }
        next.save(self.host)?;
        crate::visitors::follow(self.host, site.id);
        // The change is done. If this fails, the next command of the site takes it away.
        let _ = self.host.install(&registry::changing(site.id), None);
        Ok(())
    }

    fn go_back(&self, begun: &Begun, wanted: &Wanted, before: Before) -> Result<()> {
        {
            let _locks = site_locks(self.host)?;
            undo(self.host, &begun.record, &begun.site)?;
        }
        if begun.only_jobs {
            return Ok(());
        }
        // What the new version answered matters more than what the old one answers.
        let mut silent = |_| Ok(());
        self.healthy(
            begun,
            wanted,
            None,
            PASSES,
            before,
            &mut silent,
            JobProblem::PhpNotRestored,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn healthy(
        &self,
        begun: &Begun,
        wanted: &Wanted,
        socket: Option<(String, u32)>,
        passes: u32,
        before: Before,
        tell: Tell,
        problem: JobProblem,
    ) -> Result<()> {
        match self.ask(begun, wanted, socket, passes, before) {
            // It works as badly as before. That is worth telling.
            Ok(status) if before != Before::Well => tell(Told::Health(Some(status).filter(|status| *status != 200))),
            Ok(_) => Ok(()),
            Err(status) => {
                tell(Told::Health(status))?;
                Err(problem.into())
            }
        }
    }

    /// Asks the live site before a change. One that web pages do not notice needs no answer.
    fn ask_first(&self, begun: &Begun, wanted: &Wanted) -> Result<u16, Option<u16>> {
        if begun.only_jobs {
            return Ok(200);
        }
        self.ask(begun, wanted, None, 1, Before::Well)
    }

    /// Asks the live site, or the trial on `socket` with its owner, for the health page, until it is as
    /// good as `before` for so many times in a row. Returns its last answer.
    fn ask(
        &self,
        begun: &Begun,
        wanted: &Wanted,
        socket: Option<(String, u32)>,
        passes: u32,
        before: Before,
    ) -> Result<u16, Option<u16>> {
        let (socket, owner) = match socket {
            Some((socket, owner)) => (socket, Some(owner)),
            // Only root can write where this one is.
            None => (format!("/run/{}-web.sock", begun.site.slug()), None),
        };
        // Before the first deploy there is no page to ask for.
        let Some(release) = begun.release() else {
            return Ok(200);
        };
        let page = Page {
            domain: &begun.site.domain,
            path: wanted.health_path,
            release: &release,
        };
        let give_up = Instant::now() + self.patience;
        let mut passed = 0;
        loop {
            let status = self.host.page(&socket, owner, &page, ANSWER).ok();
            match status.filter(|_| before.allows(status)) {
                Some(status) => {
                    passed += 1;
                    if passed == passes {
                        return Ok(status);
                    }
                }
                None => {
                    passed = 0;
                    if Instant::now() >= give_up {
                        return Err(status);
                    }
                }
            }
            std::thread::sleep(self.pause);
        }
    }
}

pub fn or(error: anyhow::Error, problem: JobProblem) -> anyhow::Error {
    if error.is::<JobProblem>() {
        error
    } else {
        error.context(problem)
    }
}

fn now() -> Duration {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
}

#[cfg(test)]
mod tests;
