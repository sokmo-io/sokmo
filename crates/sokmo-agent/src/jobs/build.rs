//! Builds a release of a PHP site from its code, on the site's own server.
//!
//! The job's own unit has root's rights and runs nothing of the app. Each step that does is a unit of its
//! own, see [`sandbox`]. What a step leaves is only read again as the user of builds, but for the packed
//! release, which root takes as one plain file.
//!
//! Folders in `/var/lib/sokmo/builds`: `jobs` with the status and the log of each build, `work/<build>`
//! while one runs, `packages/<site>` with what Composer keeps, `ready/<build>` until the deploy took the
//! release, and `composer`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Read};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use sokmo_engine::build::{
    BuildReport, BuildWork, BuiltRelease, ComposerVersions, INSTALL, KEPT_PACKAGES, StepTime, secrets,
};
use sokmo_engine::job::{JobLimits, JobProblem, JobStatus, JobStep};
use sokmo_engine::laravel_php::MAX_MISSING;
use sokmo_engine::php::PhpVersion;
use sokmo_engine::php::extensions;
use sokmo_engine::restore::Space;

use crate::SYSTEMCTL;
use crate::host::{self, Host, Room, private_dir};
use crate::registry::Record;
use composer::Composer;
use log::Log;
pub use sandbox::USER;
use sandbox::{Sandbox, Step};

pub mod code;
mod composer;
pub mod log;
pub(super) mod sandbox;

const SYSTEMD_RUN: &str = "/usr/bin/systemd-run";
/// Without a `-`, which would put it into `sokmo.slice` with the sites: there it would share their part of the
/// processor and take from PostgreSQL as much as all of them.
const SLICE: &str = "sokmobuilds.slice";
/// The numbers of everything in [`SLICE`] together.
const GROUP: &str = "/sys/fs/cgroup/sokmobuilds.slice";
pub const DIR: &str = "/var/lib/sokmo/builds";

/// Where a step finds its folders.
const APP: &str = "/var/build/app";
const BIN: &str = "/var/build/bin";
const KEPT: &str = "/var/build/packages";
const OUT: &str = "/var/build/out";
const COMPOSER: &str = "/var/build/composer.phar";
const RELEASE: &str = "release.tar.gz";

const MIB: u64 = 1024 * 1024;
/// What stays free for sites and databases: a tenth of the disk, and within these.
const DISK_RESERVE: (u64, u64) = (1024 * MIB, 5 * 1024 * MIB);
/// What a build needs beyond that to begin: the code, the packages, the archive and what Composer keeps.
const DISK_NEEDED: u64 = 600 * MIB;
const FILES_NEEDED: u64 = 50_000;
/// Memory that stays free for the server before a build has to use the disk for memory.
const MEMORY_RESERVE: u32 = 100;
const LEAST_REAL: u32 = 64;
/// What the first build of a site needs at least.
const FIRST_BUILD: u32 = 200;
/// The deploy takes a release at once. One that nobody took goes with the next build after this.
const READY: Duration = Duration::from_secs(24 * 60 * 60);

/// The same command as in `ops/github-actions/deploy-php.yml`. It alone may read a secret, so it runs no code
/// of the app or its packages. The secret comes on standard input: the settings of a unit can be read by
/// everybody on the server.
const DOWNLOAD: &str = r#"IFS= read -r COMPOSER_AUTH || true
if [ -n "$COMPOSER_AUTH" ]; then export COMPOSER_AUTH; else unset COMPOSER_AUTH; fi
exec composer install --no-dev --prefer-dist --no-interaction --no-progress --no-scripts --no-plugins"#;

/// Runs what somebody wrote. It comes on standard input, for the same reason.
const COMMAND: &str = r#"own=$(cat); eval "$own" </dev/null"#;

/// The steps "Check the build" and "Package" of `ops/github-actions/deploy-php.yml`. The last program ends the
/// archive also when a file changed meanwhile, which nothing does here.
const PACK: &str = r#"set -eu
for file in artisan public/index.php vendor/autoload.php; do
    test -f "$file" || { echo "$file not found."; exit 1; }
