//! PHP versions beside each other, from packages.sury.org.
//!
//! Only a job adds or removes packages (see [`crate::jobs`]). Updates come through
//! unattended-upgrades, and [`crate::updates`] then gives them to the running sites.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use sokmo_engine::SiteTarget;
use sokmo_engine::job::{JobProblem, OldPhp};
use sokmo_engine::php::{COMPARED, ChosenPhp, InstalledPhp, PhpDifference, PhpStatus, PhpVersion};

use crate::SYSTEMCTL;
use crate::host::{self, Host, System};
use crate::listen::Hear;
use crate::registry::{self, Record};
use crate::system::{install_files, role};

/// From https://packages.sury.org/php/apt.gpg. It expires on 4 February 2028.
const KEY: &str = include_str!("php/deb.sury.org.asc");
const FINGERPRINT: &str = "15058500A0235D97F5D10063B188E2B695BD4743";
pub const KEY_PATH: &str = "/usr/share/keyrings/sokmo-php.asc";

pub const SOURCE_PATH: &str = "/etc/apt/sources.list.d/sokmo-php.sources";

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

const APT_PATH: &str = "/etc/apt/apt.conf.d/54sokmo-php";
const APT: &str = r#"// Managed by the sokmo-agent package.
Unattended-Upgrade::Origins-Pattern { "origin=deb.sury.org,codename=${distro_codename}"; };
"#;

pub const APT_GET: &str = "/usr/bin/apt-get";
const UNITS: &str = "/etc/systemd/system";

/// What `php` is on a server with PHP. Debian's own mechanism for that name leads to it, so scripts, cron
/// and sudo find it too, and it steps back for a `php` that somebody chose or put there by hand.
const TERMINAL: &str = include_str!("php/terminal.sh");
const TERMINAL_PATH: &str = "/usr/lib/sokmo-php";
/// The version outside the folders of the sites. Everyone can read it.
const CHOICE_PATH: &str = "/etc/sokmo-php";
const KEPT_CHOICE: &str = "/var/lib/sokmo/php-terminal";
const ALTERNATIVES: &str = "/usr/bin/update-alternatives";
/// Debian gives PHP 8.5 the priority 85, and the highest one wins.
const PRIORITY: &str = "1000";

/// Closes a PHP site's folders to the web server. From Ubuntu; it is not always there.
pub const SETFACL: &str = "/usr/bin/setfacl";

pub fn execute(args: &[&str], data: &[u8]) -> Result<()> {
    ensure!(data.is_empty(), "Unexpected input");
    let php = Php::new(&System, Duration::ZERO);
    match args {
        ["status"] => crate::say(&php.inventory()?),
        ["count"] => {
            let counted = crate::usage::read(&System);
            // The count itself is right, whatever happens here.
            if let Err(error) = crate::change::share_left(&System) {
                eprintln!("Cannot share the memory between the PHP sites: {error:#}");
            }
            let refused = crate::protection::count(&System);
            counted.map(drop).and(refused)
        }
        // The units of a site ask these two, while another command can hold the locks.
        ["ready", id] => {
            if !crate::protection::files::ready(&System, id.parse()?)? {
                std::process::exit(sokmo_engine::uploads::DAMAGED);
            }
            Ok(())
        }
        ["keep", id] => crate::protection::files::keep_last(&System, id.parse()?),
        ["usage"] => crate::say(&crate::usage::read(&System)?),
        ["terminal", version] => php.choose(version.parse()?),
        ["repair"] => crate::change::repair_all(&System),
        ["extensions", "end"] => extensions::end_all_temporary(&System),
        ["extensions"] => extensions::look_after(&System, SystemTime::now().duration_since(UNIX_EPOCH)?),
        _ => bail!("Unknown operation"),
    }
}

/// Whether this server can have PHP at all.
pub fn supported(host: &impl Host) -> Result<()> {
    ensure!(role(host)?.has_sites(), "This server does not host sites");
    codename(host)?;
    Ok(())
}

/// Brings the files of a source that is in use up to date, such as a renewed key. The package's
/// postinst comes here while dpkg runs, so this never calls apt.
pub fn configure(host: &impl Host) -> Result<()> {
    if host.config(SOURCE_PATH)?.is_some() {
        write_source(host, |_| Ok(()))?;
        // A removal that waits for this very dpkg holds the lock, and looks after `php` itself.
        if let Some(_use) = host::try_lock(host.php_lock())? {
            Php::new(host, Duration::ZERO).offer()?;
        }
    }
    Ok(())
}

