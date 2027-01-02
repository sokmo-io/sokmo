//! Builds a release of a PHP site from its code, on the site's own server.
//!
//! The job's own unit has root's rights and runs nothing of the app. Each step that does is a unit of its
//! own, see [`sandbox`]. What a step leaves is only read again as the user of builds, but for the packed
//! release, which root takes as one plain file.
//!
//! Folders in `/var/lib/sokmo/builds`: `jobs` with the status and the log of each build, `work/<build>`
//! while one runs, `packages/<site>` with what Composer keeps, `ready/<build>` until the deploy took the
//! release, and `composer`. For apps with a frontend also `node` with each version of Node.js, and
//! `frontend/<site>` with what the package manager keeps. And `installed/<site>` with the installed packages of
//! its last good build, see [`installed`].
//!
//! A release that another server sent waits in `ready/<job>` too, see [`super::release`].

use std::cell::{Cell, RefCell};
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use sokmo_engine::build::{BuildWork, ComposerVersions, secrets};
use sokmo_engine::job::{JobLimits, JobProblem, JobStatus};
use sokmo_engine::php::PhpVersion;
use sokmo_engine::php::extensions;
use sokmo_engine::restore::Space;

use crate::SYSTEMCTL;
use crate::host::{self, Host, Room, private_dir};
use crate::registry;
use composer::Composer;
pub use kept::{forget, keep, tidy};
use log::Log;
use node::Node;
use running::Running;
pub use sandbox::USER;

pub(super) mod archive;
pub mod code;
mod composer;
mod frontend;
pub mod installed;
mod kept;
pub mod log;
mod node;
mod packages;
mod running;
pub(super) mod sandbox;
mod small;
mod source;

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
pub(super) const RELEASE: &str = "release.tar.gz";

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
/// The same with a frontend: Node.js unpacked and packed, `node_modules`, the package manager and what it
/// keeps. The first build of the React kit takes 630 MB of all this with npm and 970 MB with Yarn 4. Yarn 1
/// takes 2.4 GB, and the look at the disk while a step runs is there for that.
const FRONTEND_DISK: u64 = 1000 * MIB;
const FRONTEND_FILES: u64 = 60_000;
/// The starter kit for React does not build with 400 MiB.
const FIRST_FRONTEND: u32 = 500;
/// The deploy takes a release at once. One that nobody took goes after this, see [`forget_ready`].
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

/// Before the archive is made of an app with a frontend: the packages were only for the build, also those of a
/// frontend in a folder of its own. A package of PHP can have such a folder in `vendor`, and publish one into
/// `public`, where the app serves it.
const DROP_PACKAGES: &str = r#"find . \( -path ./vendor -o -path ./public -o -path ./node_modules -o -path ./.yarn \) -prune \
    -o \( -name node_modules -o -name .yarn \) -prune -exec rm -rf {} +
"#;

/// Whether the site of a build is on this server, and stays.
pub fn known(host: &impl Host, work: &BuildWork) -> Result<()> {
    ensure!(registered(host, work)?.is_some(), "This server has no such PHP site");
    Ok(())
}

fn registered(host: &impl Host, work: &BuildWork) -> Result<Option<sokmo_engine::SiteTarget>> {
    // Its removal lets go of the locks for a while. Nobody would take the release.
    if host.exists(&registry::removing(work.site))? {
        return Ok(None);
    }
    let records = registry::for_command(host, &["build"], work.site)?;
    records
        .iter()
        .find(|record| record.site.id == work.site && record.site.owner == work.owner && record.site.php.is_some())
        .map(|record| registry::validate(&record.site, &records, None))
        .transpose()
}

/// Makes what a build needs outside its unit, where only [`DIR`] can be written.
/// `frontend`: Node.js and the packages for it need their folders too.
pub fn prepare(host: &impl Host, root: &Path, frontend: bool) -> Result<()> {
    {
        let _lock = host::configure_lock(host)?;
        sandbox::make_user(host)?;
    }
    let more: &[_] = if frontend { &["node", "frontend"] } else { &[] };
    for folder in ["work", "packages", "installed", "ready", "composer"]
        .iter()
        .chain(more)
    {
        private_dir(root.join(folder).to_str().context("Bad path")?)?;
    }
    // Left by a build whose end nobody saw, such as before a restart of the server.
    clean(host, root)?;
    // When it fails, the end of the build says so.
    let _ = tidy(host, root);
    forget_ready(root)
}

