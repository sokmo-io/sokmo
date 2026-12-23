//! Moves a live PHP site to another PHP version or gives it other settings, as a job.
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
use sokmo_engine::php::settings::PhpSettings;
use sokmo_engine::{SiteFiles, SiteTarget};

use crate::fastcgi::Page;
use crate::host::{self, Host, Lock, site_locks};
use crate::php::{self, Php};
use crate::registry::{self, Record};
use crate::{SYSTEMCTL, release, systemctl};

const SYSTEMD_RUN: &str = "/usr/bin/systemd-run";

/// How often the live site must answer in a row, the pause between, and for how long to try. The
/// same as in a deploy.
const PASSES: u32 = 3;
const PAUSE: Duration = Duration::from_secs(2);
const PATIENCE: Duration = Duration::from_secs(30);
const ANSWER: Duration = Duration::from_secs(10);

/// How long a deploy may be silent between two of its commands. Its health check takes up to 30 s.
pub const BETWEEN_COMMANDS: Duration = Duration::from_secs(120);
/// After a reload or a failed task a deploy is over, or it goes back to the release before. A
/// rollback checks the health only after the reload.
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
}

impl Marker {
    fn done(&self, record: &Record) -> bool {
        record.site.php == Some(self.php)
            && self
                .settings
                .is_none_or(|settings| settings == record.site.php_settings)
    }
}

pub struct Wanted<'a> {
    pub site: u64,
    pub owner: &'a str,
    pub version: PhpVersion,
    /// `None` keeps the ones the site has.
    pub settings: Option<PhpSettings>,
    pub health_path: &'a str,
}