pub struct Php<'a, H> {
    host: &'a H,
    proc: PathBuf,
    give_up: Instant,
    pause: Duration,
    hear: Hear<'a>,
}

impl<'a, H: Host> Php<'a, H> {
    /// `patience` is how long to wait for another program that uses apt.
    pub fn new(host: &'a H, patience: Duration) -> Self {
        Self {
            host,
            proc: host.proc(),
            give_up: Instant::now() + patience,
            pause: Duration::from_secs(3),
            hear: &|_| {},
        }
    }

    /// Lets `hear` hear what apt and dpkg say, as far as [`said::worth_showing`] lets it pass.
    pub fn heard_by(self, hear: Hear<'a>) -> Self {
        Self { hear, ..self }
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
        // Both leave a package that was cut off while it was unpacked.
        let torn = self.torn();
        if torn.is_empty() {
            return Ok(());
        }
        // apt would forget the hold of a package that it installs again, or refuse them all.
        let free = torn.iter().filter(|(_, held)| !held).map(|(name, _)| name.as_str());
        let mut args = vec!["install", "-y", "--reinstall", "--no-remove", "--no-install-recommends"];
        let options = args.len();
        args.extend(free);
        if args.len() > options && !self.apt_get(&args)? && args.len() > options + 1 {
            // One that cannot be downloaded stops them all.
            for name in args.split_off(options) {
                self.apt_get(&[args.as_slice(), &[name]].concat())?;
            }
        }
        for (name, held) in self.torn() {
            // What needs it fails after this. What does not can go on.
            let told = if held {
                "Sokmo leaves it, because it is on hold. Install it again on the server, and then hold it again."
            } else {
                "Sokmo could not repair it. Install it again on the server."
            };
            (self.hear)(Some(&format!("{name} is not fully installed. {told}")));
        }
        Ok(())
    }

    /// The packages that dpkg wants installed again, and whether somebody put them on hold.
    fn torn(&self) -> Vec<(String, bool)> {
        let args = ["-W", "-f", "${binary:Package}\t${db:Status-Want}\t${db:Status-Eflag}\n"];
        let flags = self.host.exec("/usr/bin/dpkg-query", &args).unwrap_or_default();
        let marked = flags
            .lines()
            .filter_map(|line| line.strip_suffix("\treinstreq")?.split_once('\t'));
        marked
            .filter(|(name, _)| package_name(name))
            .map(|(name, want)| (name.to_owned(), want == "hold"))
            .collect()
    }

    /// Installs what is missing, and `php` stays what it was.
    fn add(&self, version: PhpVersion) -> Result<()> {
        self.locked_offer()?;
        self.add_packages(version)?;
        self.locked_offer()
    }

    fn locked_offer(&self) -> Result<()> {
        let _use = host::lock(self.host.php_lock())?;
        self.offer()
    }

    fn add_packages(&self, version: PhpVersion) -> Result<()> {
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

        write_source(self.host, |_| self.read_source(SOURCE_PATH))?;
        // The other sources have what PHP depends on. A broken one of them must not stop this.
        self.apt_get(&["update"])?;
        self.repair()?;

        self.host.exec(SYSTEMCTL, &["mask", &own_unit])?;
        ensure!(self.masked(version)?, "The package's own service is not masked");

        let packages = version.packages();
        let packages: Vec<_> = packages.iter().map(String::as_str).chain(["acl"]).collect();
        self.put_in(&packages)?;
        ensure!(self.complete(version)?, JobProblem::PackagesFailed);
        Ok(())
    }

    /// Reads one new source and nothing else.
    pub fn read_source(&self, path: &str) -> Result<()> {
        // Reads every apt file, so a mistake or a clash with another source shows here.
        self.host
            .exec("/usr/bin/apt-cache", &["policy"])
            .context(JobProblem::PackageSource)?;
        let ours = format!("Dir::Etc::sourcelist={path}");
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
    }

    /// Installs packages without taking away another one.
    pub fn put_in(&self, packages: &[&str]) -> Result<()> {
        let mut args = vec!["install", "-y", "--no-remove", "--no-install-recommends"];
        args.extend(packages);
        // A download can be stopped at any moment, so it does not belong in the part that cannot.
        let download: Vec<_> = args.iter().copied().chain(["--download-only"]).collect();
        ensure!(self.apt_get(&download)?, JobProblem::PackagesFailed);
        let _finish = FinishFirst::new();
        ensure!(self.apt_get(&args)?, JobProblem::PackagesFailed);
        Ok(())
    }