done
if ls vite.config.* >/dev/null 2>&1; then
    test -f public/build/manifest.json || test -f public/build/.vite/manifest.json ||
        { echo "No Vite manifest in public/build/."; exit 1; }
fi
rm -f public/hot
mkdir -p bootstrap/cache
rm -f bootstrap/cache/config.php bootstrap/cache/events.php bootstrap/cache/routes-*.php
if [ -L public/storage ]; then rm public/storage; fi
php -r 'echo "PHP ", PHP_MAJOR_VERSION, ".", PHP_MINOR_VERSION, ".", PHP_RELEASE_VERSION, "\n";' > .sokmo-built-with
find . -mindepth 1 -maxdepth 1 ! -name .git ! -name .github ! -name node_modules ! -name storage \
    ! -name .env ! -name '.env.*' ! -name auth.json -print0 |
    tar -czf /var/build/out/release.tar.gz --null -T -
cat .sokmo-built-with"#;

/// Whether the site of a build is on this server.
pub fn known(host: &impl Host, work: &BuildWork) -> Result<()> {
    let records = host.records()?;
    let known =
        |record: &Record| record.site.id == work.site && record.site.owner == work.owner && record.site.php.is_some();
    ensure!(records.iter().any(known), "This server has no such PHP site");
    Ok(())
}

/// Makes what a build needs outside its unit, where only [`DIR`] can be written.
pub fn prepare(host: &impl Host, root: &Path) -> Result<()> {
    {
        let _lock = host::configure_lock(host)?;
        sandbox::make_user(host)?;
    }
    for folder in ["work", "packages", "ready", "composer"] {
        private_dir(root.join(folder).to_str().context("Bad path")?)?;
    }
    // Left by a build whose end nobody saw, such as before a restart of the server.
    clean(host, root)?;
    // When it fails, the end of the build says so.
    let _ = tidy(host, root);
    for entry in fs::read_dir(root.join("ready"))? {
        let entry = entry?;
        let old = entry.metadata()?.modified()?.elapsed().unwrap_or_default() > READY;
        if old {
            fs::remove_dir_all(entry.path())?;
        }
    }
    Ok(())
}

/// Ends whatever still runs, and removes the code and all that was made from it. The deploy needs that room.
pub fn clean(host: &impl Host, root: &Path) -> Result<()> {
    sandbox::stop(host)?;
    for work in list(&root.join("work"))? {
        remove_folder(&work)?;
    }
    Ok(())
}

/// Keeps the packages of each site within their limit, and removes those of a site that is gone.
pub fn tidy(host: &impl Host, root: &Path) -> Result<()> {
    let packages = list(&root.join("packages"))?;
    // After the list: a folder comes only while its site is registered.
    let sites = host.records().ok().map(|records| {
        let sites = records.iter().map(|record| record.site.id.to_string());
        sites.collect::<BTreeSet<_>>()
    });
    for kept in packages {
        let site = kept.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        if sites.as_ref().is_some_and(|sites| !sites.contains(site)) {
            remove_folder(&kept)?;
        } else {
            keep_newest(&kept, u64::from(KEPT_PACKAGES) * MIB)?;
        }
    }
    Ok(())
}

/// Makes the folder for the packages of a site. Its removal takes the same lock, so none comes back after it.
pub fn keep(host: &impl Host, root: &Path, work: &BuildWork) -> Result<()> {
    let _lock = host::configure_lock(host)?;
    known(host, work)?;
    let kept = root.join("packages").join(work.site.to_string());
    if !kept.is_dir() {
        fs::create_dir(&kept)?;
    }
    give(host, &kept, sandbox::USER)
}

/// With the site goes what it kept.
pub fn forget(root: &Path, site: u64) -> Result<()> {
    remove_folder(&root.join("packages").join(site.to_string()))
}

