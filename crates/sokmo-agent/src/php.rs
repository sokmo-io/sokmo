//! PHP versions beside each other, from packages.sury.org.
//!
//! Only a job adds or removes packages (see [`crate::jobs`]). Updates come through
//! unattended-upgrades. After each of them an apt hook calls `refresh`, because a running site
//! keeps the old PHP until it is reloaded.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use sokmo_engine::job::JobProblem;
use sokmo_engine::php::{InstalledPhp, PhpStatus, PhpVersion};

use crate::SYSTEMCTL;
use crate::host::{self, Host, System};
use crate::registry::{self, Record};
use crate::system::{install_files, role};

/// From https://packages.sury.org/php/apt.gpg. It expires on 4 February 2028.
const KEY: &str = include_str!("php/deb.sury.org.asc");
const FINGERPRINT: &str = "15058500A0235D97F5D10063B188E2B695BD4743";
const KEY_PATH: &str = "/usr/share/keyrings/sokmo-php.asc";

const SOURCE_PATH: &str = "/etc/apt/sources.list.d/sokmo-php.sources";

/// The source has many more packages, such as web servers. libpcre2 is newer there than in Ubuntu,
/// and PHP needs that. Above 500, so Ubuntu's own PHP never takes turns with this one.
const PIN_PATH: &str = "/etc/apt/preferences.d/sokmo-php";
const PIN: &str = "Package: php8.* php-common libpcre2-*
Pin: origin packages.sury.org
Pin-Priority: 600

Package: *
Pin: origin packages.sury.org
Pin-Priority: -1
";

/// The hook starts a unit and does not wait for it, so no failure or delay reaches apt or dpkg.
const APT_PATH: &str = "/etc/apt/apt.conf.d/54sokmo-php";
const APT: &str = r#"// Managed by the sokmo-agent package.
Unattended-Upgrade::Origins-Pattern { "origin=deb.sury.org,codename=${distro_codename}"; };
DPkg::Post-Invoke { "if [ -x /usr/sbin/sokmo-agent ]; then /usr/bin/systemd-run --quiet --no-block --collect /usr/sbin/sokmo-agent php refresh </dev/null >/dev/null 2>&1 || true; fi"; };
"#;

const APT_GET: &str = "/usr/bin/apt-get";
const UNITS: &str = "/etc/systemd/system";

/// Closes a PHP site's folders to Caddy. From Ubuntu; it is not always there.
pub const SETFACL: &str = "/usr/bin/setfacl";

pub fn execute(args: &[&str], data: &[u8]) -> Result<()> {
    ensure!(data.is_empty(), "Unexpected input");
    let php = Php::new(&System, Duration::ZERO);
    match args {
        ["status"] => {
            let records = if System.exists(registry::DIR)? {
                registry::load()?
            } else {
                Vec::new()
            };
            println!("{}", serde_json::to_string(&php.status(&records)?)?);
            Ok(())
        }
        ["refresh"] => {
            let _lock = host::lock("/run/sokmo-php.lock")?;
            wait_for_dpkg("/var/lib/dpkg/lock-frontend")?;
            php.refresh()
        }
        _ => bail!("Unknown operation"),
    }
}

/// Whether this server can have PHP at all.
pub fn supported(host: &impl Host) -> Result<()> {
    ensure!(role(host)?.needs("caddy"), "This server does not host sites");
    codename(host)?;
    Ok(())
}

/// Brings the files of a source that is in use up to date, such as a renewed key. The package's
/// postinst comes here while dpkg runs, so this never calls apt.
pub fn configure(host: &impl Host) -> Result<()> {
    if host.config(SOURCE_PATH)?.is_some() {
        write_source(host, |_| Ok(()))?;
    }
    Ok(())
}

pub struct Php<'a, H> {
    host: &'a H,
    proc: PathBuf,
    give_up: Instant,
    pause: Duration,
}

impl<'a, H: Host> Php<'a, H> {
    /// `patience` is how long to wait for another program that uses apt.
    pub fn new(host: &'a H, patience: Duration) -> Self {
        Self {
            host,
            proc: "/proc".into(),
            give_up: Instant::now() + patience,
            pause: Duration::from_secs(3),
        }
    }

    /// Changes nothing when the version is complete. After a failure it is safe to call again.
    pub fn install(&self, version: PhpVersion) -> Result<()> {
        self.add(version).map_err(with_reason)
    }