/// Removes the releases that nobody took, built here or sent by another server. Each build does it, and the timer of
/// `updates look`, for a server that builds nothing.
pub fn forget_ready(root: &Path) -> Result<()> {
    for release in list(&root.join("ready"))? {
        // A deploy can have dropped it meanwhile.
        let Some(about) = there(fs::symlink_metadata(&release))? else {
            continue;
        };
        if about.modified()?.elapsed().unwrap_or_default() > READY {
            remove_folder(&release)?;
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

pub(super) fn remove_folder(path: &Path) -> Result<()> {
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
    Ok(hex(sum.finalize()))
}

pub(super) fn hex(sum: impl AsRef<[u8]>) -> String {
    sum.as_ref().iter().map(|byte| format!("{byte:02x}")).collect()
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

/// What stays free on this disk whatever a build does.
pub(super) fn reserve(room: &Room) -> u64 {
    (room.size / 10).clamp(DISK_RESERVE.0, DISK_RESERVE.1)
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
    /// Folders that the build can do without. They go before it fails for want of room.
    spare: RefCell<Vec<PathBuf>>,
}

/// What the disk has too little of.
#[derive(Clone, Copy)]
pub(super) enum Short {
    Bytes(Space),
    /// How many more files it can take.
    Files {
        needed: u64,
        free: u64,
    },
}

impl Short {
    /// `None` when the disk can take no more files.
    pub fn space(self) -> Option<Space> {
        match self {
            Self::Bytes(space) => Some(space),
            Self::Files { .. } => None,
        }
    }
}

pub(super) fn short(room: &Room, needed: u64, files: u64) -> Option<Short> {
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
    /// For a step that the build can do without: a disk that gets short meanwhile ends only that step.
    fn apart(&self) -> Self {
        Watch {
            host: self.host,
            folder: self.folder.clone(),
            reserve: self.reserve,
            peak: Cell::new(0),
            short: Cell::new(None),
            spare: RefCell::default(),
        }
    }

    fn can_go(&self, folder: PathBuf) {
        self.spare.borrow_mut().push(folder);
    }

    fn look(&self) {
        self.peak.set(self.peak.get().max(used_memory(self.host)));
        // When the disk does not answer or the step does not end, the next look tries again.
        if self.short.get().is_none() && self.is_short(0).unwrap_or(false) && sandbox::end_step(self.host).is_err() {
            self.short.set(None);
        }
    }

    /// Whether the reserve is gone, or will be when somebody writes `more` bytes.
    /// The build then ends with that reason, so this is for what it cannot do without.
    fn is_short(&self, more: u64) -> Result<bool> {
        if self.short.get().is_none() {
            let mut short = self.lacks(more)?;
            let spare = if short.is_some() { self.spare.take() } else { Vec::new() };
            if !spare.is_empty() {
                // What does not go changes nothing, and the second look says so.
                spare.iter().for_each(|folder| drop(remove_folder(folder)));
                short = self.lacks(more)?;
            }
            self.short.set(short);
        }
        Ok(self.short.get().is_some())
    }

    /// The same for something that can wait: the build goes on without it.
    fn lacks(&self, more: u64) -> Result<Option<Short>> {
        let room = self.host.room(&self.folder)?;
        Ok(short(&room, self.reserve + more, FILES_NEEDED / 5))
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
        let frontend = work
            .frontend
            .iter()
            .flat_map(|frontend| [&frontend.install, &frontend.build]);
        let own = frontend.flatten().chain(&work.install);
        let own = own.flat_map(|command| command.lines());
        secrets.extend(own.map(|line| line.trim().to_owned()).filter(|line| line.len() >= 6));
        // A line can begin like another one, and what is left of the longer one would stay readable.
        secrets.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        secrets.dedup();
        let log = Log::new(&log_path(self.root, self.id), secrets)?;
        let mut running = Running {
            build: self,
            status,
            log: RefCell::new(log),
            ready: Vec::new(),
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

    fn node<'n>(&'n self, watch: &'n Watch<'n, H>) -> Node<'n, H> {
        Node {
            host: self.host,
            folder: self.root.join("node"),
            watch,
        }
    }

    fn work(&self) -> PathBuf {
        self.root.join("work").join(self.id)
    }

    fn php(&self, work: &BuildWork) -> Result<Option<Php>> {
        let Some(site) = registered(self.host, work)? else {
            return Ok(None);
        };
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

/// What a build has to find on the server before it begins.
struct Needs {
    disk: u64,
    files: u64,
    /// When no build of the site says how much it used, in MiB.
    memory: u32,
}

fn needs(work: &BuildWork) -> Needs {
    let (disk, files, memory) = match work.frontend {
        Some(_) => (FRONTEND_DISK, FRONTEND_FILES, FIRST_FRONTEND),
        None => (0, 0, FIRST_BUILD),
    };
    Needs {
        disk: DISK_NEEDED + disk,
        files: FILES_NEEDED + files,
        memory,
    }
}

/// Makes this folder when it is missing, and gives it to the user of builds.
fn make_for_builds(host: &impl Host, folder: &Path) -> Result<()> {
    if !folder.is_dir() {
        fs::create_dir(folder)?;
    }
    give(host, folder, sandbox::USER)
}

fn text_of(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn give(host: &impl Host, path: &Path, user: &str) -> Result<()> {
    let text = path.to_str().context("Bad path")?;
    let owner = format!("{user}:{user}");
    host.exec("/usr/bin/chown", &["--no-dereference", &owner, "--", text])?;
    Ok(())
}

#[cfg(test)]
mod tests;