/// Gives the packed release to the deploy.
pub fn take(root: &Path, id: &str) -> Result<()> {
    let mut file = plain_file(&root.join("ready").join(id).join(RELEASE))
        .context("The build is no longer on the server. Deploy again to build it once more.")?;
    match io::copy(&mut file, &mut io::stdout().lock()) {
        // The release is in its place already, so the deploy did not read on.
        Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(()),
        other => Ok(other.map(|_| ())?),
    }
}

/// After the deploy unpacked it.
pub fn drop_release(root: &Path, id: &str) -> Result<()> {
    remove_folder(&root.join("ready").join(id))
}

fn remove_folder(path: &Path) -> Result<()> {
    there(fs::remove_dir_all(path))?;
    Ok(())
}

fn list(folder: &Path) -> Result<Vec<PathBuf>> {
    match there(fs::read_dir(folder))? {
        Some(entries) => entries.map(|entry| Ok(entry?.path())).collect(),
        None => Ok(Vec::new()),
    }
}

/// Adds a line to the log of a build that has ended.
pub fn note(root: &Path, status: &JobStatus, line: &str) {
    if let Ok(mut log) = Log::new(&log_path(root, &status.id), Vec::new()) {
        log.step(status.step);
        log.say(line);
        log.end();
    }
}

fn log_path(root: &Path, id: &str) -> PathBuf {
    root.join("jobs").join(format!("{id}.log"))
}

/// `None` for what is gone. The packages of a site go with it, also while a build looks at them.
fn there<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        other => other.map(Some),
    }
}

/// The file itself, and never what a link in its place leads to.
fn plain_file(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    ensure!(file.metadata()?.is_file(), "Not a file");
    Ok(file)
}

fn sha256(path: &Path) -> Result<String> {
    let mut file = plain_file(path)?;
    let (mut sum, mut buffer) = (Sha256::new(), vec![0; 64 * 1024]);
    loop {
        match file.read(&mut buffer)? {
            0 => break,
            read => sum.update(&buffer[..read]),
        }
    }
    Ok(sum.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Composer looks at a file it uses, so the oldest look is the least needed. A copy of a repository is one
/// thing: without a part of it, it is broken.
fn keep_newest(folder: &Path, most: u64) -> Result<()> {
    let mut kept = Vec::new();
    let mut open = vec![folder.to_owned()];
    while let Some(folder) = open.pop() {
        let whole = folder.file_name().is_some_and(|name| name == "vcs");
        for entry in there(fs::read_dir(&folder))?.into_iter().flatten() {
            let entry = entry?;
            let Some(about) = there(entry.metadata())? else {
                continue;
            };
            if about.is_dir() && !whole {
                open.push(entry.path());
                continue;
            }
            let (size, used) = if about.is_dir() {
                size_and_use(&entry.path())?
            } else {
                (about.len(), last_use(&about)?)
            };
            kept.push((used, size, entry.path(), about.is_dir()));
        }
    }
    kept.sort_by_key(|(used, ..)| std::cmp::Reverse::<SystemTime>(*used));
    let mut total = 0;
    for (_, size, path, is_folder) in kept {
        total += size;
        if total > most {
            if is_folder {
                remove_folder(&path)?;
            } else {
                there(fs::remove_file(path))?;
            }
        }
    }
    Ok(())
}

fn last_use(about: &fs::Metadata) -> Result<SystemTime> {
    Ok(about.accessed()?.max(about.modified()?))
}

/// Only its files say when a folder was used: to list it, as this does, counts as a look at the folder itself.
fn size_and_use(folder: &Path) -> Result<(u64, SystemTime)> {
    let (mut size, mut used) = (0, SystemTime::UNIX_EPOCH);
    for entry in there(fs::read_dir(folder))?.into_iter().flatten() {
        let entry = entry?;
        // The entry itself, not what a link leads to.
        let Some(about) = there(entry.metadata())? else {
            continue;
        };
        let (more, when) = if about.is_dir() {
            size_and_use(&entry.path())?
        } else {
            (about.len(), last_use(&about)?)
        };
        size += more;
        used = used.max(when);
    }
    Ok((size, used))
}

/// Whether the kernel ended a part of the build. `true` in it: because the build reached its own limit, and
/// not because the whole server ran out.
pub fn out_of_memory(host: &impl Host) -> Result<Option<bool>> {
    let events = host.config(&format!("{GROUP}/memory.events"))?.unwrap_or_default();
    let count = |name: &str| {
        events
            .lines()
            .find_map(|line| line.strip_prefix(name)?.trim().parse::<u64>().ok())
            .unwrap_or_default()
    };
    Ok((count("oom_kill ") > 0).then(|| count("oom ") > 0))
}

fn composer<'a, H: Host>(host: &'a H, root: &Path) -> Composer<'a, H> {
    Composer {
        host,
        folder: root.join("composer"),
    }
}