impl Wanted<'_> {
    fn marker(&self) -> Marker {
        Marker {
            php: self.version,
            settings: self.settings,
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
    crate::system::change(host, [(REPAIR_PATH, Some(REPAIR))], || {
        host.exec(SYSTEMCTL, &["daemon-reload"])?;
        host.exec(SYSTEMCTL, &["enable", REPAIR_NAME])?;
        Ok(())
    })
}

/// What can be refused at once. It changes nothing and waits for nothing.
pub fn check(host: &impl Host, wanted: &Wanted) -> Result<()> {
    find(host, wanted).map(|_| ())
}

fn find(host: &impl Host, wanted: &Wanted) -> Result<(Record, SiteTarget, String)> {
    let id = wanted.site;
    php::supported(host)?;
    let records = host.records()?;
    let record = records
        .iter()
        .find(|r| r.site.id == id && r.site.owner == wanted.owner)
        .context("This server has no such site")?;
    let now = record.site.php.context("Only a Laravel PHP site has a PHP version")?;
    ensure!(
        !wanted.marker().done(record),
        "This site already runs PHP {now} with these settings"
    );
    let (_, site, _, _) = crate::registered(host, &records, id)?;
    ensure!(!busy(host, &site)?, JobProblem::SiteBusy);
    let folder = release::live(host, &site)?.context("This site has no live release yet. Deploy it first")?;
    Ok((record.clone(), site, folder))
}

/// Whether a release task runs, or a deploy is between two of its commands.
fn busy(host: &impl Host, site: &SiteTarget) -> Result<bool> {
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
        let last = (verb, kind) == ("reload", "web");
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

fn marker(host: &impl Host, id: u64) -> Result<Option<Marker>> {
    host.config(&registry::changing(id))?
        .map(|text| serde_json::from_str(&text).context("Damaged marker of a PHP change"))
        .transpose()
}

/// The site as it is after the change.
fn on(host: &impl Host, record: &Record, marker: Marker) -> Result<(Record, SiteFiles)> {
    let mut next = record.clone();
    next.site.php = Some(marker.php);
    if let Some(settings) = marker.settings {
        next.site.php_settings = settings;
    }
    let files = registry::render(host, &next.site.target()?)?;
    next.remember(&files);
    Ok((next, files))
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

/// How a PHP site keeps its processes depends on how many of them the server has. So this follows
/// after a site came or went. It only reloads, which loses no request.
pub fn share_memory(host: &impl Host) -> Result<()> {
    let mut failed = Vec::new();
    for record in host.records()?.iter().filter(|record| record.site.php.is_some()) {
        let id = record.site.id;
        // While its PHP changes, a site keeps what it has. The next site that comes or goes, or the
        // next agent, brings it in line.
        let Some(_hold) = try_hold(host, id)? else { continue };
        if host.exists(&registry::changing(id))? || host.exists(&registry::removing(id))? {
            continue;
        }
        if let Err(error) = share_with(host, record) {
            failed.push(format!("site {id}: {error:#}"));
        }
    }
    ensure!(failed.is_empty(), "Not changed: {}", failed.join("; "));
    Ok(())
}

fn share_with(host: &impl Host, record: &Record) -> Result<()> {
    let site = record.site.target()?;
    let pool = registry::render(host, &site)?.php.context("Not a PHP site")?.pool;
    let live = host.config(&pool.path)?;
    if live.as_ref() == Some(&pool.contents) {
        return Ok(());
    }
    ensure!(
        live.is_some() && live.as_ref() == record.installed.get(&pool.path),
        "Unmanaged or modified file {}",
        pool.path
    );
    crate::system::change(host, [(pool.path.as_str(), Some(pool.contents.as_str()))], || {
        reload(host, &site)
    })?;
    let mut updated = record.clone();
    updated.installed.insert(pool.path, pool.contents);
    updated.save(host)
}

/// PHP-FPM reads its pool file again. Requests go on, and a site without a release stays as it is.
pub fn reload(host: &impl Host, site: &SiteTarget) -> Result<()> {
    systemctl(host, &["try-reload-or-restart"], &[site.web_unit()])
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
    let _locks = site_locks(host)?;
    let mut failed = Vec::new();
    for record in host.records()?.iter().filter(|record| record.site.php.is_some()) {
        let id = record.site.id;
        let Some(_hold) = try_hold(host, id)? else { continue };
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
    if host.exists(&trial_pool_path(&site))? {
        end_trial(host, &site)?;
    }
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
        for file in registry::units(&files) {
            // Another version of the agent may have written them.
            let old = record.installed.get(&file.path).unwrap_or(&file.contents);
            if host.config(&file.path)?.as_ref() != Some(old) {
                host.install(&file.path, Some(old))?;
            }
        }
        host.exec(SYSTEMCTL, &["daemon-reload"])?;
        restarted = systemctl(host, &["restart"], &[site.web_unit()]);
        if record.site.php != Some(marker.php) {
            // They finish their jobs first, and nobody has to wait for that.
            restarted = restarted.and(systemctl(host, &["--no-block", "restart"], &site.worker_units()));
        }
    }
    // Also after a failed restart, which systemd tries again. The files are back, and a marker that
    // stays would block every later command of the site.
    host.install(&registry::changing(site.id), None)?;
    restarted
}

/// Whether the server is shutting down. Then nothing starts any more, which says nothing about a site.
pub fn server_stops(host: &impl Host) -> bool {
    // Its exit code says only whether every unit runs.
    host.run(SYSTEMCTL, &["is-system-running"], &[], &[0, 1])
        .is_ok_and(|state| state.trim() == "stopping")
}

/// Takes away what a change and a deploy keep, when the site itself goes away.
pub fn forget(host: &impl Host, site: &SiteTarget) -> Result<()> {
    host.install(&trial_pool_path(site), None)?;
    host.install(&registry::changing(site.id), None)?;
    host.install(&registry::deploying(site.id), None)
}

pub fn trial_unit(site: &SiteTarget) -> String {
    format!("{}-trial.service", site.slug())
}

fn trial_pool_path(site: &SiteTarget) -> String {
    format!("/run/{}-trial.conf", site.slug())
}

fn trial_socket(site: &SiteTarget) -> String {
    format!("/run/{}-trial/web.sock", site.slug())
}

fn end_trial(host: &impl Host, site: &SiteTarget) -> Result<()> {
    // Exit 5: it is already gone.
    host.run(SYSTEMCTL, &["stop", &trial_unit(site)], &[], &[0, 5])?;
    host.install(&trial_pool_path(site), None)
}

/// The site's own pool, on other sockets and with one process.
fn trial_pool(site: &SiteTarget, pool: &str) -> Result<String> {
    let slug = site.slug();
    let mut trial = pool.to_owned();
    for (live, own) in [
        (format!("/run/{slug}-web.sock"), trial_socket(site)),
        (
            format!("/run/{slug}-web/status.sock"),
            format!("/run/{slug}-trial/status.sock"),
        ),
        (
            format!("/run/{slug}-web/requests.log"),
            format!("/run/{slug}-trial/requests.log"),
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

/// In the sandbox of the web unit. It ends with the job, whatever ends that.
fn trial_args(site: &SiteTarget, version: PhpVersion, web: &str, job: &str) -> Result<Vec<String>> {
    let name = format!("{}-trial", site.slug());
    let mut args: Vec<String> = [
        "--quiet",
        "--collect",
        // Waits until PHP-FPM says that it is ready.
        "--service-type=notify",
        "--expand-environment=no",
    ]
    .map(String::from)
    .to_vec();
    args.extend([
        format!("--unit={}", trial_unit(site)),
        format!("--description={} trial of PHP {version} (Sokmo)", site.domain),
        format!("--uid={}", site.user),
        format!("--gid={}", site.user),
        format!("--working-directory={}", site.base_dir),
    ]);
    let own = [
        format!("BindsTo={job}"),
        format!("After={job}"),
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
    args.extend(["--".into(), format!("/usr/sbin/php-fpm{version}")]);
    args.extend(["--nodaemonize", "--force-stderr", "--fpm-config"].map(String::from));
    args.push(trial_pool_path(site));
    Ok(args)
}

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
    /// The live release's folder name.
    folder: String,
    next: Record,
    files: SiteFiles,
    _hold: Lock,
}

impl Begun {
    fn release(&self) -> String {
        format!("{}/releases/{}", self.site.base_dir, self.folder)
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
        // Otherwise the new version gets the blame for what is already broken.
        self.healthy(&begun, wanted, None, 1, tell, JobProblem::SiteUnhealthy)?;
        let old = begun.record.site.php.context("Not a PHP site")?;
        if old != wanted.version {
            self.check_release(&begun, wanted.version, tell)
                .map_err(|error| or(error, JobProblem::CheckFailed))?;
        }
        tell(Told::Step(JobStep::Trying))?;
        self.try_out(&begun, wanted, tell)
            .map_err(|error| or(error, JobProblem::TrialFailed))?;
        tell(Told::Step(JobStep::Changing))?;
        if let Err(error) = self.switch(&begun, wanted, tell) {
            // Without a marker nothing was written yet.
            if !self.host.exists(&registry::changing(wanted.site)).unwrap_or(true) {
                return Err(or(error, JobProblem::SiteChanged));
            }
            let _ = tell(Told::Step(JobStep::Restoring));
            let back = self.go_back(&begun, wanted);
            return Err(error.context(back.map_or_else(|_| JobProblem::PhpNotRestored, |()| JobProblem::PhpUndone)));
        }
        if old != wanted.version
            && let Ok(left) = Php::new(self.host, Duration::ZERO).left(old, &begun.site, begun.record.uid)
        {
            // The change is done, whether or not this can be told.
            let _ = tell(Told::OldPhp(left));
        }
        Ok(())
    }

    fn begin(&self, wanted: &Wanted) -> Result<Begun> {
        let _locks = site_locks(self.host)?;
        let hold = try_hold(self.host, wanted.site)?.context(JobProblem::SiteBusy)?;
        if let Some(record) = self.host.records()?.iter().find(|r| r.site.id == wanted.site) {
            repair(self.host, record)?;
        }
        let (record, site, folder) = find(self.host, wanted)?;
        let _installed = Php::new(self.host, Duration::ZERO).reserve(wanted.version)?;
        let (next, files) = on(self.host, &record, wanted.marker())?;
        Ok(Begun {
            record,
            site,
            folder,
            next,
            files,
            _hold: hold,
        })
    }

    /// Composer's own check and the extensions of every package, in the live release.
    fn check_release(&self, begun: &Begun, version: PhpVersion, tell: Tell) -> Result<()> {
        let site = begun.next.site.target()?;
        let task = ReleaseTask::Check.as_str();
        let args = release::prepare(self.host, &site, &begun.files, &begun.folder, task)?.context("No release")?;
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        let (passed, errors) = self.host.outcome(SYSTEMD_RUN, &args)?;
        if passed {
            return Ok(());
        }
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

    fn try_out(&self, begun: &Begun, wanted: &Wanted, tell: Tell) -> Result<()> {
        let Begun { site, files, .. } = begun;
        let result = (|| {
            let pool = &files.php.as_ref().context("Not a PHP site")?.pool;
            self.host
                .install(&trial_pool_path(site), Some(&trial_pool(site, &pool.contents)?))?;
            let args = trial_args(site, wanted.version, &files.web.contents, &self.job)?;
            let args: Vec<_> = args.iter().map(String::as_str).collect();
            self.host.exec(SYSTEMD_RUN, &args)?;
            let socket = (trial_socket(site), begun.record.uid);
            self.healthy(begun, wanted, Some(socket), 1, tell, JobProblem::TrialFailed)
        })();
        let ended = end_trial(self.host, site);
        result.and(ended)
    }

    fn switch(&self, begun: &Begun, wanted: &Wanted, tell: Tell) -> Result<()> {
        let Begun { site, files, .. } = begun;
        {
            // `configure` can have run since, and a developer with a login can move `current`.
            let _locks = site_locks(self.host)?;
            let (record, _, folder) = find(self.host, wanted)?;
            ensure!(
                folder == begun.folder && serde_json::to_string(&record)? == serde_json::to_string(&begun.record)?,
                JobProblem::SiteChanged
            );
            let marker = serde_json::to_vec(&wanted.marker())?;
            self.host.save(&registry::changing(site.id), &marker)?;
            for file in registry::units(files) {
                if self.host.config(&file.path)?.as_ref() != Some(&file.contents) {
                    self.host.install(&file.path, Some(&file.contents))?;
                }
            }
            self.host.exec(SYSTEMCTL, &["daemon-reload"])?;
        }
        // systemd holds the socket meanwhile, so visitors wait.
        systemctl(self.host, &["restart"], &[site.web_unit()])?;
        self.healthy(begun, wanted, None, PASSES, tell, JobProblem::PhpUndone)?;
        if begun.record.site.php != Some(wanted.version) {
            tell(Told::Step(JobStep::RestartingWorkers))?;
            systemctl(self.host, &["restart"], &site.worker_units())?;
            // The scheduler's next run reads the new unit by itself.
        }

        let _locks = site_locks(self.host)?;
        // Last, because a larger upload helps nobody before PHP takes it.
        if self.host.config(&files.site.path)?.as_ref() != Some(&files.site.contents) {
            crate::site_file(self.host, files.web_server, &files.site, true)?;
        }
        begun.next.save(self.host)?;
        // The change is done. If this fails, the next command of the site takes it away.
        let _ = self.host.install(&registry::changing(site.id), None);
        Ok(())
    }

    fn go_back(&self, begun: &Begun, wanted: &Wanted) -> Result<()> {
        {
            let _locks = site_locks(self.host)?;
            undo(self.host, &begun.record, &begun.site)?;
        }
        // What the new version answered matters more than what the old one answers.
        let mut silent = |_| Ok(());
        self.healthy(begun, wanted, None, PASSES, &mut silent, JobProblem::PhpNotRestored)
    }

    /// Asks the live site, or the trial on `socket` with its owner, for the health page.
    fn healthy(
        &self,
        begun: &Begun,
        wanted: &Wanted,
        socket: Option<(String, u32)>,
        passes: u32,
        tell: Tell,
        problem: JobProblem,
    ) -> Result<()> {
        let (socket, owner) = match socket {
            Some((socket, owner)) => (socket, Some(owner)),
            // Only root can write where this one is.
            None => (format!("/run/{}-web.sock", begun.site.slug()), None),
        };
        let release = begun.release();
        let page = Page {
            domain: &begun.site.domain,
            path: wanted.health_path,
            release: &release,
        };
        let give_up = Instant::now() + self.patience;
        let mut passed = 0;
        loop {
            let status = self.host.page(&socket, owner, &page, ANSWER).ok();
            if status == Some(200) {
                passed += 1;
                if passed == passes {
                    return Ok(());
                }
            } else {
                passed = 0;
                if Instant::now() >= give_up {
                    tell(Told::Health(status))?;
                    return Err(problem.into());
                }
            }
            std::thread::sleep(self.pause);
        }
    }
}

fn or(error: anyhow::Error, problem: JobProblem) -> anyhow::Error {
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