    fn take_away(&self, version: PhpVersion) -> Result<()> {
        let _use = host::lock(self.host.php_lock())?;
        ensure!(!self.in_use(version)?, JobProblem::PhpInUse);
        let chosen = self.chosen()? == Some(version);
        if chosen {
            // With the last version, `php` itself goes.
            for other in PhpVersion::ALL.into_iter().filter(|other| *other != version) {
                ensure!(self.installed(other)?.is_empty(), JobProblem::PhpInTerminal);
            }
        }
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
        if chosen {
            self.host.install(CHOICE_PATH, None)?;
        }
        self.offer()
    }

    /// Makes `version` the one that `php` runs outside the folders of the sites.
    fn choose(&self, version: PhpVersion) -> Result<()> {
        let _use = self.reserve(version)?;
        self.host.install(CHOICE_PATH, Some(&format!("{version}\n")))?;
        self.offer()
    }

    fn chosen(&self) -> Result<Option<PhpVersion>> {
        let text = self.host.config(CHOICE_PATH)?;
        Ok(text.and_then(|text| text.trim_end().parse().ok()))
    }

    /// Lets `php` lead to [`TERMINAL`]. The caller holds the lock.
    fn offer(&self) -> Result<()> {
        if self.host.check_directory("/var/lib/sokmo").is_err() || !self.host.exists(KEPT_CHOICE).unwrap_or(false) {
            return self.offer_terminal(None);
        }
        // One byte past "8.4\n" so a longer file cannot pass.
        let kept = self.host.config_start(KEPT_CHOICE, 5).ok().flatten();
        let version = kept.and_then(|text| text.strip_suffix('\n').unwrap_or(&text).parse().ok());
        self.offer_terminal(version)?;
        // Only after a successful write, so the next configure can finish an interrupted install.
        let _ = self.host.install(KEPT_CHOICE, None);
        Ok(())
    }

    fn offer_terminal(&self, kept: Option<PhpVersion>) -> Result<()> {
        // 2: nothing has the name `php`.
        let known = self.host.run(ALTERNATIVES, &["--query", "php"], &[], &[0, 2])?;
        let ours = |path: &&str| *path == TERMINAL_PATH;
        let programs: Vec<_> = known
            .lines()
            .filter_map(|line| line.strip_prefix("Alternative: "))
            .collect();
        let registered = programs.iter().any(ours);
        if programs.iter().all(ours) {
            if registered {
                self.host.exec(ALTERNATIVES, &["--remove", "php", TERMINAL_PATH])?;
                self.host.install(TERMINAL_PATH, None)?;
            }
            return Ok(());
        }
        let version = |path: &str| path.strip_prefix("/usr/bin/php")?.parse::<PhpVersion>().ok();
        let now = known.lines().find_map(|line| line.strip_prefix("Value: "));
        let before = match now.filter(|path| !ours(path)) {
            Some(path) => version(path),
            None => programs.iter().filter_map(|path| version(path)).max(),
        };
        // Someone's own PHP.
        let Some(before) = before else { return Ok(()) };
        if self.host.config(TERMINAL_PATH)?.as_deref() != Some(TERMINAL) {
            self.host.install_script(TERMINAL_PATH, TERMINAL)?;
        }
        if self.chosen()?.is_none() {
            let choice = kept.filter(|version| {
                let path = format!("/usr/bin/php{version}");
                programs.contains(&path.as_str()) && self.host.exists(&path).unwrap_or(false)
            });
            self.host
                .install(CHOICE_PATH, Some(&format!("{}\n", choice.unwrap_or(before))))?;
        }
        if !registered {
            self.host.exec(
                ALTERNATIVES,
                &["--install", "/usr/bin/php", "php", TERMINAL_PATH, PRIORITY],
            )?;
        }
        Ok(())
    }

    /// The program that answers to `php` when it is not [`TERMINAL`].
    fn other_php(&self) -> Result<Option<String>> {
        // The usual order of PATH.
        for folder in ["/usr/local/sbin", "/usr/local/bin", "/usr/sbin", "/usr/bin"] {
            let path = format!("{folder}/php");
            if self.host.exists(&path)? {
                let file = self.host.run("/usr/bin/readlink", &["-f", &path], &[], &[0, 1])?;
                let file = file.trim_end();
                return Ok((file != TERMINAL_PATH).then(|| if file.is_empty() { path } else { file.into() }));
            }
        }
        Ok(None)
    }