    /// Removes the version's packages, and never any other package.
    pub fn remove(&self, version: PhpVersion) -> Result<()> {
        self.take_away(version).map_err(with_reason)
    }

    /// Finishes what a killed apt or dpkg left. Errors show in the next command.
    pub fn repair(&self) -> Result<()> {
        let _finish = FinishFirst::new();
        self.apt(
            "/usr/bin/dpkg",
            &["--force-confdef", "--force-confold", "--configure", "-a"],
        )?;
        self.apt_get(&["install", "-y", "--fix-broken", "--no-remove"])?;
        Ok(())
    }

    fn add(&self, version: PhpVersion) -> Result<()> {
        if self.complete(version).unwrap_or(false) {
            return Ok(());
        }
        let own_unit = own_unit(version);
        // Masking it would break whatever it serves at its next start.
        let state = self.host.run(SYSTEMCTL, &["is-active", &own_unit], &[], &[0, 3, 4])?;
        ensure!(
            matches!(state.trim(), "inactive" | "failed" | "unknown"),
            JobProblem::PhpInUse
        );

        write_source(self.host, |_| {
            // Reads every apt file, so a mistake or a clash with another source shows here.
            self.host
                .exec("/usr/bin/apt-cache", &["policy"])
                .context(JobProblem::PackageSource)?;
            let ours = format!("Dir::Etc::sourcelist={SOURCE_PATH}");
            let read = self.apt_get(&[
                "-o",
                &ours,
                "-o",
                "Dir::Etc::sourceparts=-",
                "-o",
                "APT::Get::List-Cleanup=0",
                "-o",
                "APT::Update::Error-Mode=any",
                "update",
            ])?;
            ensure!(read, JobProblem::PackageSource);
            Ok(())
        })?;
        // The other sources have what PHP depends on. A broken one of them must not stop this.
        self.apt_get(&["update"])?;
        self.repair()?;

        self.host.exec(SYSTEMCTL, &["mask", &own_unit])?;
        ensure!(self.masked(version)?, "The package's own service is not masked");

        let packages = version.packages();
        let mut args = vec!["install", "-y", "--no-remove", "--no-install-recommends"];
        args.extend(packages.iter().map(String::as_str));
        args.push("acl");
        // A download can be stopped at any moment, so it does not belong in the part that cannot.
        let download: Vec<_> = args.iter().copied().chain(["--download-only"]).collect();
        ensure!(self.apt_get(&download)?, JobProblem::PackagesFailed);
        let _finish = FinishFirst::new();
        ensure!(self.apt_get(&args)?, JobProblem::PackagesFailed);
        ensure!(self.complete(version)?, JobProblem::PackagesFailed);
        Ok(())
    }

    fn take_away(&self, version: PhpVersion) -> Result<()> {
        let _use = host::lock(self.host.php_lock())?;
        ensure!(!self.in_use(version)?, JobProblem::PhpInUse);
        self.repair()?;
        let installed = self.installed(version)?;
        if !installed.is_empty() {
            let mut args = vec!["remove", "-y", "-o", "APT::Get::AutomaticRemove=false"];
            args.extend(installed.iter().map(|package| package.name.as_str()));
            let trial: Vec<_> = ["-s", "-o", "Debug::NoLocking=true"]
                .into_iter()
                .chain(args.iter().copied())
                .collect();
            let plan = self.host.exec(APT_GET, &trial)?;
            ensure!(removes_only(&plan, &installed), JobProblem::OtherPackages);
            let _finish = FinishFirst::new();
            ensure!(self.apt_get(&args)?, JobProblem::PackagesFailed);
            ensure!(self.installed(version)?.is_empty(), JobProblem::PackagesFailed);
        }
        self.host.exec(SYSTEMCTL, &["unmask", &own_unit(version)])?;
        Ok(())
    }

    fn status(&self, records: &[Record]) -> Result<PhpStatus> {
        let processes = self.processes()?;
        let mut versions = Vec::new();
        for version in PhpVersion::ALL {
            let installed = self.installed(version)?;
            if installed.is_empty() {
                continue;
            }
            let units = self.units(version)?;
            versions.push(InstalledPhp {
                version,
                release: installed
                    .iter()
                    .find(|package| package.name.ends_with("-common"))
                    .and_then(|package| Some(package.release.split(['-', '+', '~']).next()?.into())),
                ready: self.has_all(version, &installed)?,
                sites: sites(records, &units)?,
                in_use: !units.is_empty() || processes.iter().any(|process| process.version == version),
            });
        }
        Ok(PhpStatus { versions })
    }