/// Whether a change of Composer that was cut off came to its end. `status` then says what is here.
pub fn composer_changed(host: &impl Host, root: &Path, status: &mut JobStatus) -> bool {
    let wanted = std::mem::replace(&mut status.composer, composer(host, root).versions());
    wanted.is_some() && wanted == status.composer
}

/// What a site's PHP is.
struct Php {
    version: PhpVersion,
    extensions: Option<String>,
}

pub(super) struct Build<'a, H> {
    pub host: &'a H,
    pub root: &'a Path,
    pub id: &'a str,
    pub unit: String,
    pub limits: JobLimits,
    pub(super) jobs: &'a super::Jobs<'a, H>,
}

/// What is looked at while a step runs.
struct Watch<'a, H> {
    host: &'a H,
    folder: String,
    reserve: u64,
    peak: Cell<u64>,
    short: Cell<Option<Short>>,
}

/// What the disk has too little of.
#[derive(Clone, Copy)]
enum Short {
    Bytes(Space),
    /// How many more files it can take.
    Files {
        needed: u64,
        free: u64,
    },
}

fn short(room: &Room, needed: u64, files: u64) -> Option<Short> {
    if room.free < needed {
        return Some(Short::Bytes(Space {
            needed,
            free: room.free,
        }));
    }
    let free = room.files.filter(|free| *free < files)?;
    Some(Short::Files { needed: files, free })
}

impl<H: Host> Watch<'_, H> {
    fn look(&self) {
        self.peak.set(self.peak.get().max(used_memory(self.host)));
        // When the disk does not answer or the step does not end, the next look tries again.
        if self.short.get().is_none() && self.is_short(0).unwrap_or(false) && sandbox::end_step(self.host).is_err() {
            self.short.set(None);
        }
    }

    /// Whether the reserve is gone, or will be when somebody writes `more` bytes.
    fn is_short(&self, more: u64) -> Result<bool> {
        if self.short.get().is_none() {
            let room = self.host.room(&self.folder)?;
            self.short.set(short(&room, self.reserve + more, FILES_NEEDED / 5));
        }
        Ok(self.short.get().is_some())
    }
}

/// What the kernel cannot take back at once: files that were only read do not count.
fn used_memory(host: &impl Host) -> u64 {
    let read = |name: &str| {
        host.config(&format!("{GROUP}/{name}"))
            .ok()
            .flatten()
            .unwrap_or_default()
    };
    let number = |text: &str| text.trim().parse::<u64>().unwrap_or_default();
    let about = read("memory.stat");
    let files: u64 = about
        .lines()
        .filter_map(|line| {
            line.strip_prefix("inactive_file ")
                .or_else(|| line.strip_prefix("active_file "))
        })
        .map(number)
        .sum();
    number(&read("memory.current")).saturating_sub(files) + number(&read("memory.swap.current"))
}