    /// See [`InstalledPhp::differences`]. The pool of a site sets none of these itself.
    fn differences(&self, version: PhpVersion) -> Result<Vec<PhpDifference>> {
        let web = self.host.exec(&format!("/usr/sbin/php-fpm{version}"), &["-i"])?;
        let terminal = self.host.exec(&format!("/usr/bin/php{version}"), &["-i"])?;
        let mut differences = Vec::new();
        for name in COMPARED {
            let read = |info: &str| {
                let value = info
                    .lines()
                    .find_map(|line| line.strip_prefix(name)?.strip_prefix(" => "));
                value
                    .and_then(|value| Some(value.split(" => ").next()?.to_owned()))
                    .with_context(|| format!("PHP {version} does not show {name}"))
            };
            let (web, terminal) = (read(&web)?, read(&terminal)?);
            if web != terminal {
                differences.push(PhpDifference {
                    setting: name.into(),
                    web,
                    terminal,
                });
            }
        }
        Ok(differences)
    }

    fn inventory(&self) -> Result<PhpStatus> {
        let inventory = registry::inventory(self.host)?;
        // An older panel could offer to remove a version if a site were missing.
        ensure!(!inventory.missing, "{}", inventory.errors.join(" "));
        let mut status = self.status(&inventory.records)?;
        status.record_errors = inventory.errors;
        Ok(status)
    }