    /// Reloads sites and restarts workers that still run replaced files.
    fn refresh(&self) -> Result<()> {
        let mut units: BTreeMap<String, Vec<Process>> = BTreeMap::new();
        for process in self.processes()?.into_iter().filter(|process| process.stale) {
            if let Some(unit) = self.site_unit(process.pid) {
                units.entry(unit).or_default().push(process);
            }
        }
        let mut failed = Vec::new();
        for (unit, processes) in units {
            // A reload replaces the main process. Its old children finish their requests and end.
            let main = self
                .host
                .exec(SYSTEMCTL, &["show", "--property=MainPID", "--value", &unit])?;
            let Some(process) = processes.iter().find(|process| main.trim() == process.pid.to_string()) else {
                continue;
            };
            let result = if unit.ends_with("-web.service") {
                self.host.exec(SYSTEMCTL, &["reload", &unit])
            } else if unit.contains("-worker@") {
                // It first finishes its job, which can take minutes.
                self.host.exec(SYSTEMCTL, &["--no-block", "restart", &unit])
            } else {
                // The scheduler's next run is a new process.
                continue;
            };
            match result {
                Ok(_) => println!("{unit}: PHP {} was updated", process.version),
                Err(error) => failed.push(format!("{unit}: {error:#}")),
            }
        }
        ensure!(failed.is_empty(), "Still on the old PHP: {}", failed.join("; "));
        Ok(())
    }