impl<H: Host> Build<'_, H> {
    pub fn run(&self, status: &mut JobStatus, work: &BuildWork) -> Result<Option<JobProblem>> {
        let mut secrets = work.sign_in.as_deref().map(secrets).unwrap_or_default();
        // The shell repeats a line that it cannot read.
        let own = work.install.iter().flat_map(|command| command.lines());
        secrets.extend(own.map(|line| line.trim().to_owned()).filter(|line| line.len() >= 6));
        // A line can begin like another one, and what is left of the longer one would stay readable.
        secrets.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        secrets.dedup();
        let log = Log::new(&log_path(self.root, self.id), secrets)?;
        let mut running = Running {
            build: self,
            status,
            log: RefCell::new(log),
        };
        let problem = running.all(work)?;
        running.log.borrow_mut().end();
        if problem.is_some() {
            // A stop ends the step before this process. If that is why it failed, this one is gone before it
            // can call that a problem.
            std::thread::sleep(Duration::from_secs(1));
        }
        Ok(problem)
    }

    /// Another Composer. Nothing of an app runs.
    pub fn set_composer(
        &self,
        status: &mut JobStatus,
        version: Option<&str>,
        newest: Option<&str>,
    ) -> Result<Option<JobProblem>> {
        let mut wanted = None;
        let mut tell = |next: &ComposerVersions| {
            wanted = Some(next.clone());
            status.composer = Some(next.clone());
            self.jobs.write(status)
        };
        let result = self.composer().set(version, newest, &mut tell);
        status.composer = self.composer().versions();
        // Saving can fail after the new list is in its place, and then the change happened.
        let happened = wanted.is_some() && status.composer == wanted;
        Ok(result
            .err()
            .filter(|_| !happened)
            .map(|error| composer::problem(&error)))
    }

    fn composer(&self) -> Composer<'_, H> {
        composer(self.host, self.root)
    }

    fn work(&self) -> PathBuf {
        self.root.join("work").join(self.id)
    }

    fn php(&self, work: &BuildWork) -> Result<Option<Php>> {
        let records = self.host.records()?;
        let Some(record) = records
            .iter()
            .find(|record| record.site.id == work.site && record.site.owner == work.owner)
        else {
            return Ok(None);
        };
        let site = record.site.target()?;
        Ok(site.php.map(|version| Php {
            version,
            extensions: extensions::folder(site.slug(), version, site.php_extensions),
        }))
    }

    /// Memory, and memory on the disk, that the build may use. Together they are never more than its limit.
    fn memory(&self) -> Result<(u32, u32)> {
        let text = self.host.exec("/usr/bin/cat", &["/proc/meminfo"])?;
        let number = |name: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(name)?.split_whitespace().next()?.parse::<u64>().ok())
                .map(|kib| u32::try_from(kib / 1024).unwrap_or(u32::MAX))
        };
        let free = number("MemAvailable:").context("Missing MemAvailable")?;
        let disk = number("SwapFree:").unwrap_or_default();
        let limit = self.limits.memory_mib;
        let memory = limit.min(free.saturating_sub(MEMORY_RESERVE));
        // With next to nothing in real memory, a build would only move pages about.
        let disk = if memory < LEAST_REAL { 0 } else { disk };
        Ok((memory, (limit - memory).min(disk)))
    }
}

struct Running<'a, 'b, H> {
    build: &'a Build<'b, H>,
    status: &'a mut JobStatus,
    log: RefCell<Log>,
}

/// What a step said, as far as the reason for its end needs it.
struct Ended {
    code: Option<i32>,
    said: String,
}