    fn status(&self, records: &[Record]) -> Result<PhpStatus> {
        let processes = self.processes()?;
        let mut versions = Vec::new();
        let mut packages = BTreeMap::new();
        for version in PhpVersion::ALL {
            let installed = self.installed(version)?;
            if installed.is_empty() {
                continue;
            }
            packages.insert(version, installed.iter().map(|package| package.name.clone()).collect());
            let units = self.units(version)?;
            let sites = sites(records, &units, version)?;
            let ready = self.has_all(version, &installed)?;
            versions.push(InstalledPhp {
                version,
                release: installed
                    .iter()
                    .find(|package| package.name.ends_with("-common"))
                    .and_then(|package| Some(package.release.split(['-', '+', '~']).next()?.into())),
                ready,
                in_use: !sites.is_empty() || !units.is_empty() || processes.contains(&version),
                sites,
                differences: if ready { self.differences(version).ok() } else { None },
            });
        }
        let suggested = versions
            .iter()
            .filter(|php| php.ready)
            .max_by_key(|php| (php.sites.len(), php.version))
            .map(|php| php.version);
        Ok(PhpStatus {
            terminal: self.chosen()?,
            suggested,
            other_php: if versions.is_empty() { None } else { self.other_php()? },
            versions: versions.into(),
            settings: records
                .iter()
                .filter(|record| !record.site.php_settings.is_default())
                .map(|record| ChosenPhp {
                    site: record.site.id,
                    settings: record.site.php_settings,
                })
                .collect::<Vec<_>>()
                .into(),
            extensions: self.version_extensions(&packages)?.into(),
            record_errors: Vec::new(),
            site_extensions: self.site_extensions(records)?.into(),
        })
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
    pub fn reserve(&self, version: PhpVersion) -> Result<host::Lock> {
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
        Ok(!self.units(version)?.is_empty() || self.processes()?.contains(&version))
    }

    /// Unit files that name the version, also of stopped services, and registered sites: the units of
    /// one can still be missing.
    fn units(&self, version: PhpVersion) -> Result<Vec<String>> {
        let cli = format!("bin/php{version}");
        let fpm = format!("bin/php-fpm{version}");
        let site = format!(r#""php":"{version}""#);
        // A command that was killed while it wrote a file leaves a copy that no site uses.
        let mut args = vec!["-rlsF", "--exclude=.tmp*", "-e", &cli, "-e", &fpm, "-e", &site, UNITS];
        if self.host.exists(registry::DIR)? {
            args.push(registry::DIR);
        }
        let found = self.host.run("/usr/bin/grep", &args, &[], &[0, 1])?;
        Ok(found.lines().map(String::from).collect())
    }

    /// What still runs on `version` for one site, by its units. A site that shares the account is not
    /// counted; a command in a login session is, because nothing tells whose it is.
    pub fn left(&self, version: PhpVersion, site: &SiteTarget, uid: u32) -> Result<OldPhp> {
        let mut left = OldPhp::default();
        let worker = format!("{}-worker@", site.slug());
        for (process, _) in self.running()?.into_iter().filter(|(_, found)| *found == version) {
            let (Ok(group), Ok(owner)) = (fs::read_to_string(process.join("cgroup")), fs::metadata(&process)) else {
                continue;
            };
            let unit = group.trim_end().rsplit('/').next().unwrap_or_default();
            if unit == site.web_unit() {
                left.web += 1;
            } else if unit.starts_with(&worker) {
                left.workers += 1;
            } else if unit == site.scheduler_unit() {
                left.scheduler += 1;
            } else if owner.uid() == uid && !group.contains("sokmo-sites.slice/") {
                left.other += 1;
            }
        }
        Ok(left)
    }

    /// The versions that a running process uses.
    fn processes(&self) -> Result<Vec<PhpVersion>> {
        Ok(self.running()?.into_iter().map(|(_, version)| version).collect())
    }

    /// Every process that runs PHP, as its folder in `/proc`.
    fn running(&self) -> Result<Vec<(PathBuf, PhpVersion)>> {
        let mut processes = Vec::new();
        for entry in fs::read_dir(&self.proc)? {
            let entry = entry?;
            if entry
                .file_name()
                .to_str()
                .is_none_or(|name| name.parse::<u32>().is_err())
            {
                continue;
            }
            // It can end at any moment, and a kernel thread has no files.
            if let Ok(maps) = fs::read(entry.path().join("maps"))
                && let Some(version) = running(&String::from_utf8_lossy(&maps))
            {
                processes.push((entry.path(), version));
            }
        }
        Ok(processes)
    }

    pub fn apt_get(&self, args: &[&str]) -> Result<bool> {
        Ok(self.apt_errors(args)?.0)
    }

    /// Whether apt-get ended well, and its errors in English.
    pub fn apt_errors(&self, args: &[&str]) -> Result<(bool, String)> {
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
    fn apt(&self, program: &str, args: &[&str]) -> Result<(bool, String)> {
        loop {
            ensure!(!STOPPED.load(Ordering::Relaxed), "Stopped");
            let (succeeded, errors) = self.host.packages(program, args, &|line| match line {
                Some(line) => {
                    if let Some(line) = said::worth_showing(line).filter(|line| !busy(line)) {
                        (self.hear)(Some(&line));
                    }
                }
                None => (self.hear)(None),
            })?;
            if succeeded || !busy(&errors) {
                return Ok((succeeded, errors));
            }
            (self.hear)(Some("Waiting: another program installs packages on this server"));
            ensure!(Instant::now() < self.give_up, JobProblem::PackagesBusy);
            std::thread::sleep(self.pause);
        }
    }
}

/// apt takes a leading dash as an option and a trailing one as a request to remove.
fn package_name(name: &str) -> bool {
    let letter_or_digit = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    let valid = |part: &str, signs: &str| {
        part.starts_with(letter_or_digit)
            && !part.ends_with('-')
            && part.chars().all(|c| letter_or_digit(c) || signs.contains(c))
    };
    match name.split_once(':') {
        Some((name, arch)) => valid(name, "+.-") && valid(arch, "-"),
        None => valid(name, "+.-"),
    }
}

/// Whether apt or dpkg gave up because another program works with packages.
pub fn busy(errors: &str) -> bool {
    [
        "Could not get lock",
        " lock was locked by ",
        // After `DPkg::Lock::Timeout`, for the two locks that it covers.
        ", is another process using it?",
    ]
    .iter()
    .any(|words| errors.contains(words))
}

struct Package {
    name: String,
    finished: bool,
    release: String,
}

/// The PHP version whose code a process uses. Reads `/proc/<pid>/maps`.
fn running(maps: &str) -> Option<PhpVersion> {
    maps.lines()
        .filter_map(|line| Some(&line[line.find('/')?..]))
        .find_map(|file| {
            let name = file.trim_end_matches(" (deleted)").strip_prefix("/usr/")?;
            let name = name.rsplit('/').next()?.trim_end_matches(".so");
            PhpVersion::ALL
                .into_iter()
                .find(|version| name.strip_suffix(version.as_str()).is_some_and(|n| n.contains("php")))
        })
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
        // SAFETY: stop has the C signal handler signature and only sets an atomic flag.
        Self(unsafe { libc::signal(libc::SIGTERM, stop as *const () as libc::sighandler_t) })
    }
}

impl Drop for FinishFirst {
    fn drop(&mut self) {
        // SAFETY: this restores the disposition returned by signal for SIGTERM.
        unsafe { libc::signal(libc::SIGTERM, self.0) };
    }
}

/// A stop during the work with packages only set a flag, and more work comes after it.
pub fn go_on() -> Result<()> {
    ensure!(!STOPPED.load(Ordering::Relaxed), "Stopped");
    Ok(())
}

/// After a stop the job must not decide on a result: systemd knows why it ended.
pub fn with_reason(error: anyhow::Error) -> anyhow::Error {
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

fn sites(records: &[Record], units: &[String], version: PhpVersion) -> Result<Vec<u64>> {
    let mut ids = Vec::new();
    for record in records {
        let site = record.site.target()?;
        let own = [site.web_unit(), site.worker_template_unit(), site.scheduler_unit()];
        if site.php == Some(version)
            || units.contains(&registry::path(site.id))
            || own.iter().any(|name| units.contains(&format!("{UNITS}/{name}")))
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

pub fn codename(host: &impl Host) -> Result<&'static str> {
    let release = host.config("/usr/lib/os-release")?.unwrap_or_default();
    ["noble", "resolute"]
        .into_iter()
        .find(|name| release.lines().any(|line| line == format!("VERSION_CODENAME={name}")))
        .context("This needs Ubuntu 24.04 or 26.04")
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
    check_key(host, KEY, FINGERPRINT).context(JobProblem::WrongKey)?;
    let files = source_files(codename(host)?);
    install_files(
        host,
        files.iter().map(|(path, content)| (*path, Some(content.as_str()))),
        check,
    )
}

/// Whether a built-in key is one key, the expected one.
pub fn check_key(host: &impl Host, key: &str, fingerprint: &str) -> Result<()> {
    let listing = crate::updates::keys::listing(host, None, key.as_bytes())?;
    let fields = |kind: &'static str| {
        listing
            .lines()
            .map(|line| line.split(':'))
            .filter(move |line| line.clone().next() == Some(kind))
    };
    ensure!(
        fields("pub").count() == 1 && fields("fpr").next().and_then(|mut line| line.nth(9)) == Some(fingerprint),
        "Wrong fingerprint"
    );
    Ok(())
}

/// unattended-upgrades updates in small steps and the hook runs after each. PHP must not start
/// again between two of them, when an extension can be missing.
///
/// `look` is asked again and again while this waits. `false`: dpkg still works after all this time.
pub fn while_dpkg_works(
    lock: impl AsRef<Path>,
    patience: Duration,
    mut look: impl FnMut() -> Result<()>,
) -> Result<bool> {
    let Some(file) = dpkg_lock(lock)? else {
        return Ok(true);
    };
    let give_up = Instant::now() + patience;
    while is_held(&file)? {
        if Instant::now() >= give_up {
            return Ok(false);
        }
        look()?;
        std::thread::sleep(Duration::from_secs(1));
    }
    Ok(true)
}

/// Whether apt or dpkg is at work.
pub fn dpkg_is_busy(lock: impl AsRef<Path>) -> Result<bool> {
    match dpkg_lock(lock)? {
        Some(file) => is_held(&file),
        None => Ok(false),
    }
}

fn dpkg_lock(lock: impl AsRef<Path>) -> Result<Option<File>> {
    match File::open(lock) {
        Ok(file) => Ok(Some(file)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context("Could not open the dpkg lock. Check access to the lock file and try again."),
    }
}

fn is_held(file: &File) -> Result<bool> {
    // SAFETY: flock contains integer fields, all valid at zero.
    let mut holder: libc::flock = unsafe { std::mem::zeroed() };
    holder.l_type = libc::F_WRLCK as libc::c_short;
    ensure!(
        // SAFETY: file stays open and holder is a writable flock for the duration of the call.
        unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut holder) } == 0,
        "Could not read the dpkg lock. Try again later."
    );
    Ok(holder.l_type != libc::F_UNLCK as libc::c_short)
}

pub mod cache;
pub mod extensions;
mod said;

#[cfg(test)]
mod tests;