    fn complete(&self, version: PhpVersion) -> Result<bool> {
        for (path, content) in source_files(codename(self.host)?) {
            if self.host.config(path)?.as_deref() != Some(content.as_str()) {
                return Ok(false);
            }
        }
        if !self.has_all(version, &self.installed(version)?)? || !self.masked(version)? {
            return Ok(false);
        }
        for program in ["/usr/bin/php", "/usr/sbin/php-fpm"] {
            // An extension that does not load prints a warning first.
            let output = self.host.exec(&format!("{program}{version}"), &["-v"])?;
            if !output.starts_with(&format!("PHP {version}.")) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Lets a site use the version. No removal can start before the returned lock is dropped.
    pub fn reserve(&self, version: PhpVersion) -> Result<File> {
        // A removal takes minutes, and whoever applies the site waits for an answer.
        let lock = host::try_lock(self.host.php_lock())?
            .context("A PHP version is being removed from this server. Try again in a few minutes")?;
        ensure!(
            self.has_all(version, &self.installed(version)?)?,
            "PHP {version} is not installed on this server. Install it first"
        );
        Ok(lock)
    }

    fn has_all(&self, version: PhpVersion, installed: &[Package]) -> Result<bool> {
        Ok(installed.iter().all(|package| package.finished)
            && version
                .packages()
                .iter()
                .all(|wanted| installed.iter().any(|package| package.name == *wanted))
            && self.host.exists(SETFACL)?)
    }

    fn masked(&self, version: PhpVersion) -> Result<bool> {
        let state = self
            .host
            .run(SYSTEMCTL, &["is-enabled", &own_unit(version)], &[], &[0, 1, 4])?;
        Ok(state.trim() == "masked")
    }

    /// Every package of the version, also one that an interrupted run left halfway.
    fn installed(&self, version: PhpVersion) -> Result<Vec<Package>> {
        let output = self.host.run(
            "/usr/bin/dpkg-query",
            &[
                "-W",
                "-f",
                "${Package} ${db:Status-Status} ${Version}\n",
                &format!("php{version}*"),
            ],
            &[],
            // 1: no such package was ever installed.
            &[0, 1],
        )?;
        Ok(output
            .lines()
            .filter_map(|line| {
                let mut words = line.split(' ');
                let (name, state) = (words.next()?, words.next()?);
                (!matches!(state, "not-installed" | "config-files")).then(|| Package {
                    name: name.into(),
                    finished: state == "installed",
                    release: words.next().unwrap_or_default().into(),
                })
            })
            .collect())
    }

    fn in_use(&self, version: PhpVersion) -> Result<bool> {
        Ok(!self.units(version)?.is_empty() || self.processes()?.iter().any(|process| process.version == version))
    }

    /// Unit files that name the version, also of stopped services, and registered sites: the units of
    /// one can still be missing.
    fn units(&self, version: PhpVersion) -> Result<Vec<String>> {
        let cli = format!("bin/php{version}");
        let fpm = format!("bin/php-fpm{version}");
        let site = format!(r#""php":"{version}""#);
        let mut args = vec!["-rlsF", "-e", &cli, "-e", &fpm, "-e", &site, UNITS];
        if self.host.exists(registry::DIR)? {
            args.push(registry::DIR);
        }
        let found = self.host.run("/usr/bin/grep", &args, &[], &[0, 1])?;
        Ok(found.lines().map(String::from).collect())
    }

    fn processes(&self) -> Result<Vec<Process>> {
        let mut processes = Vec::new();
        for entry in fs::read_dir(&self.proc)? {
            let entry = entry?;
            let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse().ok()) else {
                continue;
            };
            // It can end at any moment, and a kernel thread has no files.
            if let Ok(maps) = fs::read(entry.path().join("maps"))
                && let Some(process) = Process::read(pid, &String::from_utf8_lossy(&maps))
            {
                processes.push(process);
            }
        }
        Ok(processes)
    }

    /// The site service a process belongs to. Only root can place a process in this slice.
    fn site_unit(&self, pid: u32) -> Option<String> {
        let group = fs::read_to_string(self.proc.join(pid.to_string()).join("cgroup")).ok()?;
        let (_, unit) = group.trim_end().rsplit_once("/sokmo-sites.slice/")?;
        (unit.ends_with(".service") && !unit.contains('/')).then(|| unit.into())
    }

    fn apt_get(&self, args: &[&str]) -> Result<bool> {
        let mut all = vec![
            "-q",
            "-o",
            "DPkg::Lock::Timeout=10",
            "-o",
            "Dpkg::Options::=--force-confdef",
            "-o",
            "Dpkg::Options::=--force-confold",
        ];
        all.extend(args);
        self.apt(APT_GET, &all)
    }

    /// Whether it ended well. Waits while another program, such as unattended-upgrades, holds a
    /// lock: apt itself waits only for one of its three.
    fn apt(&self, program: &str, args: &[&str]) -> Result<bool> {
        loop {
            ensure!(!STOPPED.load(Ordering::Relaxed), "Stopped");
            let (succeeded, errors) = self.host.packages(program, args)?;
            let busy = errors.contains("Could not get lock") || errors.contains(" lock was locked by ");
            if succeeded || !busy {
                return Ok(succeeded);
            }
            ensure!(Instant::now() < self.give_up, JobProblem::PackagesBusy);
            std::thread::sleep(self.pause);
        }
    }
}

struct Package {
    name: String,
    finished: bool,
    release: String,
}

struct Process {
    pid: u32,
    version: PhpVersion,
    /// It still uses a file that an update replaced.
    stale: bool,
}

impl Process {
    /// Reads `/proc/<pid>/maps`. The program alone is not enough: an update of an extension leaves
    /// it as it is.
    fn read(pid: u32, maps: &str) -> Option<Self> {
        let files = || maps.lines().filter_map(|line| Some(&line[line.find('/')?..]));
        let version = files().find_map(|file| {
            let name = file.trim_end_matches(" (deleted)").strip_prefix("/usr/")?;
            let name = name.rsplit('/').next()?.trim_end_matches(".so");
            PhpVersion::ALL
                .into_iter()
                .find(|version| name.strip_suffix(version.as_str()).is_some_and(|n| n.contains("php")))
        })?;
        // OPcache's shared memory is always "(deleted)", so only these count.
        let stale = files().filter_map(|file| file.strip_suffix(" (deleted)")).any(|file| {
            ["/usr/bin/php", "/usr/sbin/php-fpm", "/usr/lib/php/"]
                .iter()
                .any(|start| file.starts_with(start))
                || (file.starts_with("/usr/lib/") && file.contains("/libpcre2-"))
        });
        Some(Self { pid, version, stale })
    }
}

static STOPPED: AtomicBool = AtomicBool::new(false);

/// While this exists, a request to stop only sets [`STOPPED`]: a killed dpkg leaves apt broken.
/// A handler, unlike an ignored signal, is not passed on to other programs.
struct FinishFirst(libc::sighandler_t);

impl FinishFirst {
    fn new() -> Self {
        extern "C" fn stop(_: libc::c_int) {
            STOPPED.store(true, Ordering::Relaxed);
        }
        Self(unsafe { libc::signal(libc::SIGTERM, stop as *const () as libc::sighandler_t) })
    }
}

impl Drop for FinishFirst {
    fn drop(&mut self) {
        unsafe { libc::signal(libc::SIGTERM, self.0) };
    }
}

/// After a stop the job must not decide on a result: systemd knows why it ended.
fn with_reason(error: anyhow::Error) -> anyhow::Error {
    if STOPPED.load(Ordering::Relaxed) || error.is::<JobProblem>() {
        error
    } else {
        error.context(JobProblem::PackagesFailed)
    }
}

/// The service that comes with the package. Sites have their own.
fn own_unit(version: PhpVersion) -> String {
    format!("php{version}-fpm.service")
}

fn sites(records: &[Record], units: &[String]) -> Result<Vec<u64>> {
    let mut ids = Vec::new();
    for record in records {
        let site = record.site.target()?;
        let own = [site.web_unit(), site.worker_template_unit(), site.scheduler_unit()];
        if units.contains(&registry::path(site.id)) || own.iter().any(|name| units.contains(&format!("{UNITS}/{name}")))
        {
            ids.push(site.id);
        }
    }
    Ok(ids)
}

fn removes_only(plan: &str, packages: &[Package]) -> bool {
    plan.lines().all(|line| {
        let mut words = line.split(' ');
        match (words.next(), words.next()) {
            (Some("Remv"), Some(name)) => packages.iter().any(|package| package.name == name),
            (Some("Inst" | "Purg"), _) => false,
            _ => true,
        }
    })
}

fn codename(host: &impl Host) -> Result<&'static str> {
    let release = host.config("/usr/lib/os-release")?.unwrap_or_default();
    ["noble", "resolute"]
        .into_iter()
        .find(|name| release.lines().any(|line| line == format!("VERSION_CODENAME={name}")))
        .context("PHP needs Ubuntu 24.04 or 26.04")
}

/// In this order: without the pin, the source could replace other packages.
fn source_files(codename: &str) -> [(&'static str, String); 4] {
    let source = format!(
        "# Managed by the sokmo-agent package.
Types: deb
URIs: https://packages.sury.org/php/
Suites: {codename}
Components: main
Signed-By: {KEY_PATH}
"
    );
    [
        (KEY_PATH, KEY.into()),
        (PIN_PATH, PIN.into()),
        (SOURCE_PATH, source),
        (APT_PATH, APT.into()),
    ]
}

/// Puts every file back if `check` fails.
fn write_source(host: &impl Host, check: impl FnOnce(bool) -> Result<()>) -> Result<()> {
    check_key(host).context(JobProblem::WrongKey)?;
    let files = source_files(codename(host)?);
    install_files(
        host,
        files.iter().map(|(path, content)| (*path, Some(content.as_str()))),
        check,
    )
}

fn check_key(host: &impl Host) -> Result<()> {
    let home = tempfile::tempdir()?;
    let home = home.path().to_str().context("Invalid temporary directory")?;
    let listing = host.run(
        "/usr/bin/gpg",
        &[
            "--batch",
            "--homedir",
            home,
            "--no-keyring",
            "--show-keys",
            "--with-colons",
        ],
        KEY.as_bytes(),
        &[0],
    )?;
    let fields = |kind: &'static str| {
        listing
            .lines()
            .map(|line| line.split(':'))
            .filter(move |line| line.clone().next() == Some(kind))
    };
    ensure!(
        fields("pub").count() == 1 && fields("fpr").next().and_then(|mut line| line.nth(9)) == Some(FINGERPRINT),
        "Wrong fingerprint"
    );
    Ok(())
}

/// unattended-upgrades updates in small steps and the hook runs after each. PHP must not start
/// again between two of them, when an extension can be missing.
fn wait_for_dpkg(lock: &str) -> Result<()> {
    let Ok(file) = File::open(lock) else {
        return Ok(());
    };
    let give_up = Instant::now() + Duration::from_secs(60 * 60);
    while Instant::now() < give_up {
        let mut holder: libc::flock = unsafe { std::mem::zeroed() };
        holder.l_type = libc::F_WRLCK as libc::c_short;
        ensure!(
            unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut holder) } == 0,
            "Could not read the lock of dpkg"
        );
        if holder.l_type == libc::F_UNLCK as libc::c_short {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