impl<H: Host> Running<'_, '_, H> {
    fn all(&mut self, work: &BuildWork) -> Result<Option<JobProblem>> {
        let (host, root) = (self.build.host, self.build.root);
        let Some(php) = self.build.php(work)? else {
            return Ok(Some(JobProblem::SiteChanged));
        };

        // Nothing is touched before the server has room for all of it.
        let room = host.room(&root.to_string_lossy())?;
        let reserve = (room.size / 10).clamp(DISK_RESERVE.0, DISK_RESERVE.1);
        if let Some(short) = short(&room, reserve + DISK_NEEDED, FILES_NEEDED) {
            return Ok(Some(self.disk(short)));
        }
        let (memory, swap) = self.build.memory()?;
        // A smaller limit than the last build used can be what somebody wants to try.
        let needed = work.used_mib.unwrap_or(FIRST_BUILD).min(self.build.limits.memory_mib);
        let report = self.status.build.get_or_insert_default();
        if memory + swap < needed {
            report.free_mib = Some(memory + swap);
            report.needed_mib = Some(needed);
            return Ok(Some(JobProblem::ServerMemory));
        }

        let kept = root.join("packages").join(work.site.to_string());
        if !kept.is_dir() {
            // It was there at the start, and goes with the site.
            return Ok(Some(JobProblem::SiteChanged));
        }
        let uid = sandbox::user(host)?;
        let folder = self.build.work();
        fs::create_dir(&folder)?;
        fs::create_dir(folder.join("bin"))?;
        for part in ["app", "out"] {
            let part = folder.join(part);
            fs::create_dir(&part)?;
            give(host, &part, sandbox::USER)?;
        }
        std::os::unix::fs::symlink(format!("/usr/bin/php{}", php.version), folder.join("bin/php"))?;
        std::os::unix::fs::symlink(COMPOSER, folder.join("bin/composer"))?;

        let sandbox = Sandbox::open(
            host,
            uid,
            self.build.unit.clone(),
            (memory, swap),
            self.build.limits.file_mib,
        )?;
        let watch = Watch {
            host,
            folder: root.to_string_lossy().into_owned(),
            reserve,
            peak: Cell::new(0),
            short: Cell::new(None),
        };
        let problem = self.steps(work, &php, &sandbox, &watch, &folder, &kept)?;
        if let Some(short) = watch.short.get() {
            return Ok(Some(self.disk(short)));
        }
        if problem.is_some()
            && let Some(own_limit) = out_of_memory(host)?
        {
            let limit = self.build.limits.memory_mib;
            if own_limit && memory + swap >= limit {
                self.report().peak_mib = limit;
                return Ok(Some(JobProblem::MemoryLimit));
            }
            // It had less than its limit, because the server had no more to give.
            let report = self.report();
            report.free_mib = Some(memory + swap);
            report.needed_mib = Some(limit);
            return Ok(Some(JobProblem::ServerMemory));
        }
        Ok(problem)
    }

    fn steps(
        &mut self,
        work: &BuildWork,
        php: &Php,
        sandbox: &Sandbox,
        watch: &Watch<'_, H>,
        folder: &Path,
        kept: &Path,
    ) -> Result<Option<JobProblem>> {
        let path = |inside: &Path| inside.to_string_lossy().into_owned();
        let app = || (path(&folder.join("app")), APP);

        self.begin(JobStep::GettingCode)?;
        let fetch = Step {
            write: vec![app()],
            folder: APP,
            command: ["/usr/sbin/sokmo-agent", "build", "fetch"].map(String::from).to_vec(),
            ..Step::default()
        };
        let settings = format!("url = \"{}\"\n", work.code);
        let ended = self.step(&fetch, sandbox, watch, settings.as_bytes())?;
        if ended.code != Some(0) {
            return Ok(Some(code::problem(ended.code)));
        }

        self.begin(JobStep::InstallingPackages)?;
        let ready = self.build.composer().ready(&mut |line| self.log.borrow_mut().say(line));
        let (version, versions) = match ready {
            Ok(ready) => ready,
            Err(error) => {
                self.log.borrow_mut().say(&format!("{error:#}"));
                return Ok(Some(composer::problem(&error)));
            }
        };
        let line = format!("Composer {version}, PHP {}", php.version);
        self.log.borrow_mut().say(&line);
        let program = path(&self.build.composer().program(&version));
        self.report().composer = Some(version);
        self.status.composer = Some(versions);
        // A build that is cut off from now on still says it. With a full disk, the next step names the reason.
        let _ = self.build.jobs.write(self.status);
        let tools = |shell: &[&str], write: Vec<(String, &'static str)>| {
            let mut step = Step {
                write,
                read: vec![
                    (path(&folder.join("bin")), BIN.into()),
                    (program.clone(), COMPOSER.into()),
                ],
                environment: [
                    format!("PATH={BIN}:/usr/bin:/bin"),
                    "HOME=/tmp/home".into(),
                    "COMPOSER_HOME=/tmp/composer".into(),
                    format!("COMPOSER_CACHE_DIR={KEPT}"),
                    "COMPOSER_MEMORY_LIMIT=-1".into(),
                    // Composer wraps its errors at the width of the terminal.
                    "COLUMNS=2000".into(),
                    "LC_ALL=C.UTF-8".into(),
                ]
                .to_vec(),
                folder: APP,
                command: shell.iter().map(|part| (*part).to_owned()).collect(),
            };
            step.php(php.version, php.extensions.as_deref());
            step
        };
        let download = tools(&["/bin/sh", "-c", DOWNLOAD], vec![app(), (path(kept), KEPT)]);
        let sign_in = format!("{}\n", work.sign_in.as_deref().unwrap_or_default());
        let ended = self.step(&download, sandbox, watch, sign_in.as_bytes())?;
        if ended.code != Some(0) {
            self.status.missing = missing(&ended.said);
            return Ok(Some(composer_problem(&ended, &self.status.missing)));
        }

        self.begin(JobStep::PreparingApp)?;
        let own = work.install.as_deref().unwrap_or(INSTALL);
        // More people read the log than may read the command, and it can hold a password.
        let line = match work.install {
            Some(_) => "Running your install command".to_owned(),
            None => format!("$ {INSTALL}"),
        };
        self.log.borrow_mut().say(&line);
        let mut prepare = tools(&["/bin/bash", "-e", "-o", "pipefail", "-c", COMMAND], vec![app()]);
        // Only the packages themselves, and nobody can change them for the next build. The rest that Composer
        // keeps can hold an address of a private repository.
        let files = kept.join("files");
        if fs::symlink_metadata(&files).is_ok_and(|about| about.is_dir()) {
            prepare.read.push((path(&files), format!("{KEPT}/files")));
        }
        prepare.environment.push("COMPOSER_CACHE_READ_ONLY=1".into());
        if self.step(&prepare, sandbox, watch, own.as_bytes())?.code != Some(0) {
            return Ok(Some(JobProblem::BuildCommandFailed));
        }

        self.begin(JobStep::PackingRelease)?;
        let pack = tools(
            &["/bin/bash", "-o", "pipefail", "-c", PACK],
            vec![app(), (path(&folder.join("out")), OUT)],
        );
        let ended = self.step(&pack, sandbox, watch, &[])?;
        if ended.code != Some(0) {
            return Ok(Some(JobProblem::ReleaseIncomplete));
        }
        let version = ended.said.lines().last().and_then(|line| line.strip_prefix("PHP "));
        self.report().php = version.map(|version| version.chars().take(20).collect());
        // Nothing of the build runs any more, so nobody can swap the file or write to it.
        sandbox::stop(self.build.host)?;
        let release = self.release(&folder.join("out").join(RELEASE))?;
        let line = format!("The release has {} KB.", release.bytes / 1000);
        self.log.borrow_mut().say(&line);
        // The deploy copies it before it unpacks it. The code is still here, about as large as it is then.
        if !watch.is_short(release.bytes)? {
            self.report().release = Some(release);
        }
        Ok(None)
    }

    fn disk(&mut self, short: Short) -> JobProblem {
        match short {
            Short::Bytes(space) => {
                self.status.space = Some(space);
                JobProblem::DiskSpace
            }
            Short::Files { needed, free } => {
                let line = format!("The disk can take {free} more files, and a build needs {needed}.");
                self.log.borrow_mut().say(&line);
                JobProblem::DiskFiles
            }
        }
    }

    fn release(&self, made: &Path) -> Result<BuiltRelease> {
        let ready = self.build.root.join("ready").join(self.build.id);
        remove_folder(&ready)?;
        fs::create_dir(&ready)?;
        let file = plain_file(made)?;
        give(self.build.host, made, "root")?;
        file.set_permissions(Permissions::from_mode(0o600))?;
        file.sync_all()?;
        // On the same disk, so it takes no room for a second time.
        let ready = ready.join(RELEASE);
        fs::rename(made, &ready)?;
        Ok(BuiltRelease {
            sha256: sha256(&ready)?,
            bytes: file.metadata()?.len(),
        })
    }

    fn report(&mut self) -> &mut BuildReport {
        self.status.build.get_or_insert_default()
    }

    fn begin(&mut self, step: JobStep) -> Result<()> {
        self.status.step = step;
        self.log.borrow_mut().step(step);
        self.build.jobs.write(self.status)
    }

    fn step(&mut self, step: &Step, sandbox: &Sandbox, watch: &Watch<'_, H>, input: &[u8]) -> Result<Ended> {
        if watch.is_short(0)? {
            return Ok(Ended {
                code: None,
                said: String::new(),
            });
        }
        let begun = Instant::now();
        let said = RefCell::new(String::new());
        let hear = |line: Option<&str>| match line {
            Some(line) => {
                self.log.borrow_mut().say(line);
                let mut said = said.borrow_mut();
                // The reasons that are known stand at the end, and all of them fit.
                if said.len() > 256 * 1024 {
                    let middle = said.len() / 2;
                    let cut = (middle..said.len()).find(|at| said.is_char_boundary(*at)).unwrap_or(0);
                    said.drain(..cut);
                }
                said.push_str(line);
                said.push('\n');
            }
            None => watch.look(),
        };
        let code = step.run(self.build.host, sandbox, input, &hear)?;
        let current = self.status.step;
        let ms = u64::try_from(begun.elapsed().as_millis()).unwrap_or(u64::MAX);
        let peak = u32::try_from(watch.peak.get().div_ceil(MIB)).unwrap_or(u32::MAX);
        let report = self.report();
        report.peak_mib = report.peak_mib.max(peak);
        report.steps.push(StepTime { step: current, ms });
        // Also a step that ended well is the last one then. A full disk takes no status before the clean-up.
        let short = watch.is_short(0)?;
        let written = self.build.jobs.write(self.status);
        if !short {
            written?;
        }
        Ok(Ended {
            code: code.filter(|_| !short),
            said: said.into_inner(),
        })
    }
}

fn give(host: &impl Host, path: &Path, user: &str) -> Result<()> {
    let text = path.to_str().context("Bad path")?;
    let owner = format!("{user}:{user}");
    host.exec("/usr/bin/chown", &["--no-dereference", &owner, "--", text])?;
    Ok(())
}

/// The extensions that Composer asks for, in its own words: "requires PHP extension ext-gmp * but it is
/// missing from your system", or "requires ext-gmp * -> it is missing from your system".
fn missing(said: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in said.lines().filter(|line| line.contains("missing from your system")) {
        let Some((_, rest)) = line.split_once(" ext-") else {
            continue;
        };
        let name: String = rest
            .chars()
            .take_while(|char| char.is_ascii_lowercase() || char.is_ascii_digit() || matches!(char, '_' | '-'))
            .collect();
        if (1..=32).contains(&name.len()) && !names.contains(&name) && names.len() < MAX_MISSING {
            names.push(name);
        }
    }
    names
}

/// Only what Composer says in so many words. Everything else is for a person who reads the log.
fn composer_problem(ended: &Ended, missing: &[String]) -> JobProblem {
    let says = |words: &[&str]| words.iter().any(|words| ended.said.contains(words));
    if !missing.is_empty() {
        JobProblem::MissingExtensions
    } else if ended.code == Some(4) || says(&["is not present in the lock file", "does not satisfy your constraint"]) {
        JobProblem::LockMismatch
    } else if says(&["your php version ("]) {
        JobProblem::PackagesNeedOtherPhp
    } else if says(&[
        "Missing or incorrect username / password combination",
        "Could not authenticate against",
        "(HTTP 401)",
        "(HTTP 403)",
        "HTTP/2 401",
        "HTTP/2 403",
        "HTTP/1.1 401",
        "HTTP/1.1 403",
    ]) {
        JobProblem::PackageSignIn
    } else if says(&["curl error ", "Could not resolve host"]) {
        JobProblem::PackagesUnreachable
    } else {
        JobProblem::ComposerFailed
    }
}

#[cfg(test)]
mod tests;
