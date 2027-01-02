use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap},
};

use sokmo_engine::database::DatabaseKind;

use super::ssh::{SSH_KEYS_ONLY, SSH_POLICY, SSHD_CONF, SSHD_CONF_PATH};
use super::*;

/// An apt-get that fails like the real one while the lists are locked.
fn apt_get(dir: &std::path::Path) -> String {
    let program = dir.join("apt-get");
    let script = format!(
        "#!/bin/sh\necho \"$*\" >> {0}/asked\n[ -e {0}/lock ] || exit 0\n\
         echo 'E: Could not get lock /var/lib/apt/lists/lock. It is held by process 7 (apt-get)' >&2\nexit 100\n",
        dir.display()
    );
    sokmo_engine::runner::write_program(&program, script).unwrap();
    program.display().to_string()
}

#[test]
fn an_update_waits_while_the_package_lists_are_locked() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let program = apt_get(dir.path());
    let lock = dir.path().join("lock");
    fs::write(&lock, "")?;
    let other = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        fs::remove_file(lock)
    });
    apt(
        &program,
        "update",
        &["-o", "APT::Get::List-Cleanup=0"],
        Duration::from_secs(60),
    )?;
    other.join().unwrap()?;
    let asked = fs::read_to_string(dir.path().join("asked"))?;
    let mut waits = Vec::new();
    for line in asked.lines() {
        let words = line.strip_prefix("-q -o DPkg::Lock::Timeout=").context("no wait")?;
        let (wait, rest) = words.split_once(' ').context("no step")?;
        assert_eq!(rest, "update -o APT::Get::List-Cleanup=0");
        waits.push(wait.parse::<u64>()?);
    }
    // One deadline for all tries: each waits only for what is left.
    assert!(waits.len() > 1 && waits[0] <= 60, "{waits:?}");
    assert!(waits.windows(2).all(|two| two[1] < two[0]), "{waits:?}");
    Ok(())
}

/// The panel shows only the last line of a command that failed.
#[test]
fn the_last_line_of_a_failed_update_names_its_step() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let program = dir.path().join("apt-get");
    sokmo_engine::runner::write_program(
        &program,
        "#!/bin/sh\necho 'W: Some index files are old.\nE: Could not get lock /x. It is held by process 7 (apt-get)\n\
         N: Be aware of this.\nE: Unable to lock directory /var/lib/apt/lists/' >&2\nexit 100\n",
    )
    .unwrap();
    let error = apt(program.to_str().unwrap(), "update", &[], Duration::ZERO).unwrap_err();
    assert_eq!(
        format!("Error: {error:?}").lines().last().unwrap(),
        "Error: apt-get update failed: E: Could not get lock /x. It is held by process 7 (apt-get) \
         E: Unable to lock directory /var/lib/apt/lists/"
    );
    Ok(())
}

#[test]
fn an_update_that_waited_too_long_names_its_step() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let program = apt_get(dir.path());
    fs::write(dir.path().join("lock"), "")?;
    let error = apt(&program, "update", &["-o", "APT::Get::List-Cleanup=0"], Duration::ZERO).unwrap_err();
    assert!(
        error
            .to_string()
            .starts_with("apt-get update failed: E: Could not get lock"),
        "{error}"
    );
    Ok(())
}

#[test]
fn the_sudoers_rule_allows_only_the_helper_and_dash() {
    let rules: Vec<_> = SUDOERS.lines().filter(|line| line.starts_with("sokmo")).collect();
    assert_eq!(
        rules,
        [
            "sokmo ALL=(root) NOPASSWD: NOSETENV: /usr/sbin/sokmo-agent",
            "sokmo ALL=(%sokmo-sites) NOPASSWD: NOSETENV: /usr/bin/dash",
        ]
    );
}

#[test]
fn the_pin_lets_sokmo_supply_only_the_helper_and_nobody_else_supply_it() {
    let stanzas: Vec<_> = APT_PIN.split("\n\n").collect();
    assert_eq!(stanzas.len(), 3);
    assert!(
        stanzas[0].contains("Package: sokmo-agent")
            && stanzas[0].contains("Pin: origin apt.sokmo.io")
            && stanzas[0].contains("500")
    );
    assert!(
        stanzas[1].contains("Package: sokmo-agent")
            && stanzas[1].contains("Pin: version *")
            && stanzas[1].contains("-1")
    );
    assert!(stanzas[2].contains("Package: *") && stanzas[2].contains("-1"));
}

#[test]
fn the_sshd_rule_ends_its_match_blocks() {
    assert!(SSHD_CONF.contains("AllowTcpForwarding local"));
    assert!(SSHD_CONF.contains("PermitOpen 127.0.0.1:5432"));
    assert!(SSHD_CONF.contains("PermitListen none"));
    assert!(SSHD_CONF.contains("AllowStreamLocalForwarding no"));
    assert!(SSHD_CONF.trim_end().ends_with("Match all"));
    assert_eq!(
        SSHD_CONF
            .matches("AuthorizedKeysFile /etc/ssh/sokmo/authorized_keys/%u")
            .count(),
        2
    );
}

/// What Ubuntu, the packages, the set-up of the panel and `configure` itself make. Nothing can be written
/// to another folder before the agent makes it. A site's own folders in `/home` are not looked at.
const FOLDERS: &[&str] = &[
    "/etc",
    "/etc/apt/apt.conf.d",
    "/etc/caddy",
    "/etc/caddy/sites",
    "/etc/cron.d",
    "/etc/needrestart/conf.d",
    "/etc/nginx",
    "/etc/nginx/sites",
    "/etc/postgresql/18/main",
    "/etc/postgresql/18/main/conf.d",
    "/etc/ssh/sokmo/authorized_keys",
    "/etc/ssh/sshd_config.d",
    "/etc/sudoers.d",
    "/etc/sysctl.d",
    "/etc/systemd/system",
    "/run",
    "/var/lib/sokmo",
    "/var/lib/sokmo/sites",
];

/// A part of a call, and what happens during it.
type Meanwhile = (&'static str, fn(&Machine) -> Result<()>);

#[derive(Default)]
struct Machine {
    files: RefCell<HashMap<String, String>>,
    calls: RefCell<Vec<String>>,
    /// The folders that the agent made. The others are [`FOLDERS`].
    folders: RefCell<BTreeSet<String>>,
    reject: Cell<&'static str>,
    /// A person replaces the schedule while the agent checks the local time.
    replacement_reboot: Cell<Option<&'static str>>,
    /// Now, and the restart time of yesterday, today and tomorrow, in seconds since 1970.
    nights: Cell<Option<[Option<u64>; 4]>>,
    /// The database of the site goes away while somebody reads it.
    leaves: Cell<bool>,
    /// How many files can still be written before the power goes. After that nothing works.
    power: Cell<Option<usize>>,
    /// The same, for files and commands together.
    steps: Cell<Option<usize>>,
    cut_before_restart: Cell<bool>,
    four_workers: Cell<bool>,
    deployed: Cell<bool>,
    /// What systemd says to this question about a unit.
    answers: Cell<Option<(&'static str, &'static str)>>,
    /// What happens while systemd is at work on the first call with this.
    meanwhile: Cell<Option<Meanwhile>>,
    /// Whether other sites waited for the locks during a restart.
    others_waited: Cell<bool>,
    /// Whether a command finds the records of the sites by itself.
    known: Cell<bool>,
    /// The files as the programs read them last.
    loaded: RefCell<BTreeMap<String, String>>,
    /// Each timer keeps the schedule it had at its last start.
    schedules: RefCell<BTreeMap<String, String>>,
    /// The disk is full when the record of a site is saved for the last time.
    full: Cell<bool>,
    /// What dpkg says about the agent.
    package: Cell<&'static str>,
    /// What stands beside a file while it changes.
    beside: RefCell<BTreeMap<String, String>>,
    /// So many files can still be written. Commands and removals need no room.
    room: Cell<Option<usize>>,
    /// Units of the agent that are not enabled, and ones that do not run.
    disabled: RefCell<BTreeSet<String>>,
    stopped: RefCell<BTreeSet<String>>,
    units: RefCell<HashMap<String, units::Unit>>,
    shop: Cell<bool>,
    deleted: Cell<bool>,
    private_group: Cell<bool>,
    group: Cell<&'static str>,
    joined: Cell<bool>,
    swap: Cell<Option<&'static str>>,
    pending: Cell<bool>,
    unused: Cell<Option<bool>>,
    listen: Cell<&'static str>,
    /// PostgreSQL started before the server had its private address.
    early: Cell<bool>,
    /// The addresses in PostgreSQL's files, when they are other ones than it has now.
    next_listen: RefCell<Option<String>>,
    /// Somebody gave PostgreSQL another certificate with `ALTER SYSTEM`.
    other_tls: Cell<bool>,
    /// The certificate and the key that PostgreSQL would start with are not of one pair.
    mixed_tls: Cell<bool>,
    /// The key has a password.
    locked_key: Cell<bool>,
    /// PostgreSQL refuses a pg_hba.conf with this.
    bad_hba: Cell<Option<&'static str>>,
    foreign_role: Cell<bool>,
    shop_database: Cell<bool>,
    connection: Cell<Option<std::io::ErrorKind>>,
    /// What PostgreSQL says about the other databases of the site's role.
    copies: Cell<&'static str>,
    preload: Cell<&'static str>,
    override_preload: Cell<bool>,
    invalid_peer: Cell<bool>,
    deny_root_keys: Cell<bool>,
    agent_login: RefCell<Option<String>>,
    root_login_no: Cell<bool>,
    modern_root_login: Cell<bool>,
    guard_enabled: Cell<bool>,
    live_rules: RefCell<String>,
    php: Cell<bool>,
    memory: Option<&'static str>,
    status_time: Cell<Duration>,
    php_lock: std::cell::OnceCell<tempfile::NamedTempFile>,
    locks: std::cell::OnceCell<tempfile::TempDir>,
    /// The file system in memory for what Nginx refused. With `no_mount` it cannot start.
    mounted: Cell<bool>,
    no_mount: Cell<bool>,
    links: RefCell<BTreeMap<String, String>>,
    /// What the web server wrote.
    refused: RefCell<Vec<u8>>,
    /// The web server refuses the file of the first site when this is in it.
    bad_site: Cell<Option<&'static str>>,
    /// The folder of the first site in `/run`.
    run: std::cell::OnceCell<tempfile::TempDir>,
    /// When the pool of the first site changed last.
    pool_changed: Cell<Option<u64>>,
    /// Somebody else took a file away, so it can be missing while PHP loads it.
    gone: Cell<bool>,
    /// What an app of the first site has in `public/.user.ini`.
    user_ini: Cell<&'static str>,
    /// The site cannot read [`CHECK`]. A new file is right again.
    unreadable: Cell<bool>,
    /// Others can write to [`CHECK`], so the agent reads nothing from it. A new file is right again.
    open: Cell<bool>,
    /// Nobody can write or remove this file.
    stuck: Cell<&'static str>,
    /// This file is written, and then the folder cannot be saved.
    unsynced: Cell<&'static str>,
}

const POOL: &str = "/etc/systemd/system/app-1-web.conf";
/// PHP answers nothing without it when the pool names it.
const CHECK: &str = "/etc/systemd/system/app-1-web.php";

impl Machine {
    fn grant_sql(&self, sql: &str) -> Result<()> {
        if !sql.contains("CREATE DATABASE") {
            return Ok(());
        }
        if let Some(kind) = self.connection.get() {
            return Err(std::io::Error::from(kind).into());
        }
        let step = self.reject.get();
        if !step.is_empty()
            && let Some((done, _)) = sql.split_once(step)
        {
            self.shop_database.set(done.contains("\\gexec"));
            if step == "CREATE DATABASE" {
                self.power.set(Some(0));
            }
            bail!("Statement failed");
        }
        self.shop_database.set(true);
        Ok(())
    }

    fn take_room(&self) -> Result<()> {
        if let Some(left) = self.room.get() {
            self.room
                .set(Some(left.checked_sub(1).context("No space left on device")?));
        }
        Ok(())
    }

    fn step(&self) -> Result<()> {
        if let Some(left) = self.steps.get() {
            self.steps.set(Some(left.checked_sub(1).context("cut off")?));
        }
        Ok(())
    }

    fn load(&self, of: impl Fn(&str) -> bool) {
        let mut loaded = self.loaded.borrow_mut();
        loaded.retain(|path, _| !of(path));
        let files = self.files.borrow();
        let read = files.iter().filter(|(path, _)| of(path));
        loaded.extend(read.map(|(path, text)| (path.clone(), text.clone())));
    }

    /// Whether PHP answers every request with an error after its next start.
    fn no_answer(&self) -> bool {
        self.names_check() && (self.unreadable.get() || !self.files.borrow().contains_key(CHECK))
    }

    /// Whether the PHP that runs loads the check of uploaded files.
    fn names_check(&self) -> bool {
        self.loaded.borrow().get(POOL).is_some_and(|pool| pool.contains(CHECK))
    }

    fn uploads_log(&self) -> std::path::PathBuf {
        let folder = self.run.get_or_init(|| tempfile::tempdir().unwrap());
        folder.path().join("uploads.log")
    }

    /// The files that a program does not have as they are on the disk.
    fn not_loaded(&self) -> Vec<String> {
        let files = self.files.borrow();
        let loaded = self.loaded.borrow();
        let read = |path: &&String| {
            path.starts_with("/etc/caddy/")
                || path.as_str() == POOL
                || (path.as_str() == CHECK && self.names_check())
                || path.ends_with("-sokmo-restart.conf")
        };
        let paths: BTreeSet<&String> = files.keys().chain(loaded.keys()).filter(read).collect();
        paths
            .into_iter()
            .filter(|path| files.get(*path) != loaded.get(*path))
            .cloned()
            .collect()
    }
}

impl Host for Machine {
    fn outcome(&self, program: &str, _: &[&str]) -> Result<(bool, String)> {
        bail!("Unexpected {program}")
    }
    fn stream(&self, program: &str, _: &[String], _: &[u8]) -> Result<i32> {
        bail!("Unexpected {program}")
    }
    fn now(&self) -> Result<u64> {
        Ok(1_798_531_200) // 29 Dec 2026, 08:00 UTC
    }

    fn send_certificate(&self, pem: &str) -> Result<()> {
        assert_eq!(pem, "pg-ca.pem");
        ensure!(self.reject.get() != "send certificate", "Broken pipe");
        Ok(())
    }

    fn names(&self, folder: &str) -> Result<Vec<String>> {
        Ok(self
            .files
            .borrow()
            .keys()
            .filter_map(|path| path.strip_prefix(folder)?.strip_prefix('/').map(str::to_owned))
            .collect())
    }
    fn records(&self) -> Result<Vec<registry::Record>> {
        self.entries()?.into_iter().map(|(_, record)| record).collect()
    }
    fn web_page(&self, _: u16, _: &str, _: &str, _: std::time::Duration) -> Result<u16> {
        Ok(302)
    }
    fn fpm_status(&self, socket: &str, _: u32, limit: Duration) -> Result<String> {
        assert!(!limit.is_zero() && limit <= crate::usage::STATUS);
        self.status_time.set(self.status_time.get() + limit);
        self.calls.borrow_mut().push(socket.into());
        self.config(socket)?.context("No answer")
    }
    fn php_lock(&self) -> std::path::PathBuf {
        let lock = self.php_lock.get_or_init(|| tempfile::NamedTempFile::new().unwrap());
        lock.path().into()
    }
    fn daily_lock(&self) -> std::path::PathBuf {
        self.lock_dir().join("daily_lock")
    }
    fn lock_dir(&self) -> std::path::PathBuf {
        self.locks.get_or_init(|| tempfile::tempdir().unwrap()).path().into()
    }
    fn kill_user_slice(&self, _: u32) -> Result<()> {
        Ok(())
    }
    fn user_slice_processes(&self, _: u32) -> Result<usize> {
        Ok(0)
    }
    fn check_directory(&self, _: &str) -> Result<()> {
        Ok(())
    }
    fn link(&self, folder: &str, links: &BTreeMap<String, String>) -> Result<()> {
        if folder != "/var/lib/sokmo/refused" {
            return crate::host::link(self, folder, links);
        }
        assert!(!self.mounted.get(), "the link belongs under the mount");
        self.calls.borrow_mut().push(format!("link {folder}"));
        self.links.replace(links.clone());
        Ok(())
    }
    fn entries(&self) -> Result<Vec<(String, Result<registry::Record>)>> {
        Ok((1..=3)
            .filter(|_| self.known.get())
            .filter_map(|id| {
                registry::one(self, id)
                    .transpose()
                    .map(|record| (registry::path(id), record))
            })
            .collect())
    }
    fn refused(&self, _: WebServer) -> Result<crate::protection::Lines> {
        let mut lines = crate::protection::Lines::default();
        lines.text = self.refused.borrow().clone();
        Ok(lines)
    }
    fn uploads(&self, path: &str, owner: u32) -> Result<crate::protection::Lines> {
        if path != "/run/app-1-web/uploads.log" {
            return Ok(Default::default());
        }
        assert_eq!(owner, 1236);
        let log = self.uploads_log();
        let owner = fs::metadata(log.parent().unwrap())?.uid();
        crate::protection::files::read(&log, owner)
    }
    fn owner(&self, path: &str) -> Result<Option<crate::host::Owner>> {
        if path == CHECK {
            return Ok(self.exists(path)?.then_some(crate::host::Owner {
                uid: 0,
                gid: 0,
                mode: if self.unreadable.get() { 0o600 } else { 0o644 },
                changed: 0,
            }));
        }
        Ok(self
            .pool_changed
            .get()
            .filter(|_| path == POOL)
            .map(|changed| crate::host::Owner {
                uid: 0,
                gid: 0,
                mode: 0o644,
                changed: changed.try_into().unwrap(),
            }))
    }
    fn read_from_home(&self, path: &str, _: u32, _: u64) -> Result<Option<String>> {
        assert!(path.ends_with("/current/public/.user.ini"), "{path}");
        Ok(Some(self.user_ini.get().into()).filter(|text: &String| !text.is_empty()))
    }
    fn forget_refused(&self, _: &crate::protection::Lines) -> Result<()> {
        self.refused.take();
        Ok(())
    }
    fn config_lossy(&self, path: &str) -> Result<Option<String>> {
        ensure!(!(path == CHECK && self.open.get()), "Unsafe file {path}");
        Ok(self.files.borrow().get(path).cloned())
    }
    fn config_start(&self, path: &str, most: u64) -> Result<Option<String>> {
        let mut text = self.config_lossy(path)?;
        if let Some(text) = &mut text {
            text.truncate(text.floor_char_boundary(most as usize));
        }
        Ok(text)
    }
    fn config(&self, path: &str) -> Result<Option<String>> {
        let text = self.config_lossy(path)?;
        // Stands for a byte that is no UTF-8.
        ensure!(
            !text.as_ref().is_some_and(|text| text.contains('\u{FFFD}')),
            "stream did not contain valid UTF-8"
        );
        Ok(text)
    }
    fn exists(&self, path: &str) -> Result<bool> {
        Ok(path.ends_with("pg_stat_statements.so")
            || (path == crate::php::SETFACL && self.php.get())
            || self.folders.borrow().contains(path)
            || self.files.borrow().contains_key(path))
    }
    fn install(&self, path: &str, content: Option<&str>) -> Result<()> {
        if let Some(left) = self.power.get() {
            self.power.set(Some(left.checked_sub(1).context("no power")?));
        }
        if content.is_some() {
            self.take_room()?;
        }
        self.step()?;
        ensure!(path != self.stuck.get(), "Operation not permitted");
        self.calls.borrow_mut().push(format!("write {path}"));
        if path == CHECK {
            self.unreadable.set(false);
            self.open.set(false);
        }
        if let Some((folder, _)) = path
            .rsplit_once('/')
            .filter(|_| path.starts_with('/') && !path.starts_with("/home/"))
        {
            ensure!(
                FOLDERS.contains(&folder) || self.folders.borrow().contains(folder),
                "No such file or directory: {folder}"
            );
        }
        if let Some(text) = content {
            self.files.borrow_mut().insert(path.into(), text.into());
        } else {
            self.files.borrow_mut().remove(path);
        }
        ensure!(path != self.unsynced.get(), "Input/output error");
        Ok(())
    }
    fn keep(&self, path: &str) -> Result<()> {
        ensure!(self.power.get() != Some(0), "no power");
        self.take_room()?;
        self.step()?;
        let text = self.files.borrow().get(path).cloned().context("missing file")?;
        self.beside.borrow_mut().insert(path.into(), text);
        Ok(())
    }
    fn put_back(&self, path: &str, old: &str) -> Result<bool> {
        ensure!(self.power.get() != Some(0), "no power");
        self.step()?;
        ensure!(path != self.stuck.get(), "Operation not permitted");
        if self.beside.borrow().get(path).map(String::as_str) != Some(old) {
            return Ok(false);
        }
        self.calls.borrow_mut().push(format!("put back {path}"));
        self.beside.borrow_mut().remove(path);
        self.files.borrow_mut().insert(path.into(), old.into());
        Ok(true)
    }
    fn forget(&self, path: &str) -> Result<()> {
        ensure!(self.power.get() != Some(0), "no power");
        self.step()?;
        self.beside.borrow_mut().remove(path);
        Ok(())
    }
    fn save(&self, path: &str, data: &[u8]) -> Result<()> {
        ensure!(path != self.reject.get(), "Could not save\n{path}");
        let data = std::str::from_utf8(data)?;
        let last = path == registry::path(1) && !data.contains("\"coming\"");
        ensure!(!(self.full.get() && last), "No space left on device");
        self.install(path, Some(data))
    }
    fn check_home(&self, _: &str, _: u32, _: u32, _: bool) -> Result<()> {
        Ok(())
    }
    fn run(&self, program: &str, args: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
        let call = format!("{program} {}", args.join(" "));
        if program == SYSTEMCTL && args.first() == Some(&"try-restart") && self.cut_before_restart.take() {
            self.steps.set(Some(0));
        }
        if program == SYSTEMCTL && args.first() == Some(&"try-restart") {
            let lock = crate::host::try_lock(self.lock_dir().join("sokmo-agent.lock"))?;
            self.others_waited.set(lock.is_none());
        }
        ensure!(self.power.get() != Some(0), "no power");
        self.step()?;
        self.calls.borrow_mut().push(call.clone());
        if let Some((_, happens)) = self.meanwhile.get().filter(|(at, _)| call.contains(at)) {
            self.meanwhile.set(None);
            happens(self)?;
        }
        if !self.reject.get().is_empty() && call.contains(self.reject.get()) {
            bail!("rejected {call}")
        }
        if let Some(bad) = self
            .bad_site
            .get()
            .filter(|_| matches!(program, "/usr/bin/caddy" | "/usr/sbin/nginx"))
        {
            let files = self.files.borrow();
            let site = |path: &str| path.starts_with("/etc/") && path.contains("/sites/app-1.");
            ensure!(
                !files.iter().any(|(path, text)| site(path) && text.contains(bad)),
                "bad file of a site"
            );
        }
        if let Some((_, answer)) = self.answers.get().filter(|(asked, _)| call.ends_with(asked)) {
            return Ok(format!("{answer}\n"));
        }
        // It only ends a program that takes too long.
        let (program, args) = match args {
            [_, _, asked, rest @ ..] if program == "/usr/bin/timeout" && *asked == "/usr/sbin/runuser" => {
                (*asked, rest)
            }
            _ => (program, args),
        };
        if call == "/usr/bin/systemctl reload caddy" {
            self.load(|path| path.starts_with("/etc/caddy/"));
        }
        if program == SYSTEMCTL {
            self.load_units(args);
            if let Some(state) = self.site_units(args) {
                return Ok(state.into());
            }
        }
        let starts = ["try-reload-or-restart", "try-restart", "restart"];
        if program == SYSTEMCTL && starts.contains(&args[0]) && args.contains(&"app-1-web.service") {
            // As the unit does it, before PHP reads anything.
            let unit = self
                .files
                .borrow()
                .get("/etc/systemd/system/app-1-web.service")
                .cloned();
            if unit.is_some_and(|unit| unit.contains("php ready 1")) {
                let ready = crate::protection::files::ready(self, 1).unwrap_or(true);
                ensure!(ready || !args[0].contains("reload"), "the unit refuses the reload");
            }
            self.load(|path| path == POOL || path == CHECK);
        }
        if call == "/usr/bin/systemctl disable --now app-1-web.service" {
            self.loaded.borrow_mut().remove(POOL);
        }
        ensure!(
            !self.names_check() || self.files.borrow().contains_key(CHECK) || self.gone.get(),
            "PHP answers nothing"
        );
        if program == SYSTEMCTL
            && let Some(unit) = args.last().filter(|name| name.starts_with("sokmo-"))
        {
            let (mut disabled, mut stopped) = (self.disabled.borrow_mut(), self.stopped.borrow_mut());
            match args[0] {
                "is-enabled" if disabled.contains(*unit) => return Ok("disabled\n".into()),
                "is-active" if stopped.contains(*unit) => return Ok("inactive\n".into()),
                "enable" | "reenable" | "restart" => {
                    if args[0] != "restart" {
                        disabled.remove(*unit);
                    }
                    let waits = *unit == "sokmo-php-extensions.timer" && !self.exists(EXTENSIONS)?;
                    if (args[0] == "restart" || args.contains(&"--now")) && !waits {
                        stopped.remove(*unit);
                    }
                    if args[0] == "enable" && *unit != "sokmo-guard.service" {
                        return Ok(String::new());
                    }
                }
                _ => {}
            }
        }
        let output = match (program, args[0]) {
            (SYSTEMCTL, action) if args.last() == Some(&"var-lib-sokmo-refused.mount") => match action {
                "enable" => {
                    ensure!(!self.no_mount.get(), "Unit entered failed state.");
                    assert!(!self.links.borrow().is_empty(), "nothing is there when it fails");
                    self.mounted.set(true);
                    ""
                }
                "disable" => {
                    self.mounted.set(false);
                    ""
                }
                "is-enabled" if self.mounted.get() => "enabled",
                "is-active" if self.mounted.get() => "active",
                _ => "inactive",
            },
            ("/usr/sbin/runuser", _) if args[1] == "caddy" => "",
            ("/usr/sbin/runuser", _) if args.contains(&"/usr/bin/test") => {
                ensure!(
                    self.files.borrow().contains_key(args[5]) && !self.unreadable.get(),
                    "exit 1"
                );
                ""
            }
            ("/usr/sbin/nft", "-c") => {
                assert_eq!(args, ["-c", "-f", guard::RULES]);
                ""
            }
            ("/usr/sbin/nft", "-f") => {
                assert_eq!(args, ["-f", guard::RULES]);
                self.live_rules.replace(self.config(guard::RULES)?.unwrap());
                ""
            }
            ("/usr/sbin/nft", "-n") => {
                assert_eq!(args, ["-n", "list", "table", "inet", "sokmo_guard"]);
                return Ok(self.live_rules.borrow().clone());
            }
            (SYSTEMCTL, "enable" | "disable") if args[1] == "sokmo-guard.service" => {
                self.guard_enabled.set(args[0] == "enable");
                ""
            }
            ("/usr/sbin/userdel", _) => {
                self.shop.set(false);
                self.deleted.set(true);
                ""
            }
            ("/usr/sbin/groupdel", _) => {
                assert_eq!(args, ["shop"]);
                self.private_group.set(false);
                ""
            }
            ("/usr/bin/getent", "passwd") if self.deleted.get() && args.len() == 2 && args[1] != "site_2" => "",
            ("/usr/bin/getent", "group") if self.deleted.get() && args[1] == "shop" && self.private_group.get() => {
                "shop:x:1236:"
            }
            ("/usr/bin/getent", "group") if self.deleted.get() && args[1] != "1235" => "",
            ("/usr/bin/rm", _) | ("/usr/sbin/runuser", _)
                if args.contains(&"/usr/bin/rm") || program == "/usr/bin/rm" =>
            {
                let root = args.last().unwrap();
                self.files
                    .borrow_mut()
                    .retain(|path, _| !std::path::Path::new(path).starts_with(root));
                ""
            }
            ("/usr/sbin/useradd", _) => {
                assert_eq!(args.last(), Some(&"shop"));
                self.shop.set(true);
                ""
            }
            ("/usr/sbin/usermod", "-aG") => {
                self.joined.set(true);
                ""
            }
            ("/usr/bin/gpasswd", "--delete") => {
                self.joined.set(false);
                ""
            }
            ("/usr/bin/getent", "passwd") if args.get(1) == Some(&"shop") => {
                if self.shop.get() {
                    "shop:x:1236:1236:sokmo-owner-1:/home/shop:/usr/sbin/nologin"
                } else {
                    ""
                }
            }
            ("/usr/bin/getent", "passwd") if matches!(args.get(1), Some(&"shop_2" | &"shop_3")) => "",
            ("/usr/bin/getent", "group") if args[1] == self.group.get() => "occupied:x:1237:",
            ("/usr/bin/getent", "group") if matches!(args[1], "shop" | "shop_2" | "shop_3") => "",
            ("/usr/bin/getent", "group") if args[1] == "1236" => "shop:x:1236:",
            ("/usr/bin/id", _) if args[1] == "shop" => {
                if self.joined.get() {
                    "shop sokmo-sites"
                } else {
                    "shop"
                }
            }
            ("/usr/sbin/runuser", _) if self.deployed.get() && args.contains(&"/usr/bin/readlink") => {
                "releases/1111111aaaaaaa"
            }
            ("/usr/sbin/runuser", _) if args[1] == "shop" || args.contains(&"/usr/bin/readlink") => "",
            ("/usr/bin/crontab" | "/usr/bin/loginctl", _) => "",
            ("/usr/bin/getent", "passwd") if args.get(1) == Some(&"site_2") => {
                "site_2:x:1235:1235::/home/site_2:/bin/bash"
            }
            ("/usr/bin/getent", "group") if args[1] == "1235" => "site_2:x:1235:",
            ("/usr/bin/id", _) if args[1] == "site_2" => "site_2 sokmo-sites",
            ("/usr/bin/getent", "passwd") => "site_1:x:1234:1234::/home/site_1:/bin/bash",
            ("/usr/bin/getent", "group") => "site_1:x:1234:",
            ("/usr/bin/id", _) => "site_1 sokmo-sites",
            ("/usr/bin/dpkg-query", _) if args.contains(&"sokmo-agent") => self.package.get(),
            ("/usr/bin/dpkg-query", _) if self.php.get() => {
                return Ok(sokmo_engine::php::PhpVersion::V8_4
                    .packages()
                    .iter()
                    .map(|name| format!("{name} installed 8.4.29-1\n"))
                    .collect());
            }
            ("/usr/bin/dpkg-query", _) => "",
            ("/usr/bin/cat", _) => self.memory.unwrap_or("MemTotal: 4194304 kB"),
            ("/usr/bin/install", _) => {
                assert_eq!(args[..3], ["-d", "-m", "0755"]);
                self.folders.borrow_mut().insert(args[3].into());
                ""
            }
            ("/usr/bin/df", _) => "Size\n60000000000",
            ("/usr/sbin/swapon", "--show=NAME") => self.swap.get().unwrap_or("/dev/sda2"),
            ("/usr/bin/openssl", "x509") => {
                assert_eq!(args, ["x509", "-noout", "-enddate"]);
                let date = match std::str::from_utf8(input)? {
                    "pg-server.pem" => "Dec 29 08:00:00 2028 GMT",
                    "broken" | "\u{fffd}" => bail!("invalid certificate"),
                    date => date,
                };
                return Ok(format!("notAfter={date}\n"));
            }
            ("/usr/bin/dash", "-c") if args.get(2) == Some(&"pg-tls") => {
                if self.reject.get() == "no authority key" {
                    return Ok("Could not open file from pg-ca.key\n40E7:error\n".into());
                }
                let new = "/var/lib/sokmo/pg-server.pem";
                if let Some(old) = self.config_lossy(new)?.filter(|old| old != "pg-server.pem") {
                    self.save("/var/lib/sokmo/pg-server.old", format!("notAfter={old}\n").as_bytes())?;
                }
                for file in ["pg-server.key", "pg-server.pem", "pg-ca.pem"] {
                    self.save(&format!("/var/lib/sokmo/{file}"), file.as_bytes())?;
                }
                "done"
            }
            ("/usr/bin/dash", "-c") if args.get(2) == Some(&"pg-check") => "",
            ("/usr/bin/dash", "-c") => {
                let (start, rest) = args[1].split_once(" 'app-1-web.service'").unwrap();
                assert!(rest.starts_with(" 'app-1-worker@1.service' 'app-1-worker@2.service'\n"));
                let place = start.strip_prefix("set -- 'site_1' 'site_1' '1234' '123' ").unwrap();
                let postgres = if place == "postgresql" {
                    "active\n100|73|4|3"
                } else {
                    "elsewhere"
                };
                let mut report = String::new();
                for name in ["web", "worker@1", "worker@2"] {
                    report.push_str(&format!("Id=app-1-{name}.service\nActiveState=failed\nSubState=failed\nResult=exit-code\nNRestarts=1\nExecMainStatus=2\n\n"));
                }
                report.push_str("[memory]\nMemTotal: 4096\nMemAvailable: 1234\nSwapTotal: 900\nSwapFree: 800\noom_kill: 3\noom_kill: 0\n[postgres]\n");
                report.push_str(postgres);
                report.push_str("\n[disks]\nAvail Use% Mounted on\n123 90% /\n123 90% /\n456 80% /data\n[journal]\n");
                for n in 0..42 {
                    report.push_str(&format!("line\t{n}\u{1b}\n"));
                }
                return Ok(report);
            }
            ("/usr/bin/dash", "-ec") if args[2] == "swap-clean" => "",
            ("/usr/bin/dash", "-ec") => {
                assert!(call.contains("mkswap"));
                assert_eq!(args[3], "2048");
                ""
            }
            ("/usr/sbin/swapon", "/swapfile") => {
                self.swap.set(Some("/swapfile"));
                ""
            }
            ("/usr/sbin/sshd", "-t") => "",
            ("/usr/bin/grep", "-rlsiE") => {
                if self.root_login_no.get() {
                    "/etc/ssh/sshd_config.d/10-admin.conf"
                } else {
                    ""
                }
            }
            ("/usr/sbin/sysctl", _) => "10",
            ("/usr/bin/ss", _) => {
                assert_eq!(args, ["-Hltn", "sport = :5432"]);
                if self.early.get() {
                    "LISTEN 0 244 127.0.0.1:5432 0.0.0.0:*\nLISTEN 0 244 [::1]:5432 [::]:*\n"
                } else {
                    "LISTEN 0 244 127.0.0.1:5432 0.0.0.0:*\nLISTEN 0 244 10.8.2.8:5432 0.0.0.0:*\n"
                }
            }
            ("/usr/sbin/ip", "-json") => {
                r#"[{"addr_info":[{"local":"10.8.2.8"},{"local":"203.0.113.9"},{"local":"2001:db8::8"}]}]"#
            }
            (SYSTEMCTL, _) if args.contains(&"sokmo-openings.timer") => "",
            ("/usr/sbin/ufw", "status") => "Status: active",
            ("/usr/sbin/ufw", "allow" | "--force") => "",
            ("/usr/sbin/runuser", _) if args.contains(&"-XAtqw") && !input.starts_with(b"ALTER SYSTEM") => {
                let sql = std::str::from_utf8(input)?;
                self.calls.borrow_mut().push(sql.into());
                match sql {
                    "SHOW listen_addresses;" => self.listen.get(),
                    "SELECT COUNT(*) FROM pg_database WHERE datname = 'shop';" => {
                        if self.shop_database.get() {
                            "1"
                        } else {
                            "0"
                        }
                    }

                    _ if sql.contains("= 'listen_addresses'") => {
                        let next = self.next_listen.borrow().clone();
                        return Ok(format!("{}\n", next.as_deref().unwrap_or(self.listen.get())));
                    }
                    // The certificate of now, and files that come after Sokmo's.
                    _ if sql.contains("boot_val") => "ssl = 'on'",
                    _ if sql.contains("max(seqno)") => "",
                    _ if sql.contains("pg_file_settings") => {
                        if self.other_tls.get() {
                            "2"
                        } else {
                            "0"
                        }
                    }
                    _ if sql.starts_with("SELECT datname,pg_database_size") => "shop|123",
                    _ if sql.contains("pg_hba_file_rules") => {
                        let rules = self.config(HBA)?.unwrap_or_default();
                        if self.bad_hba.get().is_some_and(|bad| rules.contains(bad)) {
                            "f"
                        } else {
                            "t"
                        }
                    }
                    // The databases that know a login.
                    _ if sql.contains("pg_shdepend") => "shop\nshop_before_20261223_040506",
                    _ if sql.starts_with("SELECT d.datname") && sql.contains("sokmo.preview=on") => {
                        bail!("The list of kept copies is unavailable")
                    }
                    _ if sql.contains(":login:") => "",
                    _ if sql.contains("'job', CASE WHEN") => self.copies.get(),
                    // What there was before the removal of a database, and what is left after it.
                    _ if sql.contains("DROP DATABASE") => "[\"shop\", \"shop_old\"]\n[\"shop_old\"]",
                    _ if sql.contains("\\connect ") => {
                        if self.leaves.get() {
                            let state = "/var/lib/sokmo/databases.json";
                            self.files.borrow_mut().insert(state.into(), "[]".into());
                        }
                        "{}"
                    }
                    _ if sql.starts_with("DROP ROLE IF EXISTS sokmo_reader_") => "",
                    _ => panic!("unexpected query"),
                }
            }
            ("/usr/bin/pg_lsclusters", _) => "17 main 5433 down postgres\n18 main 5432 online postgres /data",
            ("/usr/sbin/runuser", _) if args.contains(&"pg-config") => {
                assert_eq!(args[1], "postgres");
                assert_eq!(args[7], "/etc/postgresql/18/main");
                let path = match args[9] {
                    "conf.d/50-sokmo.conf" => PG,
                    "pg_ident.conf" => IDENT,
                    "pg_hba.conf" => HBA,
                    "conf.d/90-sokmo-tls.conf" => TLS,
                    "pg-server.key" | "pg-server.pem" => args[9],
                    other => panic!("unexpected file {other}"),
                };
                return match args[8] {
                    "read" => Ok(self
                        .config(path)?
                        .map(|s| format!("+{s}"))
                        .unwrap_or_else(|| match path {
                            HBA => "+local all all peer\n".into(),
                            IDENT => "+".into(),
                            _ => String::new(),
                        })),
                    "write" => {
                        self.save(path, input)?;
                        Ok(String::new())
                    }
                    "remove" => {
                        self.install(path, None)?;
                        Ok(String::new())
                    }
                    _ => panic!(),
                };
            }
            ("/usr/sbin/runuser", _) if args.contains(&"pg-pair") => {
                if self.mixed_tls.get() {
                    "differ"
                } else if self.locked_key.get() {
                    "locked"
                } else {
                    "ok"
                }
            }
            ("/usr/sbin/runuser", _) if args.contains(&"-C") => {
                if !self.override_preload.get()
                    && let Some(contents) = self.config(PG)?
                {
                    return Ok(contents
                        .lines()
                        .find_map(|line| line.strip_prefix("shared_preload_libraries = "))
                        .unwrap()
                        .to_owned());
                }
                self.preload.get()
            }
            ("/usr/sbin/runuser", _) if args.contains(&"-XAtq") && !input.is_empty() => {
                let sql = std::str::from_utf8(input)?;
                assert!(sql.contains("pg_ident_file_mappings") && sql.contains("pg_hba_file_rules"));
                if self.invalid_peer.get() { "f" } else { "t" }
            }
            ("/usr/sbin/runuser", _) if args.contains(&"-XAtq") && call.contains("pg_stat_activity") => {
                if self.unused.get().context("no answer")? {
                    "t"
                } else {
                    "f"
                }
            }
            ("/usr/sbin/runuser", _) if args.contains(&"-XAtq") => {
                if self.pending.get() {
                    "t"
                } else {
                    "f"
                }
            }
            ("/usr/sbin/runuser", _) if args.contains(&"/usr/bin/head") => {
                return Ok(self
                    .files
                    .borrow()
                    .get(args[args.len() - 1])
                    .cloned()
                    .unwrap_or_default());
            }
            ("/usr/sbin/runuser", _) => {
                let sql = std::str::from_utf8(input)?;
                self.calls.borrow_mut().push(sql.into());
                if let Some((_, next)) = sql.split_once("ALTER SYSTEM SET listen_addresses = '") {
                    let next = next.split('\'').next().unwrap();
                    self.next_listen.replace(Some(next.into()));
                }
                if self.foreign_role.get() && sql.contains("Sokmo did not make it") {
                    bail!(crate::host::ForeignDatabase(
                        "A PostgreSQL role already exists for another site. It is named shop.".into()
                    ));
                }
                self.grant_sql(sql)?;
                assert!(
                    sql.contains("ALTER ROLE %I CONNECTION LIMIT 31")
                        || sql.contains("NOLOGIN")
                        || sql.contains("ALTER SYSTEM")
                        || sql.contains("A role exists")
                        || sql.contains("DROP DATABASE")
                );
                if sql.contains("sokmo:owner-2") && self.shop.get() {
                    assert!(sql.contains("rolname = 'shop_2'") && !sql.contains("rolname = 'shop'"));
                }
                ""
            }
            ("/usr/bin/pg_ctlcluster", _) => {
                self.pending.set(args[2] == "reload");
                self.early.set(self.early.get() && args[2] == "reload");
                ""
            }
            ("/usr/sbin/sshd", "-T") if args[2] == "user=root,host=localhost,addr=127.0.0.1" => {
                if self.deny_root_keys.get() {
                    "pubkeyauthentication no\npermitrootlogin without-password"
                } else if self.modern_root_login.get() {
                    "PubkeyAuthentication yes\nPermitRootLogin prohibit-password"
                } else {
                    "pubkeyauthentication yes\npermitrootlogin without-password"
                }
            }
            ("/usr/sbin/sshd", "-T") if args[2] == "user=sokmo,host=localhost,addr=127.0.0.1" => {
                return Ok(self
                    .agent_login
                    .borrow()
                    .clone()
                    .unwrap_or_else(|| ssh_policy::LOGIN.into()));
            }
            ("/usr/sbin/sshd", "-T") => {
                let user = args[2].split(',').next().unwrap().trim_start_matches("user=");
                let rule = self
                    .config(&format!("/etc/ssh/sshd_config.d/89-sokmo-{user}.conf"))?
                    .unwrap_or_default();
                let permit = rule
                    .lines()
                    .find_map(|line| line.trim().strip_prefix("PermitOpen "))
                    .unwrap_or("127.0.0.1:5432");
                return Ok(format!(
                    "authorizedkeysfile /etc/ssh/sokmo/authorized_keys/%u\nAllowTcpForwarding local\nPermitListen none\nAllowStreamLocalForwarding no\nPermitOpen {permit}"
                ));
            }
            ("/usr/bin/date", "-d") => {
                if let Some(plan) = self.replacement_reboot.take() {
                    self.files.borrow_mut().insert(reboots::SCHEDULED.into(), plan.into());
                }
                let days = ["now", "yesterday 03:30", "today 03:30", "tomorrow 03:30"];
                let day = days.iter().position(|day| *day == args[1]).context("another date")?;
                let nights = self.nights.get().unwrap_or(reboots::AFTERNOON);
                return Ok(format!("{}\n", nights[day].context("invalid date")?));
            }
            ("/usr/sbin/shutdown", "-c") => {
                self.files.borrow_mut().remove(reboots::SCHEDULED);
                ""
            }
            ("/usr/bin/apt-config", _) => {
                if reboot_enabled(self)? {
                    return Ok(reboot_rule());
                } else {
                    "Unattended-Upgrade::Automatic-Reboot \"false\";"
                }
            }
            (SYSTEMCTL, "is-enabled") if self.disabled.borrow().contains(args[1]) => "disabled",
            (SYSTEMCTL, "is-enabled" | "is-active") => {
                let on = match args[1] {
                    "sokmo-guard.service" => self.guard_enabled.get(),
                    _ => true,
                };
                match (args[0], on) {
                    ("is-enabled", true) => "enabled",
                    ("is-enabled", false) => "disabled",
                    (_, true) => "active",
                    _ => "inactive",
                }
            }
            ("/usr/sbin/usermod" | "/usr/bin/pkill", _) => "",
            (SYSTEMCTL, "show") if args.contains(&"--property=Transient,Description,User") => {
                "Transient=yes\nDescription=app1.example.com trial of PHP 8.5 (Sokmo)\nUser=shop\n"
            }
            (SYSTEMCTL, _) | ("/usr/bin/perl", _) | ("/usr/bin/caddy" | "/usr/sbin/nginx", _) => "",
            _ => panic!("Unexpected {call}"),
        };
        Ok(output.into())
    }
}

const HBA: &str = "/etc/postgresql/18/main/pg_hba.conf";
const IDENT: &str = "/etc/postgresql/18/main/pg_ident.conf";
const PG: &str = "/etc/postgresql/18/main/conf.d/50-sokmo.conf";
const TLS: &str = "/etc/postgresql/18/main/conf.d/90-sokmo-tls.conf";
const EXTENSIONS: &str = "/var/lib/sokmo/php-extensions.json";
const CADDY: &str = "/etc/caddy/Caddyfile";
const OLD_CADDY: &str =
    "{\n\tadmin unix//run/caddy/admin.sock\n\temail ops@example.com\n}\n\nimport /etc/caddy/sites/*.caddy\n";

fn upgrade() -> (Machine, registry::Record) {
    let host = Machine::default();
    let spec = crate::tests::spec(1);
    let site = spec.target().unwrap();
    let files = registry::previous(&site).unwrap();
    let cron = sokmo_engine::site::legacy_cron(&site).unwrap();
    for f in [files.web, files.worker, files.site, cron] {
        host.install(&f.path, Some(&f.contents)).unwrap();
    }
    host.install(CADDY, Some(OLD_CADDY)).unwrap();
    let record: registry::Record =
        serde_json::from_value(serde_json::json!({"site":spec,"user":"site_1","uid":1234})).unwrap();
    record.save(&host).unwrap();
    (host, record)
}

/// Agent 0.4.0 and a panel over SSH as root wrote this. No record says so.
#[test]
fn a_site_file_from_before_the_header_of_the_redirect_is_known() -> Result<()> {
    const REDIRECT: &str = "
# www.app1.example.com redirects to app1.example.com, keeping the path and query.
www.app1.example.com {
\tredir https://app1.example.com{uri} permanent
}
";
    let (host, record) = upgrade();
    let site = record.site.target()?;
    let files = registry::render(&host, &site)?;
    let old = host.config(&files.site.path)?.unwrap();
    let (rest, new) = old.split_at(old.find("\n# www.").unwrap());
    let old = format!("{rest}{REDIRECT}");
    assert_eq!(new.replace("\theader Cache-Control no-cache\n", ""), REDIRECT);
    host.install(&files.site.path, Some(&old))?;
    registry::check_files(&host, &site, &files, registry::Access::Import)?;
    registry::check_files(&host, &site, &files, registry::Access::Registered(&record))?;

    host.install(&files.site.path, Some(&old.replace("permanent", "temporary")))?;
    assert!(registry::check_files(&host, &site, &files, registry::Access::Import).is_err());
    Ok(())
}

/// Caddy waited 10 seconds for an app before 0.17.0. A panel over SSH as root wrote that without a record.
#[test]
fn a_site_file_from_before_the_longer_wait_is_known_without_a_record() -> Result<()> {
    use md5::{Digest, Md5};
    // 0.15.0 knew neither who stands in front of a site nor its protection. The rest is the same.
    let mut before = include_str!("../legacy/Caddyfile.site").to_owned();
    for place in ["{{arrival}}", "{{protection}}", "{{arrival_headers}}"] {
        before = before.replace(place, "");
    }
    let digest: String = Md5::digest(&before).iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(digest, "bbb04e9d4fee534236ba4f1b3ea7b3a6");

    for arrival in [None, Some("cloudflare")] {
        let host = Machine::default();
        let site = arrives(arrival)?.target()?;
        let files = registry::render(&host, &site)?;
        for file in registry::all(&files) {
            host.install(&file.path, Some(&file.contents))?;
        }
        let old = registry::before_the_longer_wait(&site)?.site.contents;
        assert!(old.contains("lb_try_duration 10s") && files.site.contents.contains("lb_try_duration 30s"));
        let import = || registry::check_files(&host, &site, &files, registry::Access::Import);
        host.install(&files.site.path, Some(&old))?;
        import()?;
        host.install(&files.site.path, Some(&old.replace("10s", "11s")))?;
        assert!(import().is_err());
    }
    Ok(())
}

/// A panel over SSH as root wrote these before 0.16.0. No record says so.
#[test]
fn a_site_of_a_server_on_root_can_switch_with_its_untouched_units() -> Result<()> {
    use md5::{Digest, Md5};
    let host = Machine::default();
    let site = crate::tests::spec(1).target()?;
    let files = registry::render(&host, &site)?;
    let condition = "# Without a release there is nothing to start.\nConditionPathExists=/home/site_1/app-1/current\n";
    for file in registry::all(&files) {
        host.install(&file.path, Some(&file.contents))?;
    }
    let check = || registry::check_files(&host, &site, &files, registry::Access::Import);
    for (file, hash) in [
        (&files.web, "160ef69a46c7051c5c86f0c8045e0819"),
        (&files.worker, "d40c41c3de7afd4d5a9aea83314e7260"),
    ] {
        let old = file.contents.replace(condition, "");
        // The next change of a template needs the text of 0.15.0 in a file of its own.
        let digest = Md5::digest(format!("{}\n{old}", file.path));
        let found: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(found, hash);
        host.install(&file.path, Some(&format!("{old}# mine\n")))?;
        assert!(check().is_err());
        host.install(&file.path, Some(&old))?;
        check()?;
    }

    // The switch was cut off after its first save: the record is there, without any files.
    let record: registry::Record =
        serde_json::from_value(serde_json::json!({"site":crate::tests::spec(1),"user":"site_1","uid":1234}))?;
    record.save(&host)?;
    crate::apply(&host, crate::tests::spec(1), &[record])?;
    for file in registry::all(&files) {
        assert_eq!(host.config(&file.path)?.as_ref(), Some(&file.contents));
    }
    Ok(())
}

#[test]
fn upgrades_registered_sites_without_restarting_apps_and_changes_nothing_twice() -> Result<()> {
    let (host, record) = upgrade();
    let site = record.site.target()?;
    let files = registry::render(&host, &site)?;
    registry::check_files(&host, &site, &files, registry::Access::Import)?;
    configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![record.clone()], None)));
    assert!(tuning_errors(&host).is_empty());
    registry::check_files(&host, &site, &files, registry::Access::Registered(&record))?;
    assert!(!host.exists("/etc/cron.d/sokmo-app-1")?);
    assert!(host.unit("app-1-scheduler.timer").active && host.pending.get());
    assert_eq!(host.config(SLICE)?.unwrap(), Tuning::new(4096, 0).slice(false));
    let global = host.config(CADDY)?.unwrap();
    for line in [
        "admin unix//run/caddy/admin.sock",
        "email ops@example.com",
        "grace_period 10s",
        "read_header 10s",
        "idle 2m",
        "import /etc/caddy/sites/*.caddy",
    ] {
        assert!(global.contains(line));
    }
    let history = host.calls.borrow().join("\n");
    assert!(history.contains("daemon-reload"));
    assert!(history.contains("enable --now app-1-scheduler.timer"));
    assert!(history.contains("restart systemd-journald.service"));
    assert!(!history.contains("restart app-") && !history.contains("main restart"));
    assert!(!history.contains("mkswap"));
    assert!(history.find("caddy validate").unwrap() < history.find("reload caddy").unwrap());
    let saved: registry::Record = serde_json::from_str(&host.config(&registry::path(1))?.unwrap())?;
    assert_eq!(saved.installed.len(), 5);
    host.calls.borrow_mut().clear();
    configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![saved], None)));
    assert!(host.calls.borrow().iter().all(|line| !writes_settings(line)
        && !line.contains(" reload")
        && !line.contains("daemon-reload")
        && !line.contains("systemctl restart")));
    restart(&host)?;
    let calls = host.calls.take();
    let at = |text: &str| calls.iter().position(|call| call.contains(text));
    assert!(at("reset-failed postgresql@18-main.service").unwrap() < at("18 main restart").unwrap());
    assert!(restart(&host).is_err());
    Ok(())
}

#[test]
fn a_site_moves_behind_cloudflare_and_back() -> Result<()> {
    let (host, record) = upgrade();
    configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![record], None)));
    let list = WebServer::Caddy.cloudflare_path();
    assert!(!host.exists(list)?, "no site needs it");
    host.known.set(true);
    let file = registry::render(&host, &crate::tests::spec(1).target()?)?.site.path;
    let direct = host.config(&file)?;
    let behind = || Ok::<_, anyhow::Error>(host.config(&file)?.unwrap().contains(&format!("import {list}")));

    // The web server refuses the list: the site stays as it was.
    host.reject.set("caddy validate");
    host.calls.take();
    assert!(crate::apply(&host, arrives(Some("cloudflare"))?, &host.records()?).is_err());
    assert!(!host.calls.borrow().contains(&format!("write {file}")));
    assert!(!host.exists(list)?);

    // The list is there, and the web server refuses the file of the site.
    host.reject.set("");
    crate::cloudflare::ready(&host, WebServer::Caddy)?;
    host.reject.set("caddy validate");
    host.calls.take();
    assert!(crate::apply(&host, arrives(Some("cloudflare"))?, &host.records()?).is_err());
    let calls = host.calls.take();
    let of_the_file: Vec<_> = calls.iter().filter(|call| call.ends_with(&file)).collect();
    assert_eq!(of_the_file, [&format!("write {file}"), &format!("put back {file}")]);
    host.reject.set("");
    assert_eq!(host.config(&file)?, direct);
    assert_eq!(host.records()?[0].site.target()?.arrival, Arrival::Direct);
    assert!(host.not_loaded().is_empty(), "{:?}", host.not_loaded());

    crate::apply(&host, arrives(Some("cloudflare"))?, &host.records()?)?;
    assert!(behind()?);
    assert_eq!(host.records()?[0].site.target()?.arrival, Arrival::Cloudflare);
    assert!(host.not_loaded().is_empty(), "{:?}", host.not_loaded());

    // The next version of the agent can write the list another way.
    host.install(list, Some("old"))?;
    configure_server(&host, ProvisionRole::AppDatabase, Ok((host.records()?, None)));
    assert!(tuning_errors(&host).is_empty());
    assert!(host.config(list)?.unwrap().contains("173.245.48.0/20"));
    assert!(behind()?);

    crate::apply(&host, arrives(Some("direct"))?, &host.records()?)?;
    assert_eq!(host.config(&file)?, direct);
    assert!(host.not_loaded().is_empty());
    Ok(())
}

/// The request of a panel. An older one says nothing about how visitors arrive.
fn arrives(how: Option<&str>) -> Result<sokmo_engine::agent::SiteSpec> {
    let mut request = serde_json::to_value(crate::tests::spec(1))?;
    if let Some(how) = how {
        request["arrival"] = how.into();
    }
    Ok(serde_json::from_value(request)?)
}

#[test]
fn a_request_without_the_arrival_keeps_it() -> Result<()> {
    let (host, record) = upgrade();
    configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![record], None)));
    host.known.set(true);
    crate::apply(&host, arrives(Some("cloudflare"))?, &host.records()?)?;
    crate::apply(&host, arrives(None)?, &host.records()?)?;
    assert_eq!(host.records()?[0].site.target()?.arrival, Arrival::Cloudflare);
    crate::apply(&host, arrives(Some("direct"))?, &host.records()?)?;
    crate::apply(&host, arrives(None)?, &host.records()?)?;
    assert_eq!(host.records()?[0].site.target()?.arrival, Arrival::Direct);
    Ok(())
}

/// An older agent refuses a record with a field that it does not know, and with it every site.
#[test]
fn an_older_agent_can_read_the_record_of_a_site_behind_cloudflare() -> Result<()> {
    let (host, record) = upgrade();
    configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![record], None)));
    host.known.set(true);
    crate::apply(&host, arrives(Some("cloudflare"))?, &host.records()?)?;
    let record: serde_json::Value = serde_json::from_str(&host.config(&registry::path(1))?.unwrap())?;
    assert!(record["site"].get("arrival").is_none(), "{}", record["site"]);

    // It takes the files for its own, and a newer agent after it still knows how visitors arrive.
    let beside = host.config(&registry::arrival_path(1))?;
    let old = registry::Record::decode(&record.to_string(), None)?;
    let file = registry::render(&host, &old.site.target()?)?.site;
    configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![old], None)));
    assert!(tuning_errors(&host).is_empty(), "{:?}", tuning_errors(&host));
    assert_eq!(host.config(&file.path)?, Some(file.contents));
    // The older one leaves a file alone that it does not know.
    host.install(&registry::arrival_path(1), beside.as_deref())?;
    configure_server(&host, ProvisionRole::AppDatabase, Ok((host.records()?, None)));
    assert!(tuning_errors(&host).is_empty(), "{:?}", tuning_errors(&host));
    let list = WebServer::Caddy.cloudflare_path();
    assert!(host.config(&file.path)?.unwrap().contains(list));

    crate::apply(&host, arrives(Some("direct"))?, &host.records()?)?;
    assert!(!host.exists(&registry::arrival_path(1))?);
    Ok(())
}

/// All files but the report of the run, which says from the start that it is not finished.
fn writes_settings(call: &str) -> bool {
    call.strip_prefix("write ").is_some_and(|file| file != TUNING_STATUS)
}

/// As an installation leaves it that is cut off after the files.
#[test]
fn services_that_crash_start_again_on_existing_servers_too() -> Result<()> {
    const POSTGRESQL: &str = "/etc/systemd/system/postgresql@.service.d/50-sokmo-restart.conf";
    const CADDY_RULE: &str = "/etc/systemd/system/caddy.service.d/50-sokmo-restart.conf";
    const NGINX_RULE: &str = "/etc/systemd/system/nginx.service.d/50-sokmo-restart.conf";
    for (role, web_server, expected) in [
        (
            ProvisionRole::AppDatabase,
            WebServer::Caddy,
            vec![CADDY_RULE, POSTGRESQL],
        ),
        (ProvisionRole::App, WebServer::Nginx, vec![NGINX_RULE]),
        (ProvisionRole::Database, WebServer::Caddy, vec![POSTGRESQL]),
    ] {
        let host = if web_server == WebServer::Nginx {
            nginx_server()?
        } else {
            Machine::default()
        };
        host.install("/var/lib/sokmo/role.json", Some(&format!("\"{}\"", role.as_str())))?;
        if web_server == WebServer::Caddy {
            host.install(CADDY, Some(OLD_CADDY))?;
        }
        configure_server(&host, role, Ok((vec![], None)));
        host.files
            .borrow_mut()
            .retain(|path, _| !expected.contains(&path.as_str()));
        host.calls.take();
        configure_server(&host, role, Ok((vec![], None)));
        assert!(tuning_errors(&host).is_empty(), "{:?}", tuning_errors(&host));
        let mut rules: Vec<String> = host.files.borrow().keys().cloned().collect();
        rules.retain(|path| path.ends_with("-restart.conf"));
        rules.sort();
        assert_eq!(rules, expected);
        let calls = host.calls.take();
        for rule in expected {
            let written = calls.iter().position(|call| *call == format!("write {rule}")).unwrap();
            assert_eq!(calls[written + 1], format!("{SYSTEMCTL} daemon-reload"));
        }
        for verb in [" restart", " start ", " enable ", " reload "] {
            let theirs = calls.iter().filter(|call| !call.contains(" sokmo-"));
            assert_eq!(
                theirs.filter(|call| call.contains(verb)).count(),
                0,
                "{verb}: {calls:?}"
            );
        }
        configure_server(&host, role, Ok((vec![], None)));
        assert!(!host.calls.take().iter().any(|call| call.contains("restart.conf")));
    }

    // systemd refused it, so the next `configure` tries again.
    let host = Machine::default();
    host.reject.set("daemon-reload");
    assert!(start_again::postgresql(&host).is_err());
    assert!(!host.exists(POSTGRESQL)?);
    Ok(())
}

/// PostgreSQL's unit ignores how the program ended (`ExecStart=-`), and its stop command gives 2 after a
/// crash and after a stop by the user postgres.
#[test]
fn a_crash_of_postgresql_is_told_from_a_stop() -> Result<()> {
    let text = start_again::postgresql_text();
    assert!(text.contains("\nSuccessExitStatus=2\n"));
    let command = text
        .lines()
        .find_map(|line| line.strip_prefix("ExecStopPost=+/bin/sh -c '"));
    let command = command.and_then(|line| line.strip_suffix('\'')).context("no command")?;
    let command = format!("systemctl() {{ echo \"$*\"; false; }}; {}", command.replace("$$", "$"));
    for (result, code, status, crashed, clears) in [
        ("success", "exited", "0", false, true),
        ("success", "killed", "KILL", true, false),
        ("success", "dumped", "SEGV", true, false),
        ("success", "exited", "1", true, false),
        // Stopped before it had a main process.
        ("success", "", "", false, false),
        // systemd knows already that it failed.
        ("protocol", "", "", false, false),
        ("oom-kill", "killed", "KILL", false, false),
    ] {
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", &command])
            .env("SERVICE_RESULT", result)
            .env("EXIT_CODE", code)
            .env("EXIT_STATUS", status)
            .output()?;
        let expected = if crashed { Some(1) } else { Some(0) };
        assert_eq!(output.status.code(), expected, "{result} {code} {status}");
        let said = String::from_utf8(output.stdout)?;
        assert_eq!(
            said.trim(),
            if clears { "reset-failed %n" } else { "" },
            "{result} {code} {status}"
        );
    }
    Ok(())
}

#[test]
fn only_a_database_program_ends_its_tries() {
    let database = start_again::postgresql_text();
    for text in [&database, start_again::WEB_SERVER] {
        // `always` would undo a stop by `pg_ctlcluster` or by the program itself.
        assert!(text.contains("\nRestart=on-failure\n") && !text.contains("Restart=always"));
        assert!(
            text.lines()
                .next()
                .is_some_and(|line| line.starts_with("# Managed by Sokmo."))
        );
    }
    assert!(start_again::WEB_SERVER.contains("[Unit]\nStartLimitIntervalSec=0\n"));
    // A start that works begins the pauses again. For a database that would be new tries without an end.
    assert!(start_again::WEB_SERVER.contains("\nExecStartPost=-+/usr/bin/systemctl reset-failed %n\n"));
    assert!(!database.contains("ExecStartPost"));
    assert!(database.contains("[Unit]\nStartLimitIntervalSec=10min\nStartLimitBurst=5\n"));
}

#[test]
fn a_unit_whose_files_are_there_is_turned_on_all_the_same() -> Result<()> {
    const TIMERS: [&str; 4] = [
        "sokmo-updates.timer",
        "sokmo-changes.timer",
        "sokmo-php-usage.timer",
        "sokmo-php-extensions.timer",
    ];
    const REPAIR: &str = "sokmo-php-repair.service";
    let host = Machine::default();
    host.install(CADDY, Some(OLD_CADDY))?;
    let configure = || {
        host.calls.take();
        configure_server(&host, ProvisionRole::App, Ok((vec![], None)));
        assert!(tuning_errors(&host).is_empty(), "{:?}", tuning_errors(&host));
        let calls = host.calls.take().into_iter();
        // The first look for updates has not happened here.
        let of_units = calls.filter(|call| call.contains("systemctl") && !call.contains("--no-block start"));
        of_units.collect::<Vec<_>>()
    };
    let only_questions = |calls: &[String]| calls.iter().all(|call| call.contains("systemctl is-"));
    configure();
    let calls = configure();
    assert!(only_questions(&calls), "{calls:?}");

    // Without its file systemd does not start the timer for extensions, which is no fault.
    for waits in [true, false] {
        host.install(EXTENSIONS, (!waits).then_some("{}"))?;
        for unit in TIMERS.into_iter().chain([REPAIR]) {
            host.disabled.borrow_mut().insert(unit.into());
            host.stopped.borrow_mut().insert(unit.into());
        }
        let calls = configure();
        assert!(host.disabled.borrow().is_empty(), "{:?}", host.disabled.borrow());
        let mut stopped = vec![REPAIR];
        if waits {
            stopped.insert(0, TIMERS[3]);
        }
        assert!(host.stopped.borrow().iter().eq(stopped), "{:?}", host.stopped.borrow());
        assert!(!calls.iter().any(|call| call.contains("restart")), "{calls:?}");
        let calls = configure();
        assert!(only_questions(&calls), "{calls:?}");
    }
    // Enabled is not enough: somebody or something can have stopped it.
    host.stopped.borrow_mut().insert(TIMERS[0].into());
    configure();
    assert!(!host.stopped.borrow().contains(TIMERS[0]));
    Ok(())
}

#[test]
fn role_survives_upgrades_and_only_installed_services_are_tuned() -> Result<()> {
    for expected in [ProvisionRole::App, ProvisionRole::Database] {
        let host = Machine::default();
        assert_eq!(role(&host)?, ProvisionRole::AppDatabase);
        host.install("/var/lib/sokmo/role.json", Some(&format!("\"{}\"", expected.as_str())))?;
        if expected == ProvisionRole::App {
            host.install(CADDY, Some(OLD_CADDY))?;
        }
        for _ in 0..2 {
            let current = role(&host)?;
            assert_eq!(current, expected);
            configure_server(&host, current, Ok((vec![], None)));
            assert!(tuning_errors(&host).is_empty());
        }
        let calls = host.calls.borrow().join("\n");
        assert_eq!(calls.contains("pg_lsclusters"), expected == ProvisionRole::Database);
        assert_eq!(calls.contains("caddy validate"), expected == ProvisionRole::App);
    }
    Ok(())
}

#[test]
fn a_server_without_sites_restarts_postgres_with_the_new_settings() -> Result<()> {
    let host = Machine::default();
    host.install(CADDY, Some(OLD_CADDY))?;
    configure_server(&host, ProvisionRole::AppDatabase, Ok((Vec::new(), None)));
    let history = host.calls.borrow().join("\n");
    assert!(history.find("18 main reload").unwrap() < history.find("18 main restart").unwrap());
    assert!(!host.pending.get());
    Ok(())
}

#[test]
fn a_database_server_restarts_postgres_by_itself_only_while_nobody_uses_it() -> Result<()> {
    for unused in [Some(true), Some(false), None] {
        let host = Machine::default();
        host.unused.set(unused);
        configure_server(&host, ProvisionRole::Database, Ok((Vec::new(), None)));
        let restarted = host.calls.borrow().iter().any(|call| call.contains("main restart"));
        assert_eq!(restarted, unused == Some(true), "{unused:?}");
        assert_eq!(host.pending.get(), !restarted);
        assert!(tuning_errors(&host).is_empty(), "{:?}", tuning_errors(&host));
    }
    Ok(())
}

#[test]
fn an_installation_watches_the_test_ports_that_a_purge_left_open() -> Result<()> {
    const STATE: &str = "/var/lib/sokmo/openings.json";
    let units = ["service", "timer"].map(|kind| format!("/etc/systemd/system/sokmo-openings.{kind}"));
    let open = r#"[{"kind":"mysql","source":"10.8.1.4","address":"10.8.2.8","until":1}]"#;
    for (list, watched) in [(None, false), (Some("[]"), false), (Some(open), true)] {
        let host = Machine::default();
        host.install(STATE, list)?;
        configure_server(&host, ProvisionRole::Database, Ok((vec![], None)));
        for unit in &units {
            assert_eq!(host.exists(unit)?, watched, "{unit} {list:?}");
        }
        let calls = host.calls.take().join("\n");
        assert_eq!(calls.contains("enable --now sokmo-openings.timer"), watched, "{list:?}");
    }
    Ok(())
}

#[test]
fn edited_files_and_failed_caddy_reloads_leave_the_previous_site_in_place() -> Result<()> {
    for path in [
        "/etc/cron.d/sokmo-app-1",
        "/etc/systemd/system/app-1-worker@.service",
        "/etc/systemd/system/app-1-scheduler.timer",
        "/etc/caddy/sites/app-1.caddy",
        "",
    ] {
        let (host, mut record) = upgrade();
        if path.is_empty() {
            let mut previous = registry::previous(&record.site.target()?)?;
            previous.site.contents.push_str("# Earlier version\n");
            host.install(&previous.site.path, Some(&previous.site.contents))?;
            record.remember(&previous, &record.clone());
            record.save(&host)?;
            host.reject.set("reload caddy");
        } else {
            host.install(path, Some("local changes"))?;
        }
        let before = host.files.borrow().clone();
        assert!(reconcile(&host, &record, &[], None).is_err());
        assert_eq!(*host.files.borrow(), before);
        assert!(!host.unit("app-1-scheduler.timer").active);
    }
    Ok(())
}

// On Ubuntu 24.04 the folder comes with the first connection after a start, and an update can be earlier.
#[test]
fn sshd_is_asked_only_when_it_has_its_folder() -> Result<()> {
    let host = Machine::default();
    ssh(&host)?;
    let calls = host.calls.borrow();
    let folder = calls
        .iter()
        .position(|call| call.contains("install -d -m 0755 /run/sshd"));
    let question = calls.iter().position(|call| call.contains("sshd -t"));
    assert!(folder.is_some() && folder < question, "{calls:?}");
    Ok(())
}

#[test]
fn ssh_pg_and_apt_restore_rejected_changes() -> Result<()> {
    let host = Machine::default();
    host.install(SSH_KEYS_ONLY, Some("old"))?;
    host.reject.set("sshd -t");
    assert!(ssh(&host).is_err());
    assert_eq!(host.config(SSH_KEYS_ONLY)?.unwrap(), "old");
    assert!(!host.exists(SSHD_CONF_PATH)?);
    assert!(!host.calls.borrow().iter().any(|s| s.contains("reload ssh")));
    host.reject.set("");
    host.deny_root_keys.set(true);
    assert!(ssh(&host).is_err());
    assert_eq!(host.config(SSH_KEYS_ONLY)?.unwrap(), "old");
    assert!(!host.exists(SSHD_CONF_PATH)?);
    host.deny_root_keys.set(false);
    ssh(&host)?;
    assert!(!SSH_POLICY.contains("PermitRootLogin") && !SSH_POLICY.contains("MaxAuthTries"));
    assert!(
        host.config(SSH_KEYS_ONLY)?
            .unwrap()
            .ends_with("ClientAliveCountMax 2\nPermitRootLogin prohibit-password\n")
    );
    host.modern_root_login.set(true);
    ssh(&host)?;
    host.root_login_no.set(true);
    ssh(&host)?;
    assert!(host.config(SSH_KEYS_ONLY)?.unwrap().ends_with("\nPermitRootLogin no\n"));
    host.root_login_no.set(false);
    host.reject.set("main reload");
    assert!(postgres_config::configure(&host, &Tuning::new(1024, 0)).is_err());
    assert!(!host.exists(PG)?);
    assert!(!host.pending.get());
    host.reject.set("apt-config");
    assert!(reboot_window(&host, true).is_err());
    assert!(!reboot_enabled(&host)?);
    host.reject.set("");
    reboot_window(&host, true)?;
    assert!(reboot_enabled(&host)?);
    assert!(reboot_rule().contains("\"03:30\""));
    reboot_window(&host, false)?;
    assert!(!host.exists(REBOOT_PATH)?);
    Ok(())
}

/// needrestart runs inside dpkg and waits for each restart. Such a service may wait for dpkg itself.
#[test]
fn needrestart_leaves_the_short_services_of_the_agent_alone() -> Result<()> {
    const FOLDER: &str = "/etc/systemd/system/sokmo-";
    fn sources(folder: &std::path::Path, found: &mut Vec<String>) -> Result<()> {
        for entry in std::fs::read_dir(folder)? {
            let path = entry?.path();
            if path.is_dir() {
                sources(&path, found)?;
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                found.push(std::fs::read_to_string(path)?);
            }
        }
        Ok(())
    }
    let mut texts = vec![include_str!("../../../../ops/provision/07-nginx.sh").to_owned()];
    sources(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut texts,
    )?;
    let services: BTreeSet<&str> = texts
        .iter()
        .flat_map(|text| text.split(FOLDER).skip(1))
        .filter_map(|rest| rest.split_once(".service"))
        .map(|(name, _)| name)
        .filter(|name| name.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
        // The panel's own unit has the rule of the sites.
        .filter(|name| *name != "web")
        .collect();

    let rule = "{qr(^sokmo-(changes|";
    let (_, names) = NEEDRESTART.split_once(rule).unwrap();
    let (names, _) = names.split_once(")\\.service$)} = 0;").unwrap();
    let alone: BTreeSet<&str> = names.split('|').chain(["changes"]).collect();
    assert_eq!(services, alone);
    Ok(())
}

#[test]
fn provision_and_configure_agree() {
    let packages = include_str!("../../../../ops/provision/02-packages.sh");
    assert!(packages.contains(NEEDRESTART));
    // What a person restarts, Ubuntu does not restart by itself.
    let databases = crate::updates::DATABASES.map(|(name, _)| name).join("|");
    assert!(NEEDRESTART.contains(&format!("{{qr(^({databases}))}} = 0;")));
    assert!(packages.contains(JOURNAL.trim_end()));
    assert!(include_str!("../../../../ops/provision/04-ssh-keys-only.sh").contains(SSH_POLICY.trim_end()));
    for step in [
        include_str!("../../../../ops/provision/07-caddy.sh"),
        include_str!("../../../../ops/provision/07-nginx.sh"),
    ] {
        assert!(step.contains(&format!("\n{}EOF\n", start_again::WEB_SERVER)));
    }
    let step = include_str!("../../../../ops/provision/05-postgresql.sh");
    assert!(step.contains(&format!("\n{}EOF\n", start_again::postgresql_text())));
    assert!(step.contains("pg_version =~ ^1[5-9]$"));
    assert_eq!(sokmo_engine::database::POSTGRES_VERSIONS, [19, 18, 17, 16, 15]);
    for v in ["15", "16", "17", "18", "19"] {
        let config = postgres_config::settings(v, &Tuning::new(4096, 60_000_000_000), "pg_stat_statements");
        assert_eq!(config.contains("effective_io_concurrency = 200"), v < "18");
        for setting in [
            "max_connections = 150",
            "shared_buffers = 768MB",
            "work_mem = 8MB",
            "maintenance_work_mem = 256MB",
            "effective_cache_size = 2048MB",
            "max_wal_size = 2GB",
            "random_page_cost = 1.1",
            "wal_compression = zstd",
            "jit = off",
            "checkpoint_timeout = 15min",
            "log_min_duration_statement = 500ms",
            "log_temp_files = 10MB",
            "log_lock_waits = on",
            // The panel reads the journal, and people keep the file that PostgreSQL has.
            "log_destination = 'stderr,syslog'",
            "syslog_split_messages = off",
            "syslog_sequence_numbers = off",
            "track_io_timing = on",
            "shared_preload_libraries = 'pg_stat_statements'",
            "idle_in_transaction_session_timeout = 10min",
        ] {
            assert!(config.contains(setting), "{setting}");
        }
    }
}

mod swap;

#[test]
fn swap_is_created_once_and_the_boot_entry_is_unique() -> Result<()> {
    let host = Machine::default();
    host.swap.set(Some(""));
    host.install("/etc/fstab", Some("# root"))?;
    let t = Tuning::new(4096, 0);
    t.swap(&host)?;
    t.swap(&host)?;
    assert_eq!(
        host.config("/etc/fstab")?.unwrap(),
        "# root\n/swapfile none swap sw 0 0\n"
    );
    assert_eq!(
        host.calls
            .borrow()
            .iter()
            .filter(|call| call.contains("mkswap"))
            .count(),
        1
    );
    Ok(())
}

#[test]
fn old_cron_job_survives_a_failed_timer_start() -> Result<()> {
    let (host, record) = upgrade();
    let before = host.files.borrow().clone();
    host.reject.set("enable --now");
    assert!(reconcile(&host, &record, &[], None).is_err());
    assert_eq!(*host.files.borrow(), before);
    assert!(
        host.calls
            .borrow()
            .iter()
            .any(|call| call.contains("disable --now app-1-scheduler.timer"))
    );
    Ok(())
}

#[test]
fn a_failed_registry_write_restores_cron_and_reports_one_line() -> Result<()> {
    let (host, record) = upgrade();
    host.reject.set("/var/lib/sokmo/sites/1.json");
    configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![record.clone()], None)));
    assert_eq!(
        tuning_errors(&host),
        ["site 1: Could not save /var/lib/sokmo/sites/1.json"]
    );
    assert!(!host.unit("app-1-scheduler.timer").active);
    let site = record.site.target()?;
    let files = registry::render(&host, &site)?;
    assert!(registry::check_files(&host, &site, &files, registry::Access::Registered(&record))?.is_some());
    Ok(())
}

#[test]
fn configure_leaves_out_a_site_whose_units_restart() -> Result<()> {
    let (host, record) = upgrade();
    let configured = || configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![record.clone()], None)));
    let before = host.config(&registry::path(1))?;
    let restarts = crate::host::own_lock(&host, 1)?;
    configured();
    assert_eq!(tuning_errors(&host), ["site 1: A command of this site is running"]);
    assert_eq!(host.config(&registry::path(1))?, before);
    drop(restarts);
    configured();
    assert!(tuning_errors(&host).is_empty());
    assert_ne!(host.config(&registry::path(1))?, before);
    Ok(())
}

#[test]
fn a_previous_recorded_rendering_can_be_refreshed() -> Result<()> {
    let (host, mut record) = upgrade();
    let mut old = registry::previous(&record.site.target()?)?;
    old.web.contents.push_str("# Earlier agent release\n");
    host.install(&old.web.path, Some(&old.web.contents))?;
    record.remember(&old, &record.clone());
    reconcile(&host, &record, &[], None)?;
    assert_ne!(host.config(&old.web.path)?.unwrap(), old.web.contents);
    Ok(())
}

#[test]
fn failures_are_isolated_and_cleared_on_retry() -> Result<()> {
    let (host, first) = upgrade();
    let files = registry::previous(&first.site.target()?)?;
    host.install(&files.web.path, Some("edited"))?;
    let second = registry::Record {
        site: crate::tests::spec(2),
        user: "site_2".into(),
        uid: 1235,
        installed: Default::default(),
        coming: Default::default(),
        asleep: false,
    };
    let site = second.site.target()?;
    let old = registry::previous(&site)?;
    for f in [old.web, old.worker, old.site, sokmo_engine::site::legacy_cron(&site)?] {
        host.install(&f.path, Some(&f.contents))?;
    }
    host.reject.set("sysctl");
    configure_server(
        &host,
        ProvisionRole::AppDatabase,
        Ok((vec![first.clone(), second], None)),
    );
    let report: TuningReport = serde_json::from_str(&host.config(TUNING_STATUS)?.unwrap())?;
    assert_eq!(report.version, env!("CARGO_PKG_VERSION"));
    let errors = tuning_errors(&host);
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors[0].starts_with("sysctl:"));
    assert!(errors[1].starts_with("site 1:"));
    assert!(host.calls.borrow().iter().any(|call| call.contains("swapon")));
    assert!(host.exists(SLICE)? && host.exists(PG)?);
    assert_eq!(host.config(&files.web.path)?.unwrap(), "edited");
    assert!(host.exists("/etc/cron.d/sokmo-app-1")?);
    assert!(!host.exists(&files.timer.path)?);
    assert!(host.exists(&registry::render(&host, &site)?.timer.path)?);
    assert!(!host.exists("/etc/cron.d/sokmo-app-2")?);

    host.reject.set("");
    host.install(&files.web.path, Some(&files.web.contents))?;
    let saved = serde_json::from_str(&host.config(&registry::path(2))?.unwrap())?;
    configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![first, saved], None)));
    assert!(tuning_errors(&host).is_empty());
    assert!(host.exists(&files.timer.path)?);
    Ok(())
}

#[test]
fn a_run_that_did_not_reach_all_sites_is_seen() -> Result<()> {
    let (host, record) = upgrade();
    let run = |record: &registry::Record| {
        configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![record.clone()], None)));
    };
    let unfinished = ["The settings of this version are not finished."];
    // The site fails, and so does the new report.
    host.install(TUNING_STATUS, Some(r#"{"version":"0.0.1","failures":[]}"#))?;
    host.reject.set(TUNING_STATUS);
    run(&record);
    assert_eq!(tuning_errors(&host).len(), 1, "{:?}", tuning_errors(&host));
    host.install(TUNING_STATUS, Some(r#"{"version":"0.0.1","failures":[]}"#))?;
    assert_eq!(tuning_errors(&host), unfinished);
    host.reject.set("");
    run(&record);
    assert!(tuning_errors(&host).is_empty());
    let clean = host.config(TUNING_STATUS)?;

    // The same version again: the power goes, or the disk is full from the start.
    let saved = saved(&host)?;
    host.power.set(Some(1));
    run(&saved);
    host.power.set(None);
    assert_eq!(tuning_errors(&host), unfinished);
    host.install(TUNING_STATUS, clean.as_deref())?;
    host.room.set(Some(0));
    run(&saved);
    host.room.set(None);
    assert_eq!(tuning_errors(&host).len(), 1, "{:?}", tuning_errors(&host));
    run(&saved);
    assert!(tuning_errors(&host).is_empty());
    Ok(())
}

#[test]
fn a_package_that_ubuntu_did_not_finish_is_told_apart() {
    let host = Machine::default();
    for (status, unfinished) in [
        ("installed", false),
        ("half-configured", true),
        ("unpacked", true),
        ("triggers-pending", false),
        ("", false),
    ] {
        host.package.set(status);
        assert_eq!(package_unfinished(&host).unwrap(), unfinished, "{status}");
    }
    host.reject.set("dpkg-query");
    assert!(package_unfinished(&host).is_err(), "nobody knows");
}

#[test]
fn a_cron_site_can_be_removed_after_a_failed_upgrade() -> Result<()> {
    let (host, record) = upgrade();
    record.save(&host)?;
    let site = record.site.target()?;
    let files = registry::render(&host, &site)?;
    host.reject.set("enable --now");
    configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![record.clone()], None)));
    assert_eq!(tuning_errors(&host).len(), 1);
    host.reject.set("scheduler");
    registry::check_files(&host, &site, &files, registry::Access::Registered(&record))?;
    host.save("/var/lib/sokmo/site_1", b"owner-1:1234")?;
    crate::unregister(&host, std::slice::from_ref(&record), 1, false)?;
    assert!(!host.exists("/var/lib/sokmo/site_1")?);
    assert!(!host.exists(&registry::path(1))?);
    assert!(!host.exists("/etc/cron.d/sokmo-app-1")?);
    Ok(())
}

#[test]
fn a_removed_site_leaves_no_failed_unit() -> Result<()> {
    let (host, record) = upgrade();
    record.save(&host)?;
    configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![record.clone()], None)));
    host.save("/var/lib/sokmo/site_1", b"owner-1:1234")?;
    host.save(&registry::began_path(1), b"1700000000")?;
    host.calls.borrow_mut().clear();
    crate::unregister(&host, std::slice::from_ref(&record), 1, false)?;
    assert!(!host.exists(&registry::began_path(1))?);
    let calls = host.calls.borrow();
    let first = |part: &str| calls.iter().position(|call| call.contains(part));
    let reset = first("reset-failed").expect("the failed state is cleared");
    assert!(calls[reset].contains("app-1-scheduler.service") && calls[reset].contains("app-1-web.service"));
    assert!(first("daemon-reload").is_some_and(|reload| reload < reset));
    Ok(())
}

#[test]
fn registered_access_requires_a_complete_known_rendering() -> Result<()> {
    let (host, mut record) = upgrade();
    let site = record.site.target()?;
    let files = registry::render(&host, &site)?;
    let check =
        |record: &registry::Record| registry::check_files(&host, &site, &files, registry::Access::Registered(record));
    let cron = check(&record)?.unwrap();
    host.install(&cron, None)?;
    assert!(check(&record).is_err());
    let mut saved = registry::previous(&site)?;
    saved.web.contents.push_str("# Previous release\n");
    for file in registry::all(&saved) {
        host.install(&file.path, Some(&file.contents))?;
    }
    assert!(check(&record).is_err());
    record.remember(&saved, &record.clone());
    assert!(check(&record)?.is_none());
    host.install(&files.web.path, Some(&files.web.contents))?;
    assert!(check(&record).is_err());
    host.install(&files.worker.path, Some(&files.worker.contents))?;
    host.install(&files.site.path, Some(&files.site.contents))?;
    assert!(check(&record)?.is_none());
    host.install(&files.scheduler.path, Some("edited"))?;
    assert!(check(&record).is_err());
    Ok(())
}

#[test]
fn preserves_postgres_extensions_and_reports_later_overrides() -> Result<()> {
    let host = Machine::default();
    host.install(CADDY, Some(OLD_CADDY))?;
    host.preload.set("'timescaledb'");
    configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![], None)));
    assert!(tuning_errors(&host).is_empty());
    assert!(
        host.config(PG)?
            .unwrap()
            .contains("shared_preload_libraries = 'timescaledb,pg_stat_statements'")
    );
    host.calls.borrow_mut().clear();
    configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![], None)));
    assert!(!host.calls.borrow().iter().any(|line| writes_settings(line)));
    host.preload.set(" 'timescaledb' , \"auto_explain\", timescaledb ");
    host.override_preload.set(true);
    configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![], None)));
    assert!(
        host.config(PG)?
            .unwrap()
            .contains("'timescaledb,auto_explain,pg_stat_statements'")
    );
    assert_eq!(
        tuning_errors(&host),
        ["PostgreSQL: shared_preload_libraries is set by another file; pg_stat_statements not loaded"]
    );
    Ok(())
}

#[test]
fn a_server_with_an_unknown_web_server_keeps_its_files() -> Result<()> {
    let (host, record) = upgrade();
    assert_eq!(web_server(&host)?, WebServer::Caddy);
    host.install("/var/lib/sokmo/web_server.json", Some("\"caddy\""))?;
    assert_eq!(web_server(&host)?, WebServer::Caddy);
    for unknown in ["\"Nginx\"", "\"Caddy\"", "\"../caddy\"", ""] {
        host.install("/var/lib/sokmo/web_server.json", Some(unknown))?;
        let kept = |path: &str| path.contains("caddy") || path.contains("app-1");
        let files = || -> std::collections::BTreeMap<_, _> {
            let files = host.files.borrow();
            files
                .iter()
                .filter(|(path, _)| kept(path))
                .map(|(path, text)| (path.clone(), text.clone()))
                .collect()
        };
        let before = files();
        host.calls.take();
        configure_server(&host, ProvisionRole::App, Ok((vec![record.clone()], None)));
        let errors = tuning_errors(&host);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors[0].starts_with("web server: Unknown web server: "), "{errors:?}");
        assert!(errors[1].starts_with("site 1: Unknown web server: "), "{errors:?}");
        assert!(crate::apply(&host, record.site.clone(), std::slice::from_ref(&record)).is_err());
        assert_eq!(files(), before);
        assert!(!host.calls.take().iter().any(|call| call.contains("caddy")));
    }
    Ok(())
}

#[test]
fn caddy_preserves_other_global_options_and_custom_servers() -> Result<()> {
    const SERVERS: &str = "\tservers {\n\t\ttimeouts {\n\t\t\tread_header 10s\n\t\t\tidle 2m\n\t\t}\n\t}\n";
    let host = Machine::default();
    let options = "email ops@example.com\n\tacme_dns cloudflare {env.CF}\n\tlog { output file /var/log/caddy/x.log }";
    let initial = OLD_CADDY.replace("email ops@example.com", options);
    host.install(CADDY, Some(&initial))?;
    tune_web_server(&host, WebServer::Caddy)?;
    let updated = host.config(CADDY)?.unwrap();
    assert!(updated.contains(options) && updated.contains(SERVERS));
    host.calls.borrow_mut().clear();
    tune_web_server(&host, WebServer::Caddy)?;
    assert!(host.calls.borrow().is_empty());

    let commented = updated.replace("grace_period 10s", "grace_period 30s # drain");
    let tuned = WebServer::Caddy.tune(&commented).unwrap();
    assert_eq!(tuned.warning, None);
    assert_eq!(tuned.config, commented.replace("30s # drain", "10s # drain"));
    let custom = "  servers {\n    trusted_proxies static private_ranges\n    grace_period 1s\n  }\n";
    let changed = updated
        .replace(SERVERS, custom)
        .replace("grace_period 10s", "grace_period 2m");
    host.install(CADDY, Some(&changed))?;
    configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![], None)));
    assert_eq!(host.config(CADDY)?.unwrap(), updated.replace(SERVERS, custom));
    assert_eq!(
        tuning_errors(&host),
        ["Caddy: Caddy servers block managed by someone else; timeouts not applied"]
    );
    host.install(CADDY, Some("{\n\tadmin off\n}\n"))?;
    configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![], None)));
    assert_eq!(tuning_errors(&host), ["Caddy: Expected Sokmo's Caddy admin socket"]);
    assert_eq!(host.config(CADDY)?.unwrap(), "{\n\tadmin off\n}\n");
    Ok(())
}

#[test]
fn diagnosis_requires_a_registered_site_and_only_reads_it() -> Result<()> {
    let (host, record) = upgrade();
    host.calls.borrow_mut().clear();
    assert!(
        matches!(crate::diagnose(&host, &[], 1, None, false), Err(error) if error.to_string() == "Unregistered site")
    );
    assert!(host.calls.borrow().is_empty());
    let file = format!("{}/shared/.env", record.site.target()?.base_dir);
    host.install(&file, Some("DATABASE_URL=postgres://shop:secret@127.0.0.1:5432/shop\n"))?;
    host.calls.borrow_mut().clear();
    let report = crate::diagnose(&host, &[record], 1, Some(123), false)?;
    let data = serde_json::to_value(report)?;
    assert_eq!(data["web"]["ActiveState"], "failed");
    assert_eq!(data["web"]["SubState"], "failed");
    assert_eq!(data["web"]["Result"], "exit-code");
    assert_eq!(data["workers"][1]["NRestarts"], 1);
    assert_eq!(data["workers"][0]["ExecMainStatus"], 2);
    assert_eq!(data["oom_kills"], serde_json::json!({"slice":3, "web":0}));
    assert_eq!(data["memory"]["MemAvailable"], 1234);
    assert_eq!(
        data["postgres"],
        serde_json::json!({"active":true,"max_connections":100,"backends":73,"site_connections":4,"reserved":3})
    );
    assert_eq!(data["disks"].as_array().unwrap().len(), 2);
    assert_eq!(data["app_log"].as_array().unwrap().len(), 40);
    assert_eq!(data["app_log"][0], "line2");
    assert_eq!(data["app_log"][39], "line41");
    assert!(!host.calls.borrow().iter().any(|line| line.starts_with("write ")));
    Ok(())
}

/// An app server has no PostgreSQL, and a site can have its data on another server or in a file.
#[test]
fn diagnosis_asks_postgresql_only_for_a_site_that_has_its_data_there() -> Result<()> {
    let url = |host: &str| format!("DATABASE_URL=postgres://shop:secret@{host}:5432/shop\n");
    for (role, environment, asked) in [
        ("app_database", url("127.0.0.1"), true),
        ("app_database", url("10.0.0.2") + &url("127.0.0.1"), true),
        ("app_database", url("127.0.0.1") + &url("10.0.0.2"), false),
        (
            "app_database",
            url("127.0.0.1").replace("/shop\n", "/shop?host=/var/run/postgresql\n"),
            true,
        ),
        (
            "app_database",
            url("127.0.0.1").replace("/shop\n", "/shop?host=10.0.0.2\n"),
            false,
        ),
        ("app_database", url("10.0.0.2"), false),
        ("app_database", "DB_CONNECTION=sqlite\n".to_owned(), false),
        ("app", url("10.0.0.2"), false),
        ("app", url("127.0.0.1"), false),
    ] {
        let (host, record) = upgrade();
        host.install("/var/lib/sokmo/role.json", Some(&format!("\"{role}\"")))?;
        let file = format!("{}/shared/.env", record.site.target()?.base_dir);
        host.install(&file, Some(&environment))?;
        let data = serde_json::to_value(crate::diagnose(&host, &[record], 1, Some(123), false)?)?;
        let counted = data["postgres"]["max_connections"].is_number();
        assert_eq!(counted, asked, "{role} {environment}");
        assert_eq!(data["postgres"]["active"], true);
    }
    // For an app on Rust the first of two lines counts.
    for (first, second, asked) in [("10.0.0.2", "127.0.0.1", false), ("127.0.0.1", "10.0.0.2", true)] {
        let (host, mut record) = upgrade();
        host.install("/var/lib/sokmo/role.json", Some("\"app_database\""))?;
        record.site.runtime = Some(sokmo_engine::Runtime::Rust);
        let file = format!("{}/shared/.env", record.site.target()?.base_dir);
        host.install(&file, Some(&(url(first) + &url(second))))?;
        let data = serde_json::to_value(crate::diagnose(&host, &[record], 1, Some(123), false)?)?;
        assert_eq!(data["postgres"]["max_connections"].is_number(), asked, "{first}");
    }
    Ok(())
}

#[test]
fn database_tunnels_are_per_key_even_on_a_shared_account() -> Result<()> {
    use crate::{SiteKeys, site_keys};
    let (host, first) = upgrade();
    let mut second = crate::tests::spec(2);
    second.user = Some(first.user.clone());
    second.share_with = Some(first.site.owner.clone());
    second.database = Some("shop_2".into());
    let second = registry::Record {
        site: second,
        ..first.clone()
    };
    let both = [first, second];
    let local = both[0].site.target()?;
    let remote = both[1].site.target()?;
    let a = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHGyPZOZ7RwcsKpAgGTF20qbMR/+iyB0Ro2LjbvrAfBv";
    let b = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKgJOUNrHbxyABo7DqCDM1/zAFBkOxENaJvCSzg3Vve1";
    let path = "/etc/ssh/sokmo/authorized_keys/site_1";
    let rule = "/etc/ssh/sshd_config.d/89-sokmo-site_1.conf";
    let legacy: SiteKeys = serde_json::from_value(serde_json::json!({"version":1,"keys":[a]}))?;
    assert!(serde_json::to_value(&legacy)?.get("database_address").is_none());
    site_keys(&host, &both, &local, 1234, legacy)?;
    assert_eq!(host.config(path)?.unwrap(), format!("{}{a}\n", crate::SITE_OPTIONS));
    assert!(!host.exists(rule)?);
    let sync = |version, keys: Vec<&str>| {
        site_keys(
            &host,
            &both,
            &remote,
            1234,
            SiteKeys {
                version,
                database_address: Some("10.9.2.5".parse().unwrap()),
                database_kind: Default::default(),
                keys: keys.into_iter().map(str::to_owned).collect(),
            },
        )
    };
    sync(1, vec![b])?;
    assert_eq!(
        host.config(rule)?.unwrap(),
        "Match User site_1\n    PermitOpen 10.9.2.5:5432 127.0.0.1:5432\nMatch all\n"
    );
    let lines = host.config(path)?.unwrap();
    assert!(lines.contains(&format!("{}{a}\n", crate::SITE_OPTIONS)));
    assert!(lines.contains(&format!(
        "restrict,pty,port-forwarding,permitopen=\"10.9.2.5:5432\" {b}\n"
    )));
    sync(2, vec![a, b])?;
    let lines = host.config(path)?.unwrap();
    assert_eq!(lines.lines().count(), 2);
    assert!(lines.contains(&format!(
        "permitopen=\"10.9.2.5:5432\",permitopen=\"127.0.0.1:5432\" {a}\n"
    )));
    sync(3, vec![b])?;
    assert!(host.calls.borrow().iter().any(|call| call.contains("terminate-user")));
    sync(4, vec![])?;
    assert!(!host.exists(rule)?);
    assert_eq!(host.config(path)?.unwrap(), format!("{}{a}\n", crate::SITE_OPTIONS));

    // One in MySQL beside it: its key gets to that program and not to PostgreSQL.
    let mysql = serde_json::json!({"version":5,"keys":[b],"database_address":"127.0.0.1","database_kind":"mysql"});
    site_keys(&host, &both, &remote, 1234, serde_json::from_value(mysql)?)?;
    assert_eq!(
        host.config(rule)?.unwrap(),
        "Match User site_1\n    PermitOpen 127.0.0.1:3306 127.0.0.1:5432\nMatch all\n"
    );
    assert!(host.config(path)?.unwrap().contains(&format!(
        "restrict,pty,port-forwarding,permitopen=\"127.0.0.1:3306\" {b}\n"
    )));
    Ok(())
}

#[test]
fn moving_a_database_checks_sshd_rolls_back_and_retires_the_old_tunnel() -> Result<()> {
    use crate::{SiteKeys, site_keys};
    let (host, record) = upgrade();
    let site = record.site.target()?;
    let key = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHGyPZOZ7RwcsKpAgGTF20qbMR/+iyB0Ro2LjbvrAfBv";
    let path = "/etc/ssh/sokmo/authorized_keys/site_1";
    let rule = "/etc/ssh/sshd_config.d/89-sokmo-site_1.conf";
    let sync = |version, address: Option<&str>| {
        site_keys(
            &host,
            std::slice::from_ref(&record),
            &site,
            record.uid,
            SiteKeys {
                version,
                keys: vec![key.into()],
                database_address: address.map(|ip| ip.parse().unwrap()),
                database_kind: Default::default(),
            },
        )
    };
    sync(1, Some("10.9.2.5"))?;
    let initial = host.files.borrow().clone();
    assert_eq!(
        initial[rule],
        "Match User site_1\n    PermitOpen 10.9.2.5:5432\nMatch all\n"
    );
    assert_eq!(
        initial[path],
        format!("restrict,pty,port-forwarding,permitopen=\"10.9.2.5:5432\" {key}\n")
    );
    let history = host.calls.borrow().join("\n");
    assert!(history.find("sshd -t").unwrap() < history.find("reload ssh.service").unwrap());
    for failure in ["sshd -t", "sshd -T", "reload ssh.service"] {
        host.calls.borrow_mut().clear();
        host.reject.set(failure);
        assert!(sync(2, Some("203.0.113.4")).is_err());
        assert_eq!(*host.files.borrow(), initial);
        assert_eq!(
            host.calls.borrow().iter().any(|call| call.contains("reload ssh")),
            failure == "reload ssh.service"
        );
    }
    host.reject.set("");
    host.calls.borrow_mut().clear();
    crate::upgrade_site_keys(&host, &record, std::slice::from_ref(&record))?;
    sync(1, Some("10.9.2.5"))?;
    assert_eq!(*host.files.borrow(), initial);
    assert!(
        !host
            .calls
            .borrow()
            .iter()
            .any(|call| call.contains("reload ssh") || call.contains("terminate-user"))
    );
    sync(2, Some("203.0.113.4"))?;
    sync(1, Some("10.9.2.5"))?;
    assert!(
        host.calls
            .borrow()
            .iter()
            .any(|call| call.contains("sshd|sshd-session"))
    );
    for file in [rule, path] {
        let content = host.config(file)?.unwrap();
        assert!(content.contains("203.0.113.4:5432") && !content.contains("10.9.2.5"));
    }
    sync(3, None)?;
    assert_eq!(host.config(path)?.unwrap(), format!("restrict,pty {key}\n"));
    assert!(host.config(rule)?.unwrap().contains("PermitOpen none"));
    sync(4, Some("2001:db8::4"))?;
    assert!(
        host.config(path)?
            .unwrap()
            .contains("permitopen=\"[2001:db8::4]:5432\"")
    );
    crate::unregister(&host, &[record], site.id, false)?;
    assert!(!host.exists(rule)? && !host.exists(path)? && !host.exists(&crate::grants_path(site.id))?);
    Ok(())
}

#[test]
fn site_tunnels_reject_non_literal_addresses_and_ports_before_writing() -> Result<()> {
    let (host, record) = upgrade();
    let site = record.site.target()?;
    let initial = host.files.borrow().clone();
    for address in [
        "",
        "*",
        "db.example.org",
        "10.0.0.1:22",
        "10.0.0.1:5432",
        "10.0.0.1\nMatch all",
        "0.0.0.0",
        "::",
        "127.0.0.2",
        "::ffff:127.0.0.1",
        "224.0.0.1",
    ] {
        let data = serde_json::json!({"keys":[], "version":1, "database_address":address});
        if let Ok(request) = serde_json::from_value(data) {
            assert!(
                crate::site_keys(&host, &[], &site, record.uid, request).is_err(),
                "{address}"
            );
        }
    }
    assert_eq!(*host.files.borrow(), initial);
    Ok(())
}

#[test]
fn friendly_sites_share_only_a_verified_account_and_keep_independent_grants() -> Result<()> {
    use crate::{SiteKeys, apply, registered, site_keys, unregister};
    let host = Machine::default();
    let mut first = crate::tests::spec(1);
    first.user = Some("shop".into());
    first.database = Some("shop".into());
    let mut second = crate::tests::spec(2);
    second.user = first.user.clone();
    second.share_with = Some(first.owner.clone());
    second.database = Some("shop_2".into());
    let read = |id| registry::one(&host, id).map(Option::unwrap);
    host.group.set("shop");
    assert!(
        apply(&host, first.clone(), &[])
            .unwrap_err()
            .to_string()
            .contains("Unix group shop")
    );
    assert!(!host.exists("/var/lib/sokmo/sites/shop.pending")? && !host.shop.get());
    host.group.set("");
    host.shop.set(true);
    assert!(apply(&host, first.clone(), &[]).is_err());
    host.shop.set(false);
    assert!(apply(&host, second.clone(), &[]).is_err());
    apply(&host, first.clone(), &[])?;
    let one = [read(1)?];
    assert!(host.shop.get() && host.joined.get());
    assert!(host.live_rules.borrow().contains("elements = { 1236 }"));
    let mut wrong = one.clone();
    wrong[0].uid += 1;
    assert!(apply(&host, second.clone(), &wrong).is_err());
    host.joined.set(false);
    assert!(apply(&host, second.clone(), &one).is_err());
    host.joined.set(true);
    let mut duplicate = second.clone();
    duplicate.database = first.database.clone();
    assert!(apply(&host, duplicate.clone(), &one).is_err());
    duplicate.database = second.database.clone();
    duplicate.share_with = None;
    assert!(apply(&host, duplicate, &one).is_err());

    const A: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHGyPZOZ7RwcsKpAgGTF20qbMR/+iyB0Ro2LjbvrAfBv";
    const B: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKgJOUNrHbxyABo7DqCDM1/zAFBkOxENaJvCSzg3Vve1";
    let path = "/etc/ssh/sokmo/authorized_keys/shop";
    host.install(path, Some(&format!("restrict,pty {A} laptop\n")))?;
    host.install(&registry::keys_version_path(1), Some("4"))?;
    host.group.set("shop_2");
    assert!(
        apply(&host, second.clone(), &one)
            .unwrap_err()
            .to_string()
            .contains("Unix group")
    );
    host.group.set("");
    apply(&host, second.clone(), &one)?;
    assert!(
        host.live_rules
            .borrow()
            .contains("skuid 1236 tcp dport != { 53, 5432, 8101, 8102 } drop")
    );
    let both = [read(1)?, read(2)?];
    let (_, site1, files1, _) = registered(&host, &both, 1)?;
    let (_, site2, files2, _) = registered(&host, &both, 2)?;
    assert_ne!(site1.database, site2.database);
    assert_ne!(site1.base_dir, site2.base_dir);
    assert_eq!(site2.base_dir, "/home/shop/app-2");
    assert!(files2.web.contents.contains("User=shop\n"));
    let sync = |site: &sokmo_engine::SiteTarget, version, keys: Vec<&str>| {
        site_keys(
            &host,
            &both,
            site,
            1236,
            SiteKeys {
                database_address: Some(std::net::Ipv4Addr::LOCALHOST.into()),
                database_kind: Default::default(),
                version,
                keys: keys.into_iter().map(str::to_owned).collect(),
            },
        )
    };
    sync(&site2, 1, vec![B])?;
    sync(&site1, 3, vec![])?;
    let contents = host.config(path)?.unwrap();
    assert!(contents.contains(A) && contents.contains(B));
    sync(&site2, 2, vec![A, B])?;
    assert_eq!(host.config(path)?.unwrap().lines().count(), 2);
    sync(&site1, 5, vec![])?;
    assert!(host.config(path)?.unwrap().contains(A));
    assert!(!host.calls.borrow().iter().any(|call| call.contains("terminate-user")));
    host.reject.set("terminate-user");
    assert!(sync(&site2, 3, vec![B]).is_err());
    host.reject.set("");
    sync(&site1, 5, vec![])?;
    assert!(!host.exists(&format!("{}/shop.revoking", registry::DIR))?);
    assert!(!host.config(path)?.unwrap().contains(A));
    sync(&site1, 6, vec![A])?;
    assert_eq!(
        host.config(IDENT)?.unwrap(),
        "sokmo postgres postgres\nsokmo shop shop\nsokmo shop shop_2\n"
    );
    host.install("/home/shop/app-1/shared/pg-ca.pem", Some("ca"))?;
    host.install("/home/shop/app-2/shared/.env", Some("keep"))?;
    crate::owner_in(&["--owner", "owner-1", "site", "removal", "1"])?;
    let removal = || registry::removal(&host, 1, Some("owner-1"));
    let before = removal()?;
    assert!(!before.begun && before.registered);
    host.reject.set("daemon-reload");
    assert!(unregister(&host, &both, 1, false).is_err());
    assert!(host.exists(&registry::removing(1))? && !host.exists(&files1.web.path)?);
    let answer = removal()?;
    assert!(answer.begun);
    crate::kept_answers::keep("site-removal", &answer);
    assert!(registry::removal(&host, 1, None).is_err());
    assert!(registry::removal(&host, 1, Some("another")).is_err());
    assert!(registered(&host, &both, 1).is_err());
    assert!(unregister(&host, &both, 2, false).is_err());
    assert!(apply(&host, first, &both).is_err());
    host.reject.set("");
    reconcile(&host, &both[0], &both, None)?;
    assert!(!host.exists(&files1.web.path)?);
    unregister(&host, &both, 1, false)?;
    assert!(!host.exists("/home/shop/app-1/shared/pg-ca.pem")?);
    assert!(host.exists("/home/shop/app-2/shared/.env")?);
    assert!(
        host.live_rules
            .borrow()
            .contains("skuid 1236 tcp dport != { 53, 5432, 8102 } drop")
    );
    assert!(host.live_rules.borrow().contains("elements = { 1236 }"));
    assert!(!host.exists(&registry::removing(1))?);
    let after = removal()?;
    assert!(!after.begun && !after.registered);
    assert_eq!(
        host.config(IDENT)?.unwrap(),
        "sokmo postgres postgres\nsokmo shop shop_2\n"
    );
    assert!(
        host.calls
            .borrow()
            .iter()
            .any(|s| s.contains("ALTER ROLE %I NOLOGIN','shop'"))
    );
    assert!(host.shop.get());
    assert!(
        host.calls
            .borrow()
            .iter()
            .any(|call| call.ends_with("/usr/bin/rm -rf --one-file-system -- /home/shop/app-1"))
    );
    assert!(!host.exists(&files1.web.path)?);
    assert_eq!(host.config(path)?.unwrap(), format!("{}{B}\n", crate::SITE_OPTIONS));
    let remaining = [read(2)?];
    apply(&host, second, &remaining)?;
    host.save("/var/lib/sokmo/account.shop", b"owner-1:1236")?;
    host.reject.set("/usr/bin/pkill -KILL -u 1236");
    assert!(unregister(&host, &remaining, 2, false).is_err());
    assert!(!host.joined.get() && host.exists(&registry::removing(2))?);
    assert!(host.live_rules.borrow().contains("elements = { 1236 }"));
    host.reject.set("");
    unregister(&host, &remaining, 2, false)?;
    assert!(!host.live_rules.borrow().contains("elements"));
    assert!(!host.live_rules.borrow().contains("tcp dport"));
    assert_eq!(*host.live_rules.borrow(), host.config(guard::RULES)?.unwrap());
    assert!(!host.shop.get() && !host.exists(path)? && !host.exists(&registry::path(2))?);
    assert!(!host.exists("/var/lib/sokmo/account.shop")?);
    assert!(!host.exists("/var/lib/sokmo/sites/shop.retired")?);
    assert!(!host.exists(&registry::removing(2))?);
    assert_eq!(host.config(IDENT)?.unwrap(), "sokmo postgres postgres\n");
    let history = host.calls.borrow().join("\n");
    assert!(history.contains("pkill -KILL -u 1236"));
    assert!(history.contains("usermod --shell /usr/sbin/nologin shop"));
    assert!(history.contains("crontab -r -u shop"));
    assert!(!history.contains("rm -rf -- /home/shop/app-2") && !history.contains("DROP DATABASE"));
    Ok(())
}

#[test]
fn sharing_a_legacy_account_requires_its_record_and_explicit_selection() -> Result<()> {
    let (host, record) = upgrade();
    let mut second = crate::tests::spec(2);
    second.user = Some("site_1".into());
    second.database = Some("shop_2".into());
    let records = [record];
    assert!(crate::apply(&host, second.clone(), &records).is_err());
    second.share_with = Some(records[0].site.owner.clone());
    crate::apply(&host, second, &records)?;
    let saved = registry::one(&host, 2)?.unwrap();
    assert_eq!(saved.uid, records[0].uid);
    assert_eq!(saved.site.target()?.base_dir, "/home/site_1/app-2");
    assert_eq!(saved.site.database_name(), "shop_2");
    Ok(())
}

#[test]
fn peer_maps_only_registered_pairs_and_reloads_only_on_change() -> Result<()> {
    let (host, first) = upgrade();
    let mut second = crate::tests::spec(2);
    second.user = Some(first.user.clone());
    second.share_with = Some(first.site.owner.clone());
    second.database = Some("redis".into());
    let second = registry::Record {
        site: second,
        ..first.clone()
    };
    let hba = "# defaults\nlocal all postgres peer\nlocal all all  peer  # socket\nlocal replication all peer\nhost all all 127.0.0.1/32 scram-sha-256\n";
    let ident = "# preserve\nother admin operator\nsokmo redis redis\n";
    host.install(HBA, Some(hba))?;
    host.install(IDENT, Some(ident))?;
    host.invalid_peer.set(true);
    assert!(peer(&host, [&first, &second]).is_err());
    assert!(!host.calls.borrow().iter().any(|s| s.contains("main reload")));
    assert_eq!(host.config(HBA)?.unwrap(), hba);
    assert_eq!(host.config(IDENT)?.unwrap(), ident);
    host.invalid_peer.set(false);
    host.reject.set("main reload");
    assert!(peer(&host, [&first, &second]).is_err());
    assert_eq!(host.config(HBA)?.unwrap(), hba);
    assert_eq!(host.config(IDENT)?.unwrap(), ident);
    host.reject.set("");
    peer(&host, [&first, &second])?;
    assert_eq!(host.config(HBA)?.unwrap(), hba.replace("peer", "peer map=sokmo"));
    assert_eq!(
        host.config(IDENT)?.unwrap(),
        "# preserve\nother admin operator\nsokmo postgres postgres\nsokmo site_1 redis\nsokmo site_1 site_1\n"
    );
    host.calls.borrow_mut().clear();
    peer(&host, [&second, &first])?;
    assert!(
        !host
            .calls
            .borrow()
            .iter()
            .any(|s| s.starts_with("write ") || s.contains("main reload"))
    );
    host.save("/var/lib/sokmo/peer-reload", b"1")?;
    peer(&host, [&first, &second])?;
    assert!(host.calls.borrow().iter().any(|s| s.contains("main reload")));
    assert!(!host.exists("/var/lib/sokmo/peer-reload")?);
    host.save(&registry::removing(2), b"timer")?;
    peer(&host, [&first, &second])?;
    assert!(!host.config(IDENT)?.unwrap().contains("redis"));
    Ok(())
}

#[test]
fn removal_checks_first_and_can_finish_after_the_registry_entry_is_gone() -> Result<()> {
    let (host, first) = upgrade();
    host.install("/etc/cron.d/sokmo-app-1", Some("unmanaged"))?;
    assert!(crate::unregister(&host, &[first], 1, false).is_err());
    let path = registry::removing(1);
    assert!(!host.exists(&path)?);
    assert!(!registry::removal(&host, 1, Some("owner-1"))?.begun);
    crate::unregister(&host, &[], 1, false)?;
    host.save(&path, b"cron")?;
    crate::unregister(&host, &[], 1, false)?;
    assert!(!host.exists(&path)?);
    Ok(())
}

#[test]
fn changing_a_site_port_revokes_the_old_loopback_exception() -> Result<()> {
    let host = Machine::default();
    let mut site = crate::tests::spec(1);
    site.user = Some("shop".into());
    site.database = Some("shop".into());
    crate::apply(&host, site.clone(), &[])?;
    let old = registry::one(&host, 1)?.unwrap();
    site.port = 8111;
    crate::apply(&host, site, &[old])?;
    assert!(
        host.live_rules
            .borrow()
            .contains("skuid 1236 tcp dport != { 53, 5432, 8111 } drop")
    );
    assert!(!host.live_rules.borrow().contains("8101"));
    Ok(())
}

/// Its own test is in `database/tests.rs`. This is what its neighbours do once it is there.
#[test]
fn the_neighbours_of_mysql_make_room_for_it() -> Result<()> {
    let (host, record) = upgrade();
    guard(&host, [&record])?;
    let ports = || host.config(guard::RULES).map(|rules| rules.unwrap());
    assert!(ports()?.contains("tcp dport != { 53, 5432, 8101 } drop"));

    host.save("/var/lib/sokmo/database.json", br#"{"kind":"mysql","version":"9.7"}"#)?;
    host.save("/var/lib/sokmo/database-unfinished", b"")?;
    guard(&host, [&record])?;
    assert!(!ports()?.contains("3306"), "not before it is complete");

    host.install("/var/lib/sokmo/database-unfinished", None)?;
    guard(&host, [&record])?;
    assert!(ports()?.contains("tcp dport != { 53, 3306, 5432, 8101 } drop"));
    assert!(!ports()?.contains("33060"));

    let alone = Tuning::new(3915, 80_000_000_000).slice(false);
    let beside = Tuning::new(3915, 80_000_000_000)
        .beside(Some(DatabaseKind::Mysql))
        .slice(false);
    assert!(alone.contains("MemoryMax=2763M"), "{alone}");
    assert!(beside.contains("MemoryMax=2283M"), "{beside}");
    Ok(())
}

#[test]
fn metadata_guard_rebuilds_the_uid_set_and_repairs_lost_rules() -> Result<()> {
    let (host, first) = upgrade();
    let second = registry::Record {
        site: crate::tests::spec(2),
        user: "site_2".into(),
        uid: 1235,
        installed: Default::default(),
        coming: Default::default(),
        asleep: false,
    };
    host.save(CONFIGURED_STAMP, b"0.7.0\n")?;
    guard(&host, [&second, &first, &first])?;
    let rules = host.config(guard::RULES)?.unwrap();
    assert_eq!(*host.live_rules.borrow(), rules);
    assert!(rules.contains("destroy table inet sokmo_guard\ntable inet sokmo_guard"));
    assert!(rules.contains("set site_uids { type uid; elements = { 1234, 1235 }; }"));
    assert!(rules.contains("type filter hook output priority -1; policy accept;"));
    assert!(rules.contains("ip daddr { 169.254.169.254, 100.100.100.200 } meta skuid @site_uids reject"));
    assert!(rules.contains("ip6 daddr fd00:ec2::254 meta skuid @site_uids reject"));
    assert_eq!(
        rules
            .lines()
            .map(str::trim)
            .filter(|line| line.contains("oifname"))
            .collect::<Vec<_>>(),
        [
            r#"oifname "lo" ct direction reply accept"#,
            r#"oifname "lo" meta skuid 1234 tcp dport != { 53, 5432, 8101 } drop"#,
            r#"oifname "lo" meta skuid 1235 tcp dport != { 53, 5432, 8102 } drop"#,
        ]
    );
    assert!(!rules.contains("flush") && !rules.contains("skgid") && !rules.contains("ufw"));
    let unit = host.config(guard::UNIT)?.unwrap();
    assert!(unit.contains("Before=network-pre.target sysinit.target"));
    assert!(unit.contains(&format!("ExecStart=/usr/sbin/nft -f {}", guard::RULES)));
    assert!(host.guard_enabled.get());
    assert!(!configured(&host));
    host.save(CONFIGURED_STAMP, env!("CARGO_PKG_VERSION").as_bytes())?;
    assert!(configured(&host));

    host.live_rules.replace(rules.replace("1234, 1235", "1235,\n\t1234"));
    assert!(configured(&host));
    host.live_rules
        .replace(rules.replace("53, 5432, 8101", "8101,\n 53, 5432"));
    assert!(configured(&host));
    host.live_rules.replace(rules.replace("meta skuid", "skuid"));
    assert!(configured(&host));
    host.live_rules.replace(rules.replace("8101", "8102"));
    assert!(!configured(&host));
    host.live_rules.replace(rules.replace("tcp dport !=", "tcp dport"));
    assert!(!configured(&host));
    host.live_rules.replace(rules.replace("1234, 1235", "1235"));
    assert!(!configured(&host));
    host.live_rules.borrow_mut().clear();
    assert!(!configured(&host));
    host.calls.borrow_mut().clear();
    guard(&host, [&first, &second])?;
    assert_eq!(*host.live_rules.borrow(), rules);
    assert!(configured(&host));
    assert!(
        !host
            .calls
            .borrow()
            .iter()
            .any(|call| call.starts_with("write ") || call.contains("systemctl enable"))
    );
    host.guard_enabled.set(false);
    assert!(!configured(&host));
    guard(&host, [&first, &second])?;
    assert!(configured(&host));
    Ok(())
}

#[test]
fn metadata_failure_restores_boot_files_and_leaves_the_live_table_in_place() -> Result<()> {
    for failure in ["nft -c", "systemctl daemon-reload", "systemctl enable", "nft -f"] {
        let (host, record) = upgrade();
        host.install(guard::RULES, Some("old rules"))?;
        host.install(guard::UNIT, Some("old unit"))?;
        host.live_rules.replace("old rules".into());
        let before = host.files.borrow().clone();
        host.save(CONFIGURED_STAMP, env!("CARGO_PKG_VERSION").as_bytes())?;
        host.reject.set(failure);
        let error = guard(&host, [&record]).unwrap_err();
        assert!(format!("{error:#}").contains(failure));
        assert_eq!(*host.files.borrow(), before);
        assert_eq!(*host.live_rules.borrow(), "old rules");
        assert!(!host.guard_enabled.get());
        assert!(!configured(&host));
    }
    Ok(())
}

#[test]
fn metadata_failure_blocks_new_account_access_until_retry() -> Result<()> {
    let host = Machine::default();
    let mut site = crate::tests::spec(1);
    site.user = Some("shop".into());
    site.database = Some("shop".into());
    guard(&host, [])?;
    let empty = host.config(guard::RULES)?.unwrap();
    host.reject.set("nft -f");
    assert!(crate::apply(&host, site.clone(), &[]).is_err());
    assert!(host.shop.get() && !host.joined.get());
    assert!(!host.exists(&registry::path(1))?);
    assert_eq!(*host.live_rules.borrow(), empty);
    assert_eq!(host.config(guard::RULES)?.unwrap(), empty);
    assert!(host.guard_enabled.get());
    host.reject.set("");
    crate::apply(&host, site, &[])?;
    assert!(host.joined.get());
    assert!(host.live_rules.borrow().contains("elements = { 1236 }"));
    Ok(())
}

#[test]
fn app_only_registration_upgrade_and_removal_skip_postgres() -> Result<()> {
    let host = Machine::default();
    host.install("/var/lib/sokmo/role.json", Some("\"app\""))?;
    let mut spec = crate::tests::spec(1);
    spec.user = Some("shop".into());
    spec.database = Some("shop".into());
    crate::apply(&host, spec, &[])?;
    let record = registry::one(&host, 1)?.unwrap();
    let records = [record];
    reconcile(&host, &records[0], &records, None)?;
    crate::unregister(&host, &records, 1, false)?;
    assert!(
        !host
            .calls
            .borrow()
            .iter()
            .any(|s| s.contains("psql") || s.contains("pg_lsclusters"))
    );
    Ok(())
}

mod database_certificates {
    use super::*;
    use serde_json::json;

    const GRANTS: &str = "/var/lib/sokmo/databases.json";
    const PG: &str = "/var/lib/sokmo/pg-server.pem";
    const MYSQL: &str = "/var/lib/sokmo/mysql-server.pem";
    const SOON: &str = "Jan 28 08:00:00 2027 GMT";
    const END: &str = "28 Jan 2027, 08:00 UTC";

    fn access(kind: DatabaseKind, name: &str) -> serde_json::Value {
        json!({"site":{"kind":kind,"name":name,"owner":format!("owner-{name}")},
            "address":"203.0.113.9","source":"203.0.113.4","public":true,"access":"Active"})
    }

    fn server(kind: DatabaseKind) -> Result<Machine> {
        let host = Machine::default();
        host.install("/var/lib/sokmo/role.json", Some("\"database\""))?;
        host.listen.set("localhost,203.0.113.9");
        host.unused.set(Some(false));
        configure_server(&host, ProvisionRole::Database, Ok((vec![], None)));
        assert!(tuning_errors(&host).is_empty());
        for (_, path) in mysql_config::tls_files() {
            host.files.borrow_mut().insert(path, "its copy".into());
        }
        let sites = [access(kind, "shop"), access(kind, "blog")];
        host.save(GRANTS, &serde_json::to_vec(&sites)?)?;
        host.calls.take();
        Ok(host)
    }

    #[test]
    fn thirty_days_left_brings_one_reload_and_clears_the_warning() -> Result<()> {
        let host = server(DatabaseKind::Postgresql)?;
        host.install(PG, Some(SOON))?;
        let errors = tuning_errors(&host);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains(END) && errors[0].contains("renew"));
        assert_eq!(
            host.calls
                .borrow()
                .iter()
                .filter(|s| s.contains("openssl x509"))
                .count(),
            1
        );
        configure_server(&host, ProvisionRole::Database, Ok((vec![], None)));
        assert!(tuning_errors(&host).is_empty());
        let calls = host.calls.borrow();
        assert!(calls.iter().any(|s| s.ends_with("main reload")));
        assert!(!calls.iter().any(|s| s.ends_with("main restart")));
        Ok(())
    }

    #[test]
    fn only_under_sixty_days_including_an_ended_certificate() -> Result<()> {
        for kind in DatabaseKind::ALL {
            let host = server(kind)?;
            let path = if kind.is_default() { PG } else { MYSQL };
            for date in ["Feb 28 08:00:00 2027 GMT", "Feb 27 08:00:00 2027 GMT"] {
                host.install(path, Some(date))?;
                assert!(tuning_errors(&host).is_empty());
            }
            for (date, words) in [
                ("Feb 27 07:59:59 2027 GMT", "27 Feb 2027, 07:59 UTC"),
                ("Dec 28 08:00:00 2026 GMT", "expired"),
            ] {
                host.install(path, Some(date))?;
                let errors = tuning_errors(&host);
                assert_eq!(errors.len(), 1, "{kind:?} {date} {errors:?}");
                assert!(
                    errors[0].contains(kind.name()) && errors[0].contains(words),
                    "{errors:?}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn missing_or_unreadable_with_another_tuning_error() -> Result<()> {
        for kind in DatabaseKind::ALL {
            let host = server(kind)?;
            let report = json!({"version":env!("CARGO_PKG_VERSION"),"failures":["swap: no room"]});
            host.save(TUNING_STATUS, &serde_json::to_vec(&report)?)?;
            for (file, why) in [
                (None, "missing"),
                (Some(""), "empty"),
                (Some("broken"), "invalid certificate"),
                (Some("bad date"), "date"),
            ] {
                host.install(if kind.is_default() { PG } else { MYSQL }, file)?;
                let errors = tuning_errors(&host);
                assert_eq!(errors.len(), 2, "{errors:?}");
                assert_eq!(errors[0], "swap: no room");
                assert!(errors[1].contains(kind.name()) && errors[1].contains(why), "{errors:?}");
            }
        }
        Ok(())
    }

    #[test]
    fn a_large_or_unreadable_file_leaves_the_other_program_visible() -> Result<()> {
        let host = server(DatabaseKind::Postgresql)?;
        let sites = [
            access(DatabaseKind::Postgresql, "shop"),
            access(DatabaseKind::Mysql, "blog"),
        ];
        host.save(GRANTS, &serde_json::to_vec(&sites)?)?;
        host.install(MYSQL, Some(SOON))?;
        let large = "x".repeat(100_000);
        for (file, why) in [(large.as_str(), "too large"), ("\u{fffd}", "invalid certificate")] {
            host.install(PG, Some(file))?;
            let errors = tuning_errors(&host);
            assert_eq!(errors.len(), 2, "{errors:?}");
            assert!(
                errors[0].contains("PostgreSQL") && errors[0].contains(why),
                "{errors:?}"
            );
            assert!(errors[1].contains("MySQL") && errors[1].contains(END));
        }
        Ok(())
    }

    #[test]
    fn a_new_certificate_counts_until_the_program_shows_it() -> Result<()> {
        // Not only `configure` renews: a new site does too, and its reload can fail.
        let host = server(DatabaseKind::Postgresql)?;
        host.install(PG, Some("pg-server.pem"))?;
        for (old, words) in [
            (format!("notAfter={SOON}\n"), END),
            (String::new(), "may not use its new certificate yet"),
        ] {
            host.install("/var/lib/sokmo/pg-server.old", Some(&old))?;
            let errors = tuning_errors(&host);
            assert_eq!(errors.len(), 1, "{errors:?}");
            assert!(errors[0].contains(words), "{errors:?}");
        }
        configure_server(&host, ProvisionRole::Database, Ok((vec![], None)));
        assert!(tuning_errors(&host).is_empty());
        Ok(())
    }

    #[test]
    fn a_lost_copy_counts_although_the_certificate_is_good() -> Result<()> {
        for kind in [DatabaseKind::Mysql, DatabaseKind::Mariadb] {
            for (_, path) in mysql_config::tls_files() {
                let host = server(kind)?;
                host.install(MYSQL, Some("Dec 29 08:00:00 2028 GMT"))?;
                assert!(tuning_errors(&host).is_empty());
                host.files.borrow_mut().remove(&path);
                let errors = tuning_errors(&host);
                assert_eq!(errors.len(), 1, "{errors:?}");
                assert!(errors[0].contains(kind.name()) && errors[0].contains("lost its copy"));
            }
        }
        Ok(())
    }

    #[test]
    fn a_failed_script_is_not_shown() {
        let error = anyhow::anyhow!("dash -ec cd \"$1\"\nfile=$3 failed").context("Could not write pg-server.pem");
        assert_eq!(reason(&error), "Could not write pg-server.pem");
        assert_eq!(reason(&anyhow::anyhow!("Could not save\nthis")), "Could not save this");
    }

    #[test]
    fn only_an_active_public_grant_needs_a_certificate() -> Result<()> {
        for kind in DatabaseKind::ALL {
            let host = server(kind)?;
            let public = access(kind, "shop");
            host.listen.set("localhost,10.8.2.8,203.0.113.9");
            let mut private = public.clone();
            private["public"] = false.into();
            private["address"] = "10.8.2.8".into();
            private["source"] = "10.8.1.4".into();
            let mut closed = public.clone();
            for state in ["Pending", "Revoking", "Revoked"] {
                closed["access"] = state.into();
                host.save(GRANTS, &serde_json::to_vec(&[&private, &closed])?)?;
                assert!(tuning_errors(&host).is_empty());
            }
            host.install(GRANTS, None)?;
            assert!(tuning_errors(&host).is_empty());
            host.save(GRANTS, &serde_json::to_vec(&[public])?)?;
            host.install("/var/lib/sokmo/role.json", Some("\"app\""))?;
            assert!(tuning_errors(&host).is_empty());
            host.install("/var/lib/sokmo/role.json", Some("\"database\""))?;
            assert_eq!(tuning_errors(&host).len(), 1);
        }
        Ok(())
    }

    #[test]
    fn two_failed_reloads_keep_the_original_date_and_the_other_failure() -> Result<()> {
        let host = server(DatabaseKind::Postgresql)?;
        host.install(PG, Some(SOON))?;
        host.reject.set("no authority key");
        configure_server(&host, ProvisionRole::Database, Ok((vec![], None)));
        assert_eq!(
            tuning_errors(&host),
            [
                "PostgreSQL TLS: Could not issue the database certificate: Could not open file from pg-ca.key",
                "The certificate of PostgreSQL expires on 28 Jan 2027, 08:00 UTC. Sokmo tries to renew it every hour.",
            ]
        );
        host.reject.set("pg-check");
        for _ in 0..2 {
            configure_server(&host, ProvisionRole::Database, Err(anyhow::anyhow!("another failure")));
            let errors = tuning_errors(&host).join("\n");
            assert!(errors.contains("another failure") && errors.contains("verification failed"));
            assert!(errors.contains(&format!("may still use its old certificate, which ends on {END}")));
            assert!(!errors.contains("openssl s_client"));
        }
        host.reject.set("");
        configure_server(&host, ProvisionRole::Database, Ok((vec![], None)));
        assert!(tuning_errors(&host).is_empty());
        Ok(())
    }
}

fn grant(name: &str) -> serde_json::Value {
    serde_json::json!({"operation":"grant","site":{"name":name,"owner":format!("owner-{name}")},
        "source":"10.8.1.4","address":"10.8.2.8","public":false,"password":"a".repeat(32)})
}

fn remote(host: &Machine, body: serde_json::Value) -> Result<()> {
    crate::remote_db::execute(host, &serde_json::to_vec(&body)?)
}

fn failed_grant(step: &'static str, left: bool) {
    let host = Machine::default();
    host.reject.set(step);
    let body = grant("shop");
    let password = body["password"].as_str().unwrap();
    let error = remote(&host, body.clone()).unwrap_err();
    let answer = format!("{error:?}");
    assert!(!answer.contains(password));
    assert_eq!(answer.contains(sokmo_engine::agent::DATABASE_LEFT), left, "{step}");
    assert!(!host.calls.borrow().iter().any(|call| call.contains("DROP DATABASE")));
}

#[test]
fn failed_grant_before_postgres_creates_the_database() {
    for step in ["CREATE ROLE", "COMMENT ON ROLE", "CREATE DATABASE %I OWNER"] {
        failed_grant(step, false);
    }
}

#[test]
fn failed_grant_checking_the_certificate_before_creation() {
    let host = Machine::default();
    host.listen.set("localhost,10.8.2.8");
    host.reject.set("pg-check");
    let mut body = grant("shop");
    body["public"] = true.into();
    let error = remote(&host, body).unwrap_err();
    assert!(error.to_string().contains("TLS verification failed"));
    assert!(!format!("{error:?}").contains(sokmo_engine::agent::DATABASE_LEFT));
    assert!(!host.calls.borrow().iter().any(|call| call.contains("CREATE DATABASE")));
}

#[test]
fn failed_grant_when_postgres_stops_during_creation() {
    failed_grant("CREATE DATABASE", true);
}

#[test]
fn failed_grant_when_postgres_can_still_be_creating_the_database() {
    let host = Machine::default();
    host.connection.set(Some(std::io::ErrorKind::ConnectionAborted));
    let error = remote(&host, grant("shop")).unwrap_err();
    assert_eq!(error.to_string(), sokmo_engine::agent::DATABASE_LEFT);
}

#[test]
fn failed_grant_on_a_retry_while_postgres_is_stopped() {
    let host = Machine::default();
    host.reject.set("ufw allow");
    assert!(remote(&host, grant("shop")).is_err());
    host.reject.set("");
    host.connection.set(Some(std::io::ErrorKind::NotConnected));
    let error = remote(&host, grant("shop")).unwrap_err();
    assert!(!format!("{error:?}").contains(sokmo_engine::agent::DATABASE_LEFT));
}

#[test]
fn failed_grant_sending_the_postgres_certificate() {
    let host = Machine::default();
    host.listen.set("localhost,10.8.2.8");
    host.reject.set("send certificate");
    let mut body = grant("shop");
    body["public"] = true.into();
    let error = remote(&host, body).unwrap_err();
    assert_eq!(error.to_string(), sokmo_engine::agent::DATABASE_LEFT);
    assert!(!host.calls.borrow().iter().any(|call| call.contains("delete allow")));
}

#[test]
fn failed_grant_revoking_public_access() {
    failed_grant("REVOKE ALL ON DATABASE", true);
}

#[test]
fn failed_grant_giving_the_owner_access() {
    failed_grant("GRANT ALL ON DATABASE", true);
}

#[test]
fn failed_grant_setting_the_postgres_password() {
    failed_grant("WITH LOGIN PASSWORD", true);
}

#[test]
fn failed_grant_updating_sign_in_rules() {
    for step in [
        "pg_lsclusters",
        "read pg_hba.conf",
        "write pg_hba.conf",
        "main reload",
        "ufw allow",
    ] {
        failed_grant(step, true);
    }
    let host = Machine::default();
    host.bad_hba.set(Some("shop"));
    let error = remote(&host, grant("shop")).unwrap_err();
    assert_eq!(error.to_string(), sokmo_engine::agent::DATABASE_LEFT);
}

#[test]
fn failed_grant_for_a_foreign_postgres_role_even_on_retry() {
    let host = Machine::default();
    host.reject.set("ufw allow");
    assert!(remote(&host, grant("shop")).is_err());
    host.reject.set("");
    host.foreign_role.set(true);
    let error = remote(&host, grant("shop")).unwrap_err();
    assert_eq!(
        error.to_string(),
        "A PostgreSQL role already exists for another site. It is named shop."
    );
    assert!(!format!("{error:?}").contains(sokmo_engine::agent::DATABASE_LEFT));
}

#[test]
fn failed_grant_for_a_foreign_postgres_role_on_a_live_site() {
    let host = Machine::default();
    remote(&host, grant("shop")).unwrap();
    host.foreign_role.set(true);
    let error = remote(&host, grant("shop")).unwrap_err();
    assert!(format!("{error:?}").contains("already exists for another site"));
    assert!(!format!("{error:?}").contains(sokmo_engine::agent::DATABASE_LEFT));
}

#[test]
fn active_database_grants_cannot_be_reassigned_or_revoked_by_another_owner() -> Result<()> {
    use serde_json::json;
    let host = Machine::default();
    let original = grant("shop");
    remote(&host, original.clone())?;
    let files = host.files.borrow().clone();
    host.calls.borrow_mut().clear();

    let mut foreign = original.clone();
    foreign["site"]["owner"] = json!("owner-blog");
    let mut moved = original.clone();
    moved["address"] = json!("10.8.2.9");
    let mut changed = original.clone();
    changed["source"] = json!("10.8.1.5");
    for conflict in [foreign.clone(), moved, changed] {
        let error = remote(&host, conflict).unwrap_err();
        assert!(error.to_string().contains("Revoke the previous database grant first"));
    }
    for drop_database in [false, true] {
        remote(
            &host,
            json!({"operation":"revoke","site":foreign["site"],"drop_database":drop_database,"copies":[]}),
        )?;
    }
    assert_eq!(*host.files.borrow(), files);
    assert!(host.calls.borrow().is_empty());
    remote(
        &host,
        json!({"operation":"status","site":original["site"],"queue":false}),
    )?;
    Ok(())
}

/// A setup that was cut off opened the way under a name that the app server cannot use.
#[test]
fn a_site_gets_another_name_once_its_first_database_is_closed() -> Result<()> {
    use serde_json::json;
    let host = Machine::default();
    let first = grant("orders");
    remote(&host, first.clone())?;
    let mut second = grant("orders_2");
    second["site"]["owner"] = first["site"]["owner"].clone();
    let refused = remote(&host, second.clone()).unwrap_err();
    assert!(refused.to_string().contains("Revoke the previous database grant first"));

    remote(
        &host,
        json!({"operation":"revoke","site":first["site"],"drop_database":false}),
    )?;
    remote(&host, second)?;
    // The first one is still there, and nobody else gets it.
    let mut foreign = first.clone();
    foreign["site"]["owner"] = json!("owner-blog");
    assert!(remote(&host, foreign).is_err());
    assert!(remote(&host, first).is_err());
    Ok(())
}

#[test]
fn remote_grants_share_a_firewall_rule_and_revoke_only_the_owned_database() -> Result<()> {
    use serde_json::json;
    let host = Machine::default();
    let first = grant("shop");
    let second = grant("blog");
    for op in [&first, &first, &second] {
        remote(&host, op.clone())?;
    }
    crate::remote_db::configure(&host)?;
    assert!(
        !host
            .calls
            .borrow()
            .iter()
            .any(|s| s.contains("pg-tls") || s.contains("pg-check"))
    );
    let hba = host.config(HBA)?.unwrap();
    assert_eq!(
        hba.matches("host \"shop\" \"shop\" 10.8.1.4/32 scram-sha-256").count(),
        1
    );
    assert!(hba.contains("local all all peer"));
    assert!(
        host.calls
            .borrow()
            .iter()
            .any(|s| s == "/usr/sbin/ufw allow from 10.8.1.4 to any port 5432 proto tcp comment PostgreSQL (Sokmo)")
    );
    assert!(
        !host
            .config("/var/lib/sokmo/databases.json")?
            .unwrap()
            .contains(&"a".repeat(32))
    );
    assert!(
        !host
            .calls
            .borrow()
            .iter()
            .any(|s| s.starts_with('/') && s.contains(&"a".repeat(32)))
    );
    for _ in 0..2 {
        remote(&host, json!({"operation":"sizes"}))?;
    }
    assert!(
        host.calls
            .borrow()
            .iter()
            .any(|s| s.contains("datname IN ('shop','blog')"))
    );
    // PostgreSQL that takes a connection and then says nothing does not hold the panel up.
    let limit = |operation: serde_json::Value| -> Result<u64> {
        host.calls.borrow_mut().clear();
        remote(&host, operation)?;
        let calls = host.calls.borrow();
        let call = calls.iter().find(|call| call.contains("/usr/bin/psql")).unwrap();
        let limit = call
            .strip_prefix("/usr/bin/timeout --kill-after=2 ")
            .context("no limit")?;
        Ok(limit.split(' ').next().unwrap().parse()?)
    };
    assert_eq!(limit(json!({"operation":"sizes"}))?, 15);
    assert_eq!(
        limit(json!({"operation":"status","site":first["site"],"queue":false}))?,
        14
    );
    assert!(remote(&host, json!({"operation":"sizes","sql":"select 1"})).is_err());
    for queue in [false, true] {
        remote(&host, json!({"operation":"status","site":first["site"],"queue":queue}))?;
    }
    assert!(
        host.calls
            .borrow()
            .iter()
            .any(|s| s.contains(" dbname=shop user=sokmo_reader_") && s.contains("pg_database_size"))
    );
    assert!(host.calls.borrow().iter().any(|s| s.contains("public.failed_jobs")));
    let failures = |ask| json!({"operation":"failures","site":first["site"],"ask":ask});
    let each = failures(json!({"each":{"oldest":3,"newest":9}}));
    assert_eq!(limit(each.clone())?, 14);
    assert!(
        host.calls
            .borrow()
            .iter()
            .any(|s| s.contains(" dbname=shop user=sokmo_reader_") && s.contains("id BETWEEN 3 AND 9"))
    );
    // The next site can have its name by then.
    let state = host.config("/var/lib/sokmo/databases.json")?.unwrap();
    host.leaves.set(true);
    let late = remote(&host, each.clone()).map_err(|error| error.to_string());
    assert_eq!(late, Err("Unknown database".into()));
    host.leaves.set(false);
    host.save("/var/lib/sokmo/databases.json", state.as_bytes())?;
    let revoke = json!({"operation":"revoke","site":first["site"],"drop_database":false});
    remote(&host, revoke.clone())?;
    remote(&host, revoke)?;
    assert!(!host.config(HBA)?.unwrap().contains("shop"));
    assert!(host.config(HBA)?.unwrap().contains("blog"));
    assert!(
        !host
            .calls
            .borrow()
            .iter()
            .any(|s| s.contains("delete allow") || s.contains("DROP DATABASE"))
    );
    assert!(remote(&host, json!({"operation":"status","site":first["site"],"queue":false})).is_err());
    assert!(remote(&host, each).is_err());
    let drop = json!({"operation":"revoke","site":second["site"],"drop_database":true,"copies":[]});
    for _ in 0..2 {
        remote(&host, drop.clone())?;
    }
    assert_eq!(host.config(HBA)?.unwrap(), "local all all peer\n");
    let calls = host.calls.borrow();
    assert_eq!(
        calls
            .iter()
            .filter(|s| s.contains("delete allow from 10.8.1.4"))
            .count(),
        1
    );
    assert_eq!(
        calls
            .iter()
            .filter(|s| s.contains("DROP DATABASE IF EXISTS \"blog\"")
                && s.contains("DROP ROLE IF EXISTS \"blog\"")
                && s.contains("sokmo:owner-blog"))
            .count(),
        1
    );
    Ok(())
}

#[test]
fn logins_for_people_come_in_the_way_of_the_app_and_go_from_every_copy() -> Result<()> {
    use serde_json::json;
    let host = Machine::default();
    let site = grant("shop")["site"].clone();
    let secret = "OnlyAnExample0123456789abcdefgh";
    let add = |name: &str| json!({"operation":"add_login","site":site,"login":{"name":name,"access":"read","password":secret}});
    let remove = |name: &str| json!({"operation":"remove_login","site":site,"login":{"name":name}});
    assert!(remote(&host, add("shop_report")).is_err(), "no such database yet");
    remote(&host, grant("shop"))?;
    remote(&host, grant("blog"))?;
    for bad in ["shop", "blog_report", "shop_2", "postgres", "shop_a\",\"all"] {
        host.calls.borrow_mut().clear();
        assert!(remote(&host, add(bad)).is_err(), "{bad}");
        assert!(remote(&host, remove(bad)).is_err(), "{bad}");
        assert!(host.calls.borrow().is_empty(), "{bad}");
    }
    remote(&host, add("shop_report"))?;
    remote(&host, add("shop_alex"))?;
    let rules = || host.config(HBA).unwrap().unwrap();
    assert!(rules().contains("host \"shop\" \"shop\",\"shop_report\",\"shop_alex\" 10.8.1.4/32 scram-sha-256\n"));
    assert!(rules().contains("host \"blog\" \"blog\" 10.8.1.4/32"));
    // The same grant again keeps them.
    remote(&host, grant("shop"))?;
    assert!(rules().contains("shop_alex"));
    // So does one that fails halfway, and it closes nothing.
    host.reject.set("/usr/sbin/ufw allow");
    assert!(remote(&host, grant("shop")).is_err());
    assert!(rules().contains("shop_alex"));
    host.reject.set("");
    remote(&host, grant("shop"))?;
    assert!(rules().contains("\"shop\",\"shop_report\",\"shop_alex\" 10.8.1.4/32"));
    let state = || host.config("/var/lib/sokmo/databases.json").unwrap().unwrap();
    assert!(!state().contains(secret));
    {
        let calls = host.calls.borrow();
        assert!(!calls.iter().any(|s| s.starts_with('/') && s.contains(secret)));
        let sql = calls.iter().find(|s| s.contains(secret)).unwrap();
        let quiet = sql.find("SET log_min_error_statement = 'panic';").unwrap();
        assert!(quiet < sql.find(secret).unwrap());
    }

    host.calls.borrow_mut().clear();
    remote(&host, remove("shop_report"))?;
    assert!(!rules().contains("shop_report") && rules().contains("shop_alex"));
    let into: Vec<_> = host
        .calls
        .borrow()
        .iter()
        .filter_map(|s| s.split_once(" -d dbname="))
        .map(|(_, rest)| rest.split(' ').next().unwrap().to_owned())
        .collect();
    assert_eq!(
        into[..4],
        ["postgres", "shop", "shop_before_20261223_040506", "postgres"]
    );
    remote(&host, remove("shop_report"))?;

    // PostgreSQL does not take the new rule: the login goes again, and the others stay.
    host.bad_hba.set(Some("shop_jo"));
    host.calls.borrow_mut().clear();
    assert!(remote(&host, add("shop_jo")).is_err());
    assert!(!rules().contains("shop_jo") && rules().contains("shop_alex") && !state().contains("shop_jo"));
    assert!(
        host.calls
            .borrow()
            .iter()
            .any(|s| s.contains("DROP ROLE") && s.contains("shop_jo"))
    );
    host.bad_hba.set(None);

    host.calls.borrow_mut().clear();
    remote(&host, json!({"operation":"revoke","site":site,"drop_database":false}))?;
    assert!(!rules().contains("shop") && !state().contains("shop_alex"));
    assert!(host.calls.borrow().iter().any(|s| s.contains("DROP ROLE %I")));
    assert!(remote(&host, add("shop_report")).is_err());
    Ok(())
}

#[test]
fn public_access_waits_for_a_listener_and_requires_tls() -> Result<()> {
    let host = Machine::default();
    let mut body = grant("shop");
    body["address"] = "2001:db8::9".into();
    body["source"] = "2001:db8::3".into();
    body["public"] = true.into();
    for bad in [
        "0.0.0.0",
        "255.255.255.255",
        "224.0.0.1",
        "::1",
        "::",
        "::ffff:10.1.1.1",
        "ff02::1",
        "fe80::1",
        "2001:db8::9,DNS:other",
    ] {
        let mut invalid = body.clone();
        invalid["address"] = bad.into();
        if !bad.contains(':') {
            invalid["source"] = "192.0.2.5".into();
        }
        assert!(remote(&host, invalid).is_err());
    }
    assert!(host.calls.borrow().is_empty());
    host.listen.set("localhost,10.8.2.8");
    assert!(
        remote(&host, body.clone())
            .unwrap_err()
            .to_string()
            .contains("Restart PostgreSQL")
    );
    assert!(!host.calls.borrow().iter().any(|s| s.contains("ufw allow")));
    host.listen.set("localhost,10.8.2.8,2001:db8::9");
    host.reject.set("pg-check");
    assert!(remote(&host, body.clone()).is_err());
    assert!(!host.calls.borrow().iter().any(|s| s.contains("ufw allow")));
    host.reject.set("");
    remote(&host, body.clone())?;
    assert!(
        host.calls
            .borrow()
            .iter()
            .any(|s| s.ends_with("pg-tls /var/lib/sokmo pg-server 2001:db8::9 10.8.2.8"))
    );
    // PostgreSQL saves each `ALTER SYSTEM` by itself, and does not start with half of them.
    let settings = host.config(TLS)?.unwrap();
    for line in [
        "ssl = on\n",
        "ssl_cert_file = '/etc/postgresql/18/main/pg-server.pem'\n",
        "ssl_key_file = '/etc/postgresql/18/main/pg-server.key'\n",
    ] {
        assert!(settings.contains(line), "{settings}");
    }
    let saves = |host: &Machine| -> Vec<String> {
        let of_tls =
            |call: &String| call.contains("ALTER SYSTEM") && call.contains("ssl") || call.ends_with("tls.conf");
        let calls = host.calls.take().into_iter();
        calls.filter(|call| of_tls(call) && !call.contains("runuser")).collect()
    };
    // The certificate of now first, then Sokmo's.
    assert_eq!(saves(&host), [format!("write {TLS}"), format!("write {TLS}")]);
    crate::remote_db::configure(&host)?;
    assert!(saves(&host).is_empty());
    // The certificate of now goes into the file before anything takes its place.
    host.other_tls.set(true);
    host.install(TLS, None)?;
    host.calls.take();
    crate::remote_db::configure(&host)?;
    assert_eq!(
        saves(&host),
        [
            &format!("write {TLS}"),
            "ALTER SYSTEM RESET ssl_cert_file;\nALTER SYSTEM RESET ssl_key_file;\nALTER SYSTEM RESET ssl;",
            &format!("write {TLS}"),
        ]
    );
    host.other_tls.set(false);
    let check = serde_json::json!({"operation":"certificate","site":body["site"]});
    remote(&host, check.clone())?;
    let before = host.calls.borrow().len();
    crate::remote_db::configure(&host)?;
    assert!(host.calls.borrow()[before..].iter().any(|s| s.contains("pg-tls")));
    assert!(
        host.config(HBA)?
            .unwrap()
            .contains("hostssl \"shop\" \"shop\" 2001:db8::3/128 scram-sha-256")
    );
    remote(
        &host,
        serde_json::json!({"operation":"revoke","site":body["site"],"drop_database":false}),
    )?;
    assert!(remote(&host, check).is_err());
    assert!(
        host.calls
            .borrow()
            .iter()
            .any(|s| s.contains("SET listen_addresses = 'localhost,10.8.2.8'"))
    );
    assert!(!host.calls.borrow().iter().any(|s| s.contains("main restart")));
    Ok(())
}

mod listeners;

#[test]
fn postgresql_of_other_servers_waits_for_the_network() {
    let unit = |role| {
        let host = Machine::default();
        configure_server(&host, role, Ok((Vec::new(), None)));
        assert!(tuning_errors(&host).iter().all(|error| !error.contains("network")));
        host.config("/etc/systemd/system/postgresql@.service.d/50-sokmo.conf")
            .unwrap()
    };
    assert!(unit(ProvisionRole::AppDatabase).is_none());
    let unit = unit(ProvisionRole::Database).unwrap();
    assert!(unit.contains("[Unit]\nWants=network-online.target\nAfter=network-online.target\n"));
}

#[test]
fn postgresql_is_not_restarted_with_the_key_of_another_certificate() -> Result<()> {
    let host = Machine::default();
    host.preload.set("pg_stat_statements");
    host.pending.set(true);
    host.mixed_tls.set(true);
    let error = restart(&host).unwrap_err().to_string();
    assert!(error.contains("do not belong together"), "{error}");
    assert!(!host.calls.take().iter().any(|call| call.contains("main restart")));
    host.mixed_tls.set(false);
    host.locked_key.set(true);
    let error = restart(&host).unwrap_err().to_string();
    assert!(error.contains("has a password"), "{error}");
    assert!(!host.calls.take().iter().any(|call| call.contains("main restart")));
    host.locked_key.set(false);
    restart(&host)
}

#[test]
fn the_next_start_of_postgresql_has_the_address_after_a_removal_that_was_cut_off() -> Result<()> {
    let host = Machine::default();
    let address = "2001:db8::9";
    let public = |name: &str| {
        let mut body = grant(name);
        body["address"] = address.into();
        body["source"] = "2001:db8::3".into();
        body["public"] = true.into();
        body
    };
    let revoke = serde_json::json!({"operation":"revoke","site":public("shop")["site"],"drop_database":false});
    host.listen.set("localhost");
    assert!(remote(&host, public("shop")).is_err(), "it restarts first");
    host.listen.set("localhost,2001:db8::9");
    remote(&host, public("shop"))?;
    let files = host.files.borrow().clone();
    let next = || host.next_listen.borrow().clone().unwrap();
    assert_eq!(next(), "localhost,2001:db8::9");

    for steps in 0.. {
        let begin = || {
            host.files.replace(files.clone());
            host.next_listen.replace(Some("localhost,2001:db8::9".into()));
            host.steps.set(Some(steps));
            let done = remote(&host, revoke.clone());
            host.steps.set(None);
            done
        };
        let done = begin().is_ok();
        remote(&host, public("blog")).with_context(|| format!("cut off after {steps}"))?;
        assert!(next().contains(address), "cut off after {steps}");
        // All is right now.
        host.calls.take();
        crate::remote_db::configure(&host)?;
        let calls = host.calls.take();
        let changed = |call: &&String| call.contains("ALTER SYSTEM") || call.starts_with("/usr/bin/pg_ctlcluster");
        assert_eq!(calls.iter().find(changed), None);

        let _ = begin();
        remote(&host, revoke.clone())?;
        assert_eq!(next(), "localhost", "cut off after {steps}");
        if done {
            break;
        }
    }

    // The way back can be cut off too. Another address waits for the restart meanwhile.
    host.next_listen.replace(Some("localhost,10.8.2.8".into()));
    assert!(remote(&host, public("blog")).is_ok());
    assert_eq!(next(), "localhost,10.8.2.8,2001:db8::9");
    host.next_listen.replace(Some("localhost,10.8.2.8".into()));
    remote(&host, public("blog"))?;
    assert_eq!(next(), "localhost,10.8.2.8,2001:db8::9");
    Ok(())
}

/// Somebody took the whole setting out of the files, and PostgreSQL still runs with it.
#[test]
fn a_public_address_keeps_the_private_one_that_sites_use() -> Result<()> {
    let host = Machine::default();
    host.listen.set("localhost,10.8.2.8");
    remote(&host, grant("shop"))?;
    host.next_listen.replace(Some("localhost".into()));
    let mut public = grant("blog");
    public["address"] = "203.0.113.9".into();
    public["source"] = "203.0.113.3".into();
    public["public"] = true.into();
    let error = remote(&host, public.clone()).unwrap_err().to_string();
    assert!(error.starts_with("Restart PostgreSQL"), "{error}");
    let next = || host.next_listen.borrow().clone().unwrap();
    assert_eq!(next(), "localhost,10.8.2.8,203.0.113.9");

    host.listen.set("localhost,10.8.2.8,203.0.113.9");
    remote(&host, public.clone())?;
    let revoke = |site: &serde_json::Value| serde_json::json!({"operation":"revoke","site":site,"drop_database":false});
    remote(&host, revoke(&public["site"]))?;
    assert_eq!(next(), "localhost,10.8.2.8");
    // Nobody uses the private address any more.
    remote(&host, revoke(&grant("shop")["site"]))?;
    host.next_listen.replace(Some("localhost".into()));
    remote(&host, public)?;
    assert_eq!(next(), "localhost,203.0.113.9");
    Ok(())
}

/// Somebody took only the private address out of the files.
#[test]
fn a_public_address_that_is_there_brings_back_the_private_one() -> Result<()> {
    let host = Machine::default();
    host.listen.set("localhost,10.8.2.8,203.0.113.9");
    remote(&host, grant("shop"))?;
    let mut public = grant("blog");
    public["address"] = "203.0.113.9".into();
    public["source"] = "203.0.113.3".into();
    public["public"] = true.into();
    host.next_listen.replace(Some("localhost".into()));
    remote(&host, public.clone())?;
    let next = || host.next_listen.borrow().clone().unwrap();
    let (whole, lost) = ("localhost,203.0.113.9,10.8.2.8", "localhost,203.0.113.9");

    host.next_listen.replace(Some(lost.into()));
    host.calls.take();
    crate::remote_db::configure(&host)?;
    assert_eq!(next(), host.listen.get(), "the text that runs needs no restart");
    let changes = || {
        let calls = host.calls.take();
        let change = |call: &&String| call.contains("ALTER SYSTEM") || call.ends_with("main reload");
        calls.iter().filter(change).count()
    };
    assert_eq!(changes(), 2);
    crate::remote_db::configure(&host)?;
    assert_eq!(changes(), 0);

    host.next_listen.replace(Some(lost.into()));
    remote(&host, public.clone())?;
    assert_eq!(next(), whole);

    host.next_listen.replace(Some(lost.into()));
    remote(
        &host,
        serde_json::json!({"operation":"revoke","site":public["site"],"drop_database":false}),
    )?;
    assert_eq!(next(), "localhost,10.8.2.8");
    Ok(())
}

/// The setting is saved, and PostgreSQL has not read it. It only restarts for one that it knows of.
#[test]
fn a_listener_that_was_cut_off_can_be_restarted_into() -> Result<()> {
    let mut public = grant("shop");
    public["address"] = "203.0.113.9".into();
    public["source"] = "203.0.113.3".into();
    public["public"] = true.into();
    let asks = |result: Result<()>| result.is_err_and(|error| error.to_string().starts_with("Restart PostgreSQL"));
    for steps in 0.. {
        let host = Machine::default();
        host.listen.set("localhost");
        host.steps.set(Some(steps));
        let done = asks(remote(&host, public.clone()));
        host.steps.set(None);
        assert!(asks(remote(&host, public.clone())), "cut off after {steps}");
        assert!(pending(&host)?, "cut off after {steps}: the restart is refused");
        if done {
            break;
        }
    }
    Ok(())
}

#[test]
fn a_password_change_that_fails_leaves_a_live_site_its_database() -> Result<()> {
    let host = Machine::default();
    let state = || host.config("/var/lib/sokmo/databases.json").unwrap().unwrap();
    let rules = || host.config(HBA).unwrap().unwrap();
    remote(&host, grant("shop"))?;
    let (rule, access) = (rules(), state());
    host.calls.take();
    // Somebody left a mistake in the file, or the firewall refuses.
    for broken in ["pg_hba.conf", "ufw"] {
        match broken {
            "ufw" => host.reject.set("proto tcp comment"),
            _ => host.bad_hba.set(Some("shop")),
        }
        let new = "b".repeat(32);
        let mut change = grant("shop");
        change["password"] = new.clone().into();
        assert!(remote(&host, change).is_err(), "{broken}");
        assert_eq!((rules(), state()), (rule.clone(), access.clone()), "{broken}");
        let calls = host.calls.take();
        assert!(!calls.iter().any(|call| call.contains("--force delete")));
        assert!(
            !calls.iter().any(|call| call.contains(&new)),
            "{broken}: the app has the old one"
        );
        host.reject.set("");
        host.bad_hba.set(None);
    }
    remote(&host, grant("shop"))?;

    // A new site is closed again, and one that could not be closed is no dead end.
    let mut blog = grant("blog");
    blog["source"] = "10.8.1.5".into();
    host.reject.set("proto tcp comment");
    assert!(remote(&host, blog.clone()).is_err());
    assert!(state().contains("Revoking"));
    assert!(!rules().contains("blog"));
    assert!(remote(&host, blog.clone()).is_err(), "the closing fails still");
    host.reject.set("");
    remote(&host, blog)?;
    assert!(rules().contains("\"blog\" \"blog\"") && !state().contains("Revoking"));
    Ok(())
}

#[test]
fn a_private_address_that_came_after_postgresql_is_added_to_it() -> Result<()> {
    let host = Machine::default();
    let open = serde_json::json!({"operation":"open","kind":"postgresql","source":"10.8.1.4",
        "address":"10.8.2.8","public":false});
    let called = |text: &str| host.calls.borrow().iter().filter(|call| call.contains(text)).count();
    host.listen.set("localhost");
    let error = remote(&host, open.clone()).unwrap_err().to_string();
    assert!(error.starts_with("Restart PostgreSQL"), "{error}");
    assert_eq!(called("SET listen_addresses = 'localhost,10.8.2.8'"), 1);
    assert_eq!(called("ufw allow"), 0);
    // PostgreSQL was restarted.
    host.listen.set("localhost,10.8.2.8");
    remote(&host, open)?;
    assert_eq!(called("ufw allow from 10.8.1.4 to any port 5432"), 1);
    Ok(())
}

#[test]
fn remote_operations_reject_untrusted_input_and_failed_grants_are_closed() -> Result<()> {
    let host = Machine::default();
    for (field, bad) in [
        ("source", "10.8.0.1/16"),
        ("source", "10.8.2.1;id"),
        ("address", "127.0.0.1"),
        ("address", "203.0.113.1"),
        ("password", "short"),
        ("extra", "unknown"),
    ] {
        let mut request = grant("shop");
        request[field] = bad.into();
        assert!(remote(&host, request).is_err());
    }
    for bad in ["postgres", "site_-1", "pg_monitor", "a\nb", "shop\"", "all"] {
        assert!(remote(&host, grant(bad)).is_err());
    }
    for op in ["status", "revoke"] {
        let mut body = serde_json::json!({"operation":op,"site":{"name":"shop","owner":"bad'"}});
        body[if op == "status" { "queue" } else { "drop_database" }] = false.into();
        assert!(remote(&host, body).is_err());
    }
    assert!(host.calls.borrow().is_empty());
    host.foreign_role.set(true);
    assert!(remote(&host, grant("shop")).is_err());
    assert!(!host.exists("/var/lib/sokmo/databases.json")?);
    host.foreign_role.set(false);
    host.reject.set("/usr/sbin/ufw allow");
    // The panel has to know that the database stays.
    let error = remote(&host, grant("shop")).unwrap_err();
    assert!(
        format!("{error:?}").contains(sokmo_engine::agent::DATABASE_LEFT),
        "{error:?}"
    );
    assert!(!host.config(HBA)?.unwrap().contains("shop"));
    assert!(host.calls.borrow().iter().any(|s| s.contains("delete allow")));
    host.reject.set("");
    remote(&host, grant("shop"))?;
    Ok(())
}

/// The panel remembers a database only when the server says that it is there.
#[test]
fn a_full_disk_after_the_database_was_made_says_that_it_stays() -> Result<()> {
    let mut said = Vec::new();
    for room in 0.. {
        let host = Machine::default();
        host.room.set(Some(room));
        let Err(error) = remote(&host, grant("shop")) else {
            break;
        };
        said.push(format!("{error:?}").contains(sokmo_engine::agent::DATABASE_LEFT));
    }
    // The first write comes before the database.
    assert!(said.len() > 2 && !said[0], "{said:?}");
    assert!(said[1..].iter().all(|left| *left), "{said:?}");
    Ok(())
}

#[test]
fn a_site_goes_with_its_database_only_with_a_list_of_the_copies() -> Result<()> {
    assert_eq!(crate::goes_too(false, b"")?, None);
    assert!(crate::goes_too(false, br#"{"copies":[]}"#).is_err());
    assert_eq!(crate::goes_too(true, br#"{"copies":[]}"#)?, Some(Vec::new()));
    let silent = crate::goes_too(true, b"").unwrap_err();
    assert_eq!(silent.to_string(), sokmo_engine::copies::COPIES_NOT_SAID);
    for data in [
        "{}",
        "[]",
        r#"{"copies":null}"#,
        r#"{"copies":[],"all":true}"#,
        // A name alone says nothing.
        r#"{"copies":["shop_before_20261223_040506"]}"#,
        r#"{"copies":[{"name":"shop_before_20261223_040506"}]}"#,
    ] {
        assert!(crate::goes_too(true, data.as_bytes()).is_err(), "{data}");
    }
    Ok(())
}

const COPY: &str = "shop_before_20261223_040506";
const COPY_SAID: &str = r#"{"name" : "shop_before_20261223_040506", "job" : "019b4d3c-7a00-7c3e-9b1a-0123456789ab"}"#;

fn copy(name: &str) -> serde_json::Value {
    serde_json::json!({ "name": name, "job": "019b4d3c-7a00-7c3e-9b1a-0123456789ab" })
}

#[test]
fn a_site_goes_on_until_every_copy_is_confirmed() -> Result<()> {
    let host = Machine::default();
    let mut spec = crate::tests::spec(1);
    spec.user = Some("shop".into());
    spec.database = Some("shop".into());
    crate::apply(&host, spec, &[])?;
    let records = [registry::one(&host, 1)?.unwrap()];
    host.private_group.set(true);
    host.copies.set(COPY_SAID);
    let files = host.files.borrow().clone();
    host.calls.borrow_mut().clear();
    let refused = crate::remove_site(&host, &records, 1, crate::removal::When::Always, Some(&[]), None).unwrap_err();
    assert!(refused.to_string().ends_with(&format!(": {COPY}")), "{refused}");
    // It was only read: nothing is closed, stopped or marked as going.
    assert_eq!(*host.files.borrow(), files);
    let history = host.calls.borrow().join("\n");
    for change in ["NOLOGIN", "DROP", "disable", "pkill", "pg_terminate_backend"] {
        assert!(!history.contains(change), "{change}");
    }
    let agreed: Vec<_> = serde_json::from_value(serde_json::json!([copy(COPY)]))?;
    // It says only what is gone after that: one of the two is still there.
    assert_eq!(
        crate::remove_site(&host, &records, 1, crate::removal::When::Always, Some(&agreed), None)?,
        ["shop"]
    );
    assert!(!host.exists(&registry::path(1))?);
    let history = host.calls.borrow().join("\n");
    assert!(history.contains(&format!("unnest(ARRAY['{COPY}']::text[], ARRAY['sokmo:")));
    Ok(())
}

#[test]
fn a_database_server_keeps_the_access_until_every_copy_is_confirmed() -> Result<()> {
    use serde_json::json;
    let host = Machine::default();
    let site = grant("shop")["site"].clone();
    remote(&host, grant("shop"))?;
    host.copies.set(COPY_SAID);
    let files = host.files.borrow().clone();
    host.calls.borrow_mut().clear();
    let revoke = |drop_database: bool, copies| json!({"operation":"revoke","site":site,"drop_database":drop_database,"copies":copies});
    let refused = remote(&host, revoke(true, json!([]))).unwrap_err();
    assert!(refused.to_string().ends_with(&format!(": {COPY}")), "{refused}");
    // Without the list nobody said that there is no other copy.
    let silent = json!({"operation":"revoke","site":site,"drop_database":true});
    for request in [silent, revoke(true, json!(null))] {
        let refused = remote(&host, request).unwrap_err();
        assert_eq!(refused.to_string(), sokmo_engine::copies::COPIES_NOT_SAID);
    }
    assert!(remote(&host, revoke(true, json!([copy("shop'")]))).is_err());
    assert_eq!(*host.files.borrow(), files);
    assert!(!host.calls.borrow().join("\n").contains("NOLOGIN"));
    // One that keeps the data needs no answer about them.
    remote(&host, revoke(false, json!([])))?;
    remote(&host, grant("shop"))?;
    remote(&host, revoke(true, json!([copy(COPY)])))?;
    assert!(host.calls.borrow().join("\n").contains(&format!("ARRAY['{COPY}']")));
    Ok(())
}

#[test]
fn removal_drops_only_owned_data_and_resumes_after_userdel_without_the_account() -> Result<()> {
    let host = Machine::default();
    let mut spec = crate::tests::spec(1);
    spec.user = Some("shop".into());
    spec.database = Some("shop".into());
    let files = registry::render(&host, &spec.target()?)?;
    crate::apply(&host, spec, &[])?;
    let records = [registry::one(&host, 1)?.unwrap()];
    for path in [
        "/home/shop",
        "/home/shop/.ssh/known_hosts",
        "/home/shop/.ssh/id_ed25519",
        "/home/shop/app-1/current",
        "/home/shop/app-1/releases/old/app",
        "/home/shop/app-1/shared/storage/photo",
        "/home/shop/app-1/shared/.env",
        "/home/shop/app-1/shared/pg-ca.pem",
        "/var/lib/sokmo/account.shop",
        "/var/lib/sokmo/sites/shop.retired",
        "/var/lib/sokmo/sites/shop.pending",
        "/var/lib/sokmo/sites/1.keys-version",
        "/var/lib/sokmo/sites/1.grants",
        "/etc/ssh/sokmo/authorized_keys/shop",
        "/etc/ssh/sshd_config.d/89-sokmo-shop.conf",
    ] {
        host.install(path, Some("managed"))?;
    }
    host.install("/etc/cron.deny", Some("other\nshop\n"))?;
    host.install("/var/lib/sokmo/imports", Some("1:owner-1\n2:owner-2\n"))?;
    host.install(SUDOERS_PATH, Some(SUDOERS))?;
    host.install("/home/other/app", Some("unrelated"))?;
    host.private_group.set(true);
    host.calls.borrow_mut().clear();
    host.foreign_role.set(true);
    assert!(crate::unregister(&host, &records, 1, true).is_err());
    assert!(host.shop.get() && host.exists(&files.web.path)?);
    host.foreign_role.set(false);
    host.reject.set("groupdel");
    assert!(crate::unregister(&host, &records, 1, true).is_err());
    assert!(!host.shop.get() && host.private_group.get());
    assert!(host.exists(&registry::path(1))? && host.exists(&registry::removing(1))?);
    // It is closed and still there: the next try can ask to keep it.
    let history = host.calls.borrow().join("\n");
    assert!(history.contains("pg_terminate_backend") && !history.contains("DROP DATABASE IF EXISTS"));
    host.reject.set("");
    crate::unregister(&host, &records, 1, true)?;
    assert!(!host.private_group.get());
    for file in registry::all(&files) {
        assert!(!host.exists(&file.path)?, "{}", file.path);
    }
    for path in host.files.borrow().keys() {
        assert!(!path.contains("shop") && !path.starts_with(registry::DIR), "{path}");
    }
    assert_eq!(host.config(SUDOERS_PATH)?.as_deref(), Some(SUDOERS));
    assert!(host.exists("/home/other/app")?);
    assert_eq!(host.config("/etc/cron.deny")?.as_deref(), Some("other\n"));
    assert_eq!(host.config("/var/lib/sokmo/imports")?.as_deref(), Some("2:owner-2\n"));
    assert_eq!(host.config(IDENT)?.as_deref(), Some("sokmo postgres postgres\n"));
    assert!(!host.live_rules.borrow().contains("1236") && !host.live_rules.borrow().contains("8101"));
    assert_eq!(*host.live_rules.borrow(), host.config(guard::RULES)?.unwrap());
    let history = host.calls.borrow().join("\n");
    for action in [
        "disable --now app-1-web.service",
        "disable --now app-1-worker@1.service app-1-worker@2.service",
        "disable --now app-1-scheduler.timer",
        "stop app-1-scheduler.service",
        "daemon-reload",
        "caddy validate",
        "reload caddy",
        "reload ssh.service",
        "crontab -r -u shop",
        "terminate-user shop",
        "pkill -KILL -u 1236",
        "sokmo:owner-1",
        "r.rolname <> 'shop'",
        "pg_terminate_backend",
        "DROP DATABASE IF EXISTS \"shop\" WITH (FORCE)",
        "DROP ROLE IF EXISTS \"shop\"",
    ] {
        assert!(history.contains(action), "{action}");
    }
    // The logins of people hold the site's role, so they go first.
    let logins = history.find("SELECT format('DROP ROLE %I', r.rolname)").unwrap();
    assert!(logins < history.find("DROP ROLE IF EXISTS \"shop\"").unwrap());
    assert_eq!(history.matches("userdel shop").count(), 1);
    host.calls.borrow_mut().clear();
    crate::unregister(&host, &[], 1, true)?;
    assert!(host.calls.borrow().is_empty());
    Ok(())
}

#[test]
fn removal_recovers_an_account_created_before_the_first_registry_save() -> Result<()> {
    let host = Machine::default();
    let mut site = crate::tests::spec(1);
    site.user = Some("shop".into());
    site.database = Some("shop".into());
    host.reject.set("nft -f");
    assert!(crate::apply(&host, site, &[]).is_err());
    assert!(host.shop.get() && !host.exists(&registry::path(1))?);
    host.reject.set("");
    host.save("/var/lib/sokmo/sites/shop.pending", b"different-owner")?;
    assert!(crate::unregister(&host, &[], 1, false).is_err());
    assert!(host.shop.get());
    host.save("/var/lib/sokmo/sites/shop.pending", b"owner-1")?;
    crate::unregister(&host, &[], 1, false)?;
    assert!(!host.shop.get());
    assert!(!host.files.borrow().keys().any(|path| path.starts_with(registry::DIR)));
    Ok(())
}

fn php_spec(id: u64) -> sokmo_engine::agent::SiteSpec {
    let mut spec = crate::tests::spec(id);
    spec.user = Some("shop".into());
    spec.database = Some(if id == 1 { "shop".into() } else { format!("shop_{id}") });
    spec.runtime = Some(sokmo_engine::Runtime::Php);
    spec.php = Some(sokmo_engine::php::PhpVersion::V8_4);
    spec
}

#[test]
fn a_php_site_needs_its_version_and_no_removal_may_pass_it() -> Result<()> {
    let host = Machine::default();
    let refused = |host: &Machine| crate::apply(host, php_spec(1), &[]).unwrap_err().to_string();
    assert!(refused(&host).contains("PHP 8.4 is not installed"));
    host.php.set(true);
    let removal = crate::host::lock(host.php_lock())?;
    assert!(refused(&host).contains("is being removed"));
    assert!(host.files.borrow().is_empty() && !host.shop.get());
    drop(removal);
    crate::apply(&host, php_spec(1), &[])?;
    assert!(crate::host::try_lock(host.php_lock())?.is_some());

    let record = registry::one(&host, 1)?.unwrap();
    assert_eq!(record.installed.len(), 7);
    let calls = host.calls.borrow().join("\n");
    let at = |text: &str| calls.find(text).expect(text);
    // Caddy must not serve a folder before it is closed.
    assert!(at("setfacl") < at("caddy validate"));

    let records = [record];
    crate::registered(&host, &records, 1)?;
    for change in [None, Some(sokmo_engine::php::PhpVersion::V8_5)] {
        let mut other = php_spec(1);
        other.php = change;
        other.runtime = change.map(|_| sokmo_engine::Runtime::Php);
        assert!(registry::validate(&other, &records, None).is_err());
    }
    reconcile(&host, &records[0], &records, None)
}

#[test]
fn an_upgrade_gives_php_sites_the_new_pool_with_a_reload() -> Result<()> {
    let host = Machine::default();
    host.php.set(true);
    crate::apply(&host, php_spec(1), &[])?;
    let pool = "/etc/systemd/system/app-1-web.conf";
    let new = host.config(pool)?.unwrap();
    // As an older agent wrote it.
    let old = new.replace("php_admin_value[opcache.validate_timestamps] = 0\n", "");
    assert_ne!(old, new);
    let mut record = registry::one(&host, 1)?.unwrap();
    host.install(pool, Some(&old))?;
    record.installed.insert(pool.into(), old.clone());
    let reloads = |host: &Machine| {
        let calls = host.calls.take();
        assert!(!calls.iter().any(|call| call.contains(" restart ")), "{calls:?}");
        calls
            .iter()
            .filter(|call| call.ends_with("try-reload-or-restart app-1-web.service"))
            .count()
    };

    // What cannot be saved goes back, also in the running PHP-FPM.
    host.calls.take();
    host.full.set(true);
    assert!(reconcile(&host, &record, std::slice::from_ref(&record), None).is_err());
    assert_eq!((host.config(pool)?, reloads(&host)), (Some(old), 2));

    host.full.set(false);
    reconcile(&host, &record, std::slice::from_ref(&record), None)?;
    assert_eq!((host.config(pool)?, reloads(&host)), (Some(new), 1));
    let record = registry::one(&host, 1)?.unwrap();
    reconcile(&host, &record, std::slice::from_ref(&record), None)?;
    assert_eq!(reloads(&host), 0);

    // Only a site with a limit for its background work needs the file for it, and gets it back.
    use sokmo_engine::php::jobs;
    assert_eq!(host.config(jobs::FILE)?, None);
    let mut limited = record.clone();
    limited.site.php_settings.job_memory = Some(256);
    let files = registry::render(&host, &limited.site.target()?)?;
    limited.remember(&files, &limited.clone());
    for file in [&files.worker, &files.scheduler] {
        host.install(&file.path, Some(&file.contents))?;
    }
    host.calls.take();
    reconcile(&host, &limited, std::slice::from_ref(&limited), None)?;
    assert_eq!(host.config(jobs::FILE)?.as_deref(), Some(jobs::INI));
    assert_eq!(reloads(&host), 0);
    Ok(())
}

#[test]
fn an_upgrade_teaches_php_sites_to_stop_without_touching_php() -> Result<()> {
    for web_server in [WebServer::Caddy, WebServer::Nginx] {
        let host = if web_server == WebServer::Nginx {
            nginx_server()?
        } else {
            Machine::default()
        };
        host.php.set(true);
        let mut spec = php_spec(1);
        spec.web_server = web_server;
        crate::apply(&host, spec, &[])?;
        let unit = "/etc/systemd/system/app-1-web.service";
        let new = host.config(unit)?.unwrap();
        // As an older agent wrote it.
        let old: String = new
            .split_inclusive('\n')
            .filter(|line| !line.starts_with("ExecStop="))
            .collect();
        assert_ne!(old, new);
        let mut record = registry::one(&host, 1)?.unwrap();
        host.install(unit, Some(&old))?;
        record.installed.insert(unit.into(), old);
        host.calls.take();

        reconcile(&host, &record, std::slice::from_ref(&record), None)?;
        assert_eq!(host.config(unit)?, Some(new));
        let calls = host.calls.take();
        assert!(calls.iter().any(|call| call.ends_with("daemon-reload")), "{calls:?}");
        let touched = |call: &&String| call.contains("restart") || call.contains(" stop ") || call.contains(" reload ");
        assert_eq!(calls.iter().find(touched), None);
    }
    Ok(())
}

#[test]
fn a_new_main_domain_reaches_caddy_right_before_the_app_restarts() -> Result<()> {
    let host = Machine::default();
    let site = || sokmo_engine::agent::SiteSpec {
        user: Some("shop".into()),
        database: Some("shop".into()),
        ..crate::tests::spec(1)
    };
    crate::apply(&host, site(), &[])?;
    let record = registry::one(&host, 1)?.unwrap();
    let files = host.files.borrow().clone();
    host.calls.take();

    let mut moved = site();
    moved.redirects = vec![std::mem::replace(&mut moved.domain, "store.example.org".into())];
    // Whatever fails, the site keeps its files, and the panel can apply the old domain again.
    for step in ["caddy validate", "daemon-reload", "reload caddy"] {
        host.reject.set(step);
        assert!(crate::apply(&host, moved.clone(), std::slice::from_ref(&record)).is_err());
        assert_eq!(*host.files.borrow(), files, "{step}");
        host.reject.set("");
        host.calls.take();
    }

    crate::apply(&host, moved, &[record])?;
    let calls = host.calls.take();
    let steps = ["caddy validate", "daemon-reload", "reload caddy", "try-restart"];
    let order: Vec<_> = calls
        .iter()
        .filter_map(|call| steps.into_iter().find(|step| call.contains(step)))
        .collect();
    assert_eq!(order, steps);
    Ok(())
}

fn at(domain: &str) -> sokmo_engine::agent::SiteSpec {
    sokmo_engine::agent::SiteSpec {
        user: Some("shop".into()),
        database: Some("shop".into()),
        domain: domain.into(),
        ..crate::tests::spec(1)
    }
}

fn saved(host: &Machine) -> Result<registry::Record> {
    registry::one(host, 1).map(Option::unwrap)
}

#[test]
fn a_site_goes_back_to_its_old_domain_when_the_last_note_could_not_be_saved() -> Result<()> {
    for configured in [false, true] {
        let host = Machine::default();
        host.install(CADDY, Some(OLD_CADDY))?;
        crate::apply(&host, at("old.example.com"), &[])?;
        let front = "/etc/caddy/sites/app-1.caddy";
        let old = host.config(front)?;
        host.calls.take();

        host.full.set(true);
        assert!(crate::apply(&host, at("shop.example.com"), &[saved(&host)?]).is_err());
        assert_eq!(host.config(front)?, old);
        let calls = host.calls.take();
        let reloads = calls.iter().filter(|call| call.contains("reload caddy")).count();
        assert_eq!(reloads, 2, "Caddy has the old domain again");

        host.full.set(false);
        let record = saved(&host)?;
        host.install(front, Some("local changes"))?;
        let error = crate::apply(&host, at("old.example.com"), std::slice::from_ref(&record)).unwrap_err();
        assert!(error.to_string().contains("modified file"), "{error}");
        host.install(front, old.as_deref())?;
        if configured {
            configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![record], None)));
            assert!(tuning_errors(&host).is_empty(), "{:?}", tuning_errors(&host));
        } else {
            crate::apply(&host, at("old.example.com"), &[record])?;
        }
        assert_eq!(host.config(front)?, old);
        assert!(!host.config(&registry::path(1))?.unwrap().contains("coming"));
    }
    Ok(())
}

#[test]
fn a_site_keeps_its_old_domain_when_the_disk_fills_up_at_any_point() -> Result<()> {
    let host = Machine::default();
    host.install(CADDY, Some(OLD_CADDY))?;
    crate::apply(&host, at("old.example.com"), &[])?;
    let files = host.files.borrow().clone();
    for room in 0.. {
        host.files.replace(files.clone());
        host.load(|_| true);
        host.room.set(Some(room));
        let done = crate::apply(&host, at("shop.example.com"), &[saved(&host)?]);
        host.room.set(None);
        assert!(host.beside.borrow().is_empty(), "{room}");
        if done.is_ok() {
            assert!(room > 4, "each file and its copy need room");
            return Ok(());
        }
        let left = host.files.borrow().clone();
        assert_eq!(left, files, "{room}");
        assert!(host.not_loaded().is_empty(), "{room} {:?}", host.not_loaded());
        for domain in ["old.example.com", "shop.example.com", "store.example.com"] {
            host.files.replace(left.clone());
            crate::apply(&host, at(domain), &[saved(&host)?]).with_context(|| format!("{room} {domain}"))?;
            assert!(host.not_loaded().is_empty(), "{room} {domain} {:?}", host.not_loaded());
            assert!(!host.config(&registry::path(1))?.unwrap().contains("coming"));
        }
    }
    Ok(())
}

/// How visitors arrive stands in a file of its own, which goes away before the record is saved.
#[test]
fn a_full_disk_never_separates_a_record_from_the_files_beside_it() -> Result<()> {
    let arrives = |how| sokmo_engine::agent::SiteSpec {
        arrival: Some(how),
        ..at("shop.example.com")
    };
    let host = Machine::default();
    host.known.set(true);
    host.install(CADDY, Some(OLD_CADDY))?;
    crate::apply(&host, arrives(Arrival::Cloudflare), &[])?;
    let files = host.files.borrow().clone();
    for room in 0.. {
        host.files.replace(files.clone());
        host.load(|_| true);
        host.room.set(Some(room));
        let done = crate::apply(&host, arrives(Arrival::Direct), &[saved(&host)?]);
        host.room.set(None);
        assert!(host.beside.borrow().is_empty(), "{room}");
        if done.is_ok() {
            assert!(room > 4, "each file and its copy need room");
            assert!(!host.exists(&registry::arrival_path(1))?);
            return Ok(());
        }
        assert_eq!(*host.files.borrow(), files, "{room}");
        assert!(host.not_loaded().is_empty(), "{room} {:?}", host.not_loaded());
    }
    Ok(())
}

/// Without power, nothing goes back by itself. The site can have files of three domains then.
#[test]
fn a_site_that_was_cut_off_anywhere_takes_any_domain_and_no_edits() -> Result<()> {
    let front = "/etc/caddy/sites/app-1.caddy";
    let host = Machine::default();
    host.install(CADDY, Some(OLD_CADDY))?;
    crate::apply(&host, at("old.example.com"), &[])?;
    let files = host.files.borrow().clone();
    host.calls.take();
    crate::apply(&host, at("shop.example.com"), &[saved(&host)?])?;
    let writes = host
        .calls
        .take()
        .iter()
        .filter(|call| call.starts_with("write "))
        .count();
    assert!(writes > 1);

    // The last write takes away the note of the restart. After it, the change is complete.
    for (first, second) in (0..writes).flat_map(|first| (0..writes).map(move |second| (first, second))) {
        host.files.replace(files.clone());
        for (writes, domain) in [(first, "shop.example.com"), (second, "store.example.com")] {
            host.power.set(Some(writes));
            assert!(crate::apply(&host, at(domain), &[saved(&host)?]).is_err());
            host.power.set(None);
        }
        let left = host.files.borrow().clone();

        configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![saved(&host)?], None)));
        assert!(
            tuning_errors(&host).is_empty(),
            "{first} {second} {:?}",
            tuning_errors(&host)
        );

        host.files.replace(left.clone());
        host.install(front, Some("local changes"))?;
        assert!(crate::apply(&host, at("old.example.com"), &[saved(&host)?]).is_err());

        host.files.replace(left);
        crate::apply(&host, at("old.example.com"), &[saved(&host)?])?;
        for (path, text) in &files {
            assert_eq!(host.config(path)?.as_ref(), Some(text), "{first} {second} {path}");
        }
    }
    Ok(())
}

/// Ends `change` after each of its steps. Then either the same again or a new agent must bring the
/// programs to what is on the disk. Only a repeat completes a new account.
fn cut_off_and_repeat(name: &str, host: &Machine, change: impl Fn(&Machine) -> Result<()>) -> Result<()> {
    let records =
        |host: &Machine| -> Result<Vec<registry::Record>> { Ok(registry::one(host, 1)?.into_iter().collect()) };
    let before = host.files.borrow().clone();
    let loaded = host.loaded.borrow().clone();
    let user = (host.shop.get(), host.joined.get());
    host.steps.set(Some(usize::MAX));
    change(host)?;
    let steps = usize::MAX - host.steps.take().unwrap();
    assert_eq!(host.not_loaded(), [""; 0], "{name}");
    for cut in 0..=steps {
        for configured in [false, true] {
            host.files.replace(before.clone());
            host.loaded.replace(loaded.clone());
            host.shop.set(user.0);
            host.joined.set(user.1);
            host.steps.set(Some(cut));
            let _ = change(host);
            host.steps.set(None);
            if configured {
                configure_server(host, ProvisionRole::AppDatabase, Ok((records(host)?, None)));
            } else {
                change(host)?;
            }
            assert_eq!(
                host.not_loaded(),
                [""; 0],
                "{name}, cut off after {cut} of {steps}, {configured}"
            );

            // Nothing is loaded for a second time.
            host.calls.take();
            configure_server(host, ProvisionRole::AppDatabase, Ok((records(host)?, None)));
            let calls = host.calls.take();
            let loads = [
                "systemctl reload caddy",
                "try-reload-or-restart app-1-web",
                "daemon-reload",
            ];
            let again = calls.iter().find(|call| loads.iter().any(|load| call.contains(load)));
            assert_eq!(again, None, "{name} {cut}");
        }
    }
    Ok(())
}

#[test]
fn what_was_written_before_a_cut_off_is_loaded_by_the_next_run() -> Result<()> {
    let saved = |host: &Machine| {
        host.exists(&registry::path(1))
            .and_then(|there| there.then(|| saved(host)).transpose())
    };
    let server = || -> Result<Machine> {
        let host = Machine::default();
        host.php.set(true);
        host.install(CADDY, Some(OLD_CADDY))?;
        Ok(host)
    };
    let configure = |host: &Machine| {
        let records = saved(host)?.into_iter().collect();
        configure_server(host, ProvisionRole::AppDatabase, Ok((records, None)));
        Ok(())
    };
    cut_off_and_repeat("the main file", &server()?, configure)?;

    let host = server()?;
    configure(&host)?;
    let other = |path: &String| !path.ends_with("-sokmo-restart.conf");
    host.files.borrow_mut().retain(|path, _| other(path));
    host.loaded.borrow_mut().retain(|path, _| other(path));
    cut_off_and_repeat("only the rules after a crash", &host, configure)?;

    let host = server()?;
    configure(&host)?;
    let to = |domain: &'static str| {
        move |host: &Machine| crate::apply(host, at(domain), &saved(host)?.into_iter().collect::<Vec<_>>())
    };
    cut_off_and_repeat("a new site", &host, to("shop.example.com"))?;
    cut_off_and_repeat("another domain", &host, to("store.example.com"))?;

    let visitors = sokmo_engine::visitors::Visitors {
        address: Some(sokmo_engine::visitors::Answer::Send {
            to: "https://shop.example.com/".into(),
        }),
        domain: None,
    };
    cut_off_and_repeat("visitors without a site", &host, |host| {
        let records = saved(host)?.into_iter().collect::<Vec<_>>();
        crate::visitors::apply(host, &visitors, &records, None)
    })?;

    // An older agent wrote the pool, and PHP-FPM runs with it.
    let host = server()?;
    configure(&host)?;
    let php = |host: &Machine| crate::apply(host, php_spec(1), &saved(host)?.into_iter().collect::<Vec<_>>());
    php(&host)?;
    let mut record = saved(&host)?.context("missing record")?;
    let old = host
        .config(POOL)?
        .unwrap()
        .replace("[opcache.validate_timestamps]", "[opcache.old]");
    host.install(POOL, Some(&old))?;
    record.installed.insert(POOL.into(), old.clone());
    record.save(&host)?;
    host.load(|path| path == POOL);
    host.known.set(true);
    let start = (host.files.borrow().clone(), host.loaded.borrow().clone());
    let again = || {
        host.files.replace(start.0.clone());
        host.loaded.replace(start.1.clone());
    };
    cut_off_and_repeat("a pool by a new agent", &host, configure)?;
    again();
    cut_off_and_repeat("a pool by an apply", &host, php)?;
    again();
    cut_off_and_repeat("a pool by its share of the memory", &host, |host| {
        crate::change::share_memory(host, None)
    })
}

#[test]
fn stopping_a_php_site_also_stops_its_socket_and_a_restart_keeps_it_open() -> Result<()> {
    let host = Machine::default();
    let web = "app-1-web.service";
    let workers = "app-1-worker@1.service app-1-worker@2.service";
    let socket = "app-1-web.socket";
    for (spec, stop) in [
        (php_spec(1), format!(" {socket}")),
        (crate::tests::spec(1), String::new()),
    ] {
        let site = spec.target()?;
        for (verb, kind, expected) in [
            ("stop", "web", format!("stop {web}{stop}")),
            ("stop", "all", format!("stop {web} {workers}{stop}")),
            ("stop", "workers", format!("stop {workers}")),
            ("restart", "all", format!("restart {web} {workers}")),
            ("start", "web", format!("start {web}")),
        ] {
            host.calls.borrow_mut().clear();
            crate::unit(&host, &site, verb, kind)?;
            assert_eq!(*host.calls.borrow(), [format!("{SYSTEMCTL} {expected}")]);
        }
    }
    Ok(())
}

#[test]
fn removing_a_php_site_ends_its_socket_and_background_tasks() -> Result<()> {
    let host = Machine::default();
    host.php.set(true);
    crate::apply(&host, php_spec(1), &[])?;
    let read = |id| registry::one(&host, id).map(Option::unwrap);
    let one = [read(1)?];
    let mut second = php_spec(2);
    second.share_with = Some("owner-1".into());
    crate::apply(&host, second, &one)?;
    let both = [read(1)?, read(2)?];
    host.calls.borrow_mut().clear();
    crate::unregister(&host, &both, 2, false)?;
    let calls = host.calls.borrow().join("\n");
    let at = |text: &str| calls.find(text).expect(text);
    assert!(at("disable --now app-2-scheduler.timer") < at("kill --kill-whom=all"));
    assert!(at("stop app-2-scheduler.service") < at("--signal=KILL app-2-scheduler.service"));
    assert!(at("disable --now app-2-web.socket") < at("disable --now app-2-web.service"));
    // The other site still needs Caddy to pass through the shared home.
    assert!(!calls.contains("u:caddy"));
    assert!(!host.files.borrow().keys().any(|path| path.contains("app-2")));

    crate::unregister(&host, &both[..1], 1, false)?;
    assert!(!host.files.borrow().keys().any(|path| path.contains("app-1")));
    Ok(())
}

/// The files and the marker of a change to 8.5 that was killed after its first file.
fn cut_off_change(host: &Machine) -> Result<registry::Record> {
    host.php.set(true);
    crate::apply(host, php_spec(1), &[])?;
    let record = registry::one(host, 1)?.unwrap();
    host.save(&registry::changing(1), br#"{"php":"8.5"}"#)?;
    let mut next = php_spec(1);
    next.php = Some(sokmo_engine::php::PhpVersion::V8_5);
    let files = registry::render(host, &next.target()?)?;
    host.install(&files.web.path, Some(&files.web.contents))?;
    host.install("/run/app-1-trial.conf", Some("trial"))?;
    host.calls.borrow_mut().clear();
    Ok(record)
}

#[test]
fn a_new_agent_and_an_apply_repair_a_change_that_was_cut_off() -> Result<()> {
    type Next = fn(&Machine, &registry::Record) -> Result<()>;
    let commands: [Next; 2] = [
        |host, record| reconcile(host, record, std::slice::from_ref(record), None),
        |host, record| crate::apply(host, php_spec(1), std::slice::from_ref(record)),
    ];
    for command in commands {
        let host = Machine::default();
        let record = cut_off_change(&host)?;
        command(&host, &record)?;
        for (path, text) in &record.installed {
            assert_eq!(host.config(path)?.as_ref(), Some(text), "{path}");
        }
        assert!(!host.exists(&registry::changing(1))? && !host.exists("/run/app-1-trial.conf")?);
        let calls = host.calls.borrow().join("\n");
        let at = |text: &str| calls.find(text).expect(text);
        assert!(at("stop app-1-trial.service") < at("daemon-reload"));
        assert!(at("daemon-reload") < at("restart app-1-web.service"));
        drop(calls);

        // While a change runs, both leave the site alone.
        let host = Machine::default();
        let record = cut_off_change(&host)?;
        let running = crate::change::hold(&host, &record)?;
        assert!(running.is_some());
        let error = command(&host, &record).unwrap_err().to_string();
        assert!(error.contains("is being changed"), "{error}");
        assert!(!host.calls.borrow().iter().any(|call| call.starts_with("write ")));
    }
    Ok(())
}

#[test]
fn removing_a_site_takes_a_change_that_was_cut_off_with_it() -> Result<()> {
    let host = Machine::default();
    let record = cut_off_change(&host)?;
    crate::change::deploy_goes_on(&host, 1, std::time::Duration::ZERO)?;
    crate::unregister(&host, &[record], 1, false)?;
    let left: Vec<_> = host
        .files
        .borrow()
        .keys()
        .filter(|path| path.contains("app-1") || path.starts_with(registry::DIR))
        .cloned()
        .collect();
    assert!(left.is_empty(), "{left:?}");
    let calls = host.calls.borrow().join("\n");
    assert!(calls.contains("stop app-1-trial.service") && !calls.contains(" restart app-1"));
    // Without its pool file, a service with the other name is not from Sokmo.
    assert!(!calls.contains("stop app-1_trial.service"));
    drop(calls);

    let host = Machine::default();
    let record = cut_off_change(&host)?;
    host.install("/run/app-1-trial.conf", None)?;
    host.install("/run/app-1_trial.conf", Some("trial"))?;
    crate::unregister(&host, &[record], 1, false)?;
    let calls = host.calls.borrow().join("\n");
    assert!(calls.contains("stop app-1_trial.service") && !calls.contains("stop app-1-trial.service"));
    Ok(())
}

mod memory;

#[test]
fn the_start_of_a_server_repairs_a_change_but_costs_other_servers_nothing() -> Result<()> {
    let host = Machine::default();
    crate::change::configure(&host)?;
    let path = "/etc/systemd/system/sokmo-php-repair.service";
    let unit = host.config(path)?.unwrap();
    let marker = registry::changing(7).replace('7', "*");
    assert!(unit.contains(&format!("\nConditionPathExistsGlob={marker}\n")));
    assert!(unit.contains("\nExecStart=/usr/sbin/sokmo-agent php repair\n") && unit.contains("WantedBy="));
    assert!(
        host.calls
            .borrow()
            .iter()
            .any(|call| call.contains("enable sokmo-php-repair.service"))
    );
    host.calls.borrow_mut().clear();
    crate::change::configure(&host)?;
    assert!(host.calls.borrow().iter().all(|call| call.contains(" is-enabled ")));
    let postrm = include_str!("../../debian/postrm");
    assert!(postrm.contains(path));
    Ok(())
}

/// What runs as root, and in which order. `caddy-commands.txt` comes from the agent before
/// `WebServer`; `SOKMO_GOLDEN=write` writes it again.
#[test]
fn the_commands_and_files_for_caddy_stay_the_same() -> Result<()> {
    let mut out = String::new();
    let mut show = |title: &str, host: &Machine| show_calls(&mut out, title, host, WebServer::Caddy);
    let app = |host: &Machine| host.install("/var/lib/sokmo/role.json", Some("\"app\""));

    let (host, record) = upgrade();
    app(&host)?;
    configure_server(&host, ProvisionRole::App, Ok((vec![record], None)));
    show("a new agent on a server of 0.4.0", &host);
    let saved = registry::one(&host, 1)?.unwrap();
    configure_server(&host, ProvisionRole::App, Ok((vec![saved], None)));
    show("again", &host);
    let global = host.config(CADDY)?.unwrap();

    let database = Machine::default();
    configure_server(&database, ProvisionRole::Database, Ok((vec![], None)));
    show("a database server", &database);
    show_sites(&mut out, WebServer::Caddy)?;
    out.push_str(&format!("=== {CADDY}\n{global}"));
    golden("caddy-commands.txt", &out)
}

#[test]
fn the_commands_and_files_for_nginx_stay_the_same() -> Result<()> {
    let mut out = String::new();
    let host = nginx_server()?;
    let config = host.config(WebServer::Nginx.config())?.unwrap();
    // As an older script of step 8 wrote it.
    host.install(WebServer::Nginx.config(), Some("# Managed by Sokmo.\nevents {}\n"))?;
    host.calls.take();
    for title in ["the agent on a server with an older main file", "again"] {
        configure_server(&host, ProvisionRole::App, Ok((vec![], None)));
        assert!(tuning_errors(&host).is_empty(), "{:?}", tuning_errors(&host));
        show_calls(&mut out, title, &host, WebServer::Nginx);
    }
    assert_eq!(host.config(WebServer::Nginx.config())?.unwrap(), config);
    show_sites(&mut out, WebServer::Nginx)?;
    assert!(!out.contains("/etc/caddy") && !out.contains("reload caddy") && !out.contains("u:caddy"));
    golden("nginx-commands.txt", &out)
}

#[test]
fn a_server_with_nginx_takes_no_site_for_caddy_and_keeps_a_main_file_of_somebody_else() -> Result<()> {
    let host = nginx_server()?;
    let error = crate::apply(&host, php_spec(1), &[]).unwrap_err().to_string();
    assert_eq!(error, "This server runs Nginx");
    assert!(!host.calls.take().iter().any(|call| call.starts_with("write ")));

    let own = "user www-data;\nevents {}\n";
    host.install(WebServer::Nginx.config(), Some(own))?;
    configure_server(&host, ProvisionRole::App, Ok((vec![], None)));
    assert_eq!(host.config(WebServer::Nginx.config())?.as_deref(), Some(own));
    assert_eq!(tuning_errors(&host).len(), 1, "{:?}", tuning_errors(&host));
    Ok(())
}

fn nginx_server() -> Result<Machine> {
    let host = Machine::default();
    host.php.set(true);
    host.install("/var/lib/sokmo/role.json", Some("\"app\""))?;
    host.install("/var/lib/sokmo/web_server.json", Some("\"nginx\"\n"))?;
    let config = WebServer::Nginx.tune("# Managed by Sokmo.").unwrap().config;
    host.install(WebServer::Nginx.config(), Some(&config))?;
    host.calls.take();
    Ok(host)
}

fn show_calls(out: &mut String, title: &str, host: &Machine, web_server: WebServer) {
    out.push_str(&format!("=== {title}\n"));
    let check = format!("{} ", web_server.check().0);
    for call in host.calls.take() {
        let of_interest = ["write ", SYSTEMCTL, &check, "/usr/sbin/runuser -u shop"];
        if of_interest.iter().any(|start| call.starts_with(start)) && !call.contains("systemctl is-") {
            out.push_str(&call);
            out.push('\n');
        }
    }
}

fn show_sites(out: &mut String, web_server: WebServer) -> Result<()> {
    let mut show = |title: &str, host: &Machine| show_calls(out, title, host, web_server);
    let php_spec = |id| {
        let mut spec = php_spec(id);
        spec.web_server = web_server;
        spec
    };
    let mut plain = php_spec(1);
    (plain.runtime, plain.php) = (None, None);
    for (name, spec) in [("a site on a port", plain), ("a PHP site", php_spec(1))] {
        let host = match web_server {
            WebServer::Caddy => {
                let host = Machine::default();
                host.php.set(true);
                host.install("/var/lib/sokmo/role.json", Some("\"app\""))?;
                host
            }
            WebServer::Nginx => nginx_server()?,
        };
        host.calls.take();
        let site = || registry::one(&host, 1).map(Option::unwrap);
        crate::apply(&host, spec.clone(), &[])?;
        show(&format!("{name}: set up"), &host);
        let mut moved = spec;
        moved.redirects = vec![std::mem::replace(&mut moved.domain, "store.example.org".into())];
        crate::apply(&host, moved, &[site()?])?;
        show(&format!("{name}: another main domain"), &host);
        let mut second = php_spec(2);
        second.share_with = Some("owner-1".into());
        crate::apply(&host, second, &[site()?])?;
        host.calls.take();
        let other = registry::one(&host, 2)?.unwrap();
        crate::unregister(&host, &[site()?, other], 2, false)?;
        show(&format!("{name}: a PHP site of the same user is removed"), &host);
        crate::unregister(&host, &[site()?], 1, false)?;
        show(&format!("{name}: removed"), &host);
    }
    Ok(())
}

fn golden(name: &str, out: &str) -> Result<()> {
    let path = &format!("{}/src/system/{name}", env!("CARGO_MANIFEST_DIR"));
    if std::env::var("SOKMO_GOLDEN").is_ok_and(|mode| mode == "write") {
        fs::write(path, out)?;
    }
    for (number, (actual, expected)) in out.lines().zip(fs::read_to_string(path)?.lines()).enumerate() {
        assert_eq!(actual, expected, "{name}:{}", number + 1);
    }
    assert!(out == fs::read_to_string(path)?);
    Ok(())
}

mod protected {
    use sokmo_engine::protection::{Check, Mode, Protection, Refusal, SETTINGS_LOST, SignInLimit, SiteLimit, Uploads};
    use sokmo_engine::{CloudflareNetworks, Network};

    use super::*;

    const SETTINGS: &str = "/var/lib/sokmo/sites/1.protection";
    const ROWS: &str = "/var/lib/sokmo/sites/1.refused";
    const LINE: &str = r#"{"at":1.5,"site":"1","check":"wordpress","path":"/wp-login.php","address":"203.0.113.9"}
"#;
    const SHARED: &str = "/etc/nginx/sites/-protection.conf";
    const MOUNT: &str = "/etc/systemd/system/var-lib-sokmo-refused.mount";

    pub(super) fn all_on() -> Protection {
        Protection {
            mode: Mode::On,
            pages: Check::PAGES.into(),
            health_path: None,
            sign_in: Some(SignInLimit {
                path: "/login".into(),
                per_minute: 5,
                only_watches: false,
                allowed: Vec::new(),
            }),
            site: Some(SiteLimit {
                per_minute: 300,
                allowed: Vec::new(),
                paths: Vec::new(),
            }),
            uploads: None,
        }
    }

    fn files(mode: Mode) -> Protection {
        Protection {
            mode,
            uploads: Some(Uploads {
                arrive: true,
                open: false,
                paths: Vec::new(),
            }),
            ..Protection::default()
        }
    }

    fn count(host: &Machine) -> Result<()> {
        crate::protection::count(host)
    }

    fn position(calls: &[String], text: &str) -> usize {
        let found = calls.iter().position(|call| call.contains(text));
        found.unwrap_or_else(|| panic!("no {text} in\n{}", calls.join("\n")))
    }

    /// Every form in which 0.15.0 and 0.16.0 wrote the file of an app on a port. The app itself goes on.
    #[test]
    fn a_site_file_from_before_the_longer_wait_is_replaced_in_every_form() -> Result<()> {
        let proxies = || Arrival::Proxies(vec!["10.20.0.0/16".parse().unwrap()]);
        for arrival in [Arrival::Direct, Arrival::Cloudflare, proxies()] {
            for protection in [None, Some(all_on()), Some(files(Mode::On))] {
                let form = format!("{arrival:?} {protection:?}");
                let (host, record) = upgrade();
                configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![record], None)));
                host.known.set(true);
                let mut request = crate::tests::spec(1);
                request.arrival = Some(arrival.clone());
                crate::apply(&host, request, &host.records()?)?;
                if let Some(protection) = &protection {
                    set(&host, protection)?;
                }

                // As if an older agent had written all of it.
                let mut record = host.records()?.remove(0);
                let site = record.site.target()?;
                let new = registry::render(&host, &site)?.site;
                let old = registry::before_the_longer_wait(&sokmo_engine::SiteTarget {
                    protection: protection.unwrap_or_default(),
                    ..site.clone()
                })?;
                let old = old.site.contents;
                assert_ne!(old, new.contents, "{form}");
                host.install(&new.path, Some(&old))?;
                record.installed.insert(new.path.clone(), old.clone());
                record.save(&host)?;
                let files = registry::render(&host, &site)?;
                registry::check_files(&host, &site, &files, registry::Access::Registered(&record))
                    .with_context(|| form.clone())?;

                host.calls.take();
                configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![record], None)));
                assert_eq!(host.config(&new.path)?.as_ref(), Some(&new.contents), "{form}");
                let calls = host.calls.take().join("\n");
                assert!(calls.contains("reload caddy"), "{form}\n{calls}");
                for word in ["restart app-", "reload app-"] {
                    assert!(!calls.contains(word), "{form}\n{calls}");
                }

                // Somebody else's change is still not overwritten.
                let record = host.records()?.remove(0);
                let mine = old.replace("10s", "11s");
                host.install(&new.path, Some(&mine))?;
                configure_server(&host, ProvisionRole::AppDatabase, Ok((vec![record], None)));
                assert_eq!(host.config(&new.path)?, Some(mine), "{form}");
            }
        }
        Ok(())
    }

    /// Before 0.17.0, only port 80 of a site on Nginx answered a certificate authority.
    #[test]
    fn a_site_on_nginx_gets_the_place_for_the_certificate_authority_with_the_update() -> Result<()> {
        const COMMENT: &str = "    # Here too, because a proxy in front can send the certificate authority to HTTPS.\n";
        let older = |new: &str| -> String {
            let servers = new.split("\nserver {\n").map(|server| {
                let Some((before, rest)) = server.split_once("    location ^~ /.well-known/acme-challenge/ {\n") else {
                    return server.to_owned();
                };
                if before.contains("listen 80;") {
                    return server.to_owned();
                }
                let (_, after) = rest.split_once("    }\n").unwrap();
                format!("{}{after}", before.replace(COMMENT, ""))
            });
            servers.collect::<Vec<_>>().join("\nserver {\n")
        };
        for php in [false, true] {
            for arrival in [Arrival::Direct, Arrival::Cloudflare] {
                for protection in [None, Some(all_on())] {
                    let form = format!("php {php} {arrival:?} {protection:?}");
                    let host = nginx_server()?;
                    let mut request = php_spec(1);
                    if !php {
                        (request.runtime, request.php) = (None, None);
                    }
                    request.web_server = WebServer::Nginx;
                    request.arrival = Some(arrival.clone());
                    request.www_redirect = true;
                    crate::apply(&host, request, &[])?;
                    host.known.set(true);
                    if let Some(protection) = &protection {
                        set(&host, protection)?;
                    }

                    let mut record = host.records()?.remove(0);
                    let new = registry::render(&host, &record.site.target()?)?.site;
                    let place = "location ^~ /.well-known/acme-challenge/";
                    let old = older(&new.contents);
                    // The site, the redirecting name and port 80.
                    assert_eq!(new.contents.matches(place).count(), 3, "{form}");
                    assert_eq!(old.matches(place).count(), 1, "{form}\n{old}");
                    host.install(&new.path, Some(&old))?;
                    record.installed.insert(new.path.clone(), old.clone());
                    record.save(&host)?;

                    host.calls.take();
                    configure_server(&host, ProvisionRole::App, Ok((vec![record], None)));
                    assert_eq!(host.config(&new.path)?.as_ref(), Some(&new.contents), "{form}");
                    let calls = host.calls.take().join("\n");
                    assert!(calls.contains("reload nginx"), "{form}\n{calls}");
                    for word in ["restart app-", "reload app-", "restart nginx"] {
                        assert!(!calls.contains(word), "{form}\n{calls}");
                    }

                    // Somebody else's change is still not overwritten.
                    let record = host.records()?.remove(0);
                    let mine = format!("{old}# mine\n");
                    host.install(&new.path, Some(&mine))?;
                    configure_server(&host, ProvisionRole::App, Ok((vec![record], None)));
                    assert_eq!(host.config(&new.path)?, Some(mine), "{form}");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn php_never_loads_a_file_that_is_not_there() -> Result<()> {
        for web_server in [WebServer::Nginx, WebServer::Caddy] {
            let host = server(web_server)?;
            configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
            let before = host.files.borrow().clone();
            host.calls.take();
            set(&host, &files(Mode::On))?;
            let calls = host.calls.take();
            let order = [
                position(&calls, &format!("write {CHECK}")),
                position(&calls, &format!("write {POOL}")),
                position(&calls, "daemon-reload"),
                position(&calls, "try-reload-or-restart app-1-web.service"),
            ];
            assert!(order.is_sorted(), "{}", calls.join("\n"));
            assert!(host.names_check());
            // An update of the agent brings nothing for the web server either.
            configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
            assert!(!host.mounted.get() && !host.exists("/var/lib/sokmo/refused-log")?);
            host.calls.take();
            // Nothing restarts, and the web server has no part in it.
            for calls in [calls, {
                set(&host, &files(Mode::Watch))?;
                assert!(host.config(CHECK)?.unwrap().contains("'mode' => 'watch'"));
                assert_eq!(host.not_loaded(), Vec::<String>::new());
                host.calls.take()
            }] {
                let calls = calls.join("\n");
                assert!(!calls.contains("systemctl restart"), "{calls}");
                assert!(!calls.contains("/etc/nginx/sites/"), "{calls}");
                assert!(!calls.contains("/etc/caddy/sites/"), "{calls}");
            }

            set(&host, &Protection::default())?;
            assert!(!host.names_check());
            // An old process of PHP can still ask for it, so it goes with the next count.
            assert!(host.exists(CHECK)?);
            host.pool_changed.set(Some(crate::updates::now()? - 20));
            count(&host)?;
            assert!(host.exists(CHECK)?);
            host.pool_changed.set(Some(crate::updates::now()? - 70));
            count(&host)?;
            assert_eq!(names(&host), before.keys().cloned().collect());
            for (path, text) in before.iter().filter(|(path, _)| **path != registry::path(1)) {
                assert_eq!(host.files.borrow().get(path), Some(text), "{path}");
            }
        }
        Ok(())
    }

    /// The test host refuses every command while PHP loads a file that is gone.
    #[test]
    fn a_change_that_is_cut_off_anywhere_never_takes_the_file_from_php() -> Result<()> {
        for (from, to) in [
            (Protection::default(), files(Mode::On)),
            (files(Mode::Watch), files(Mode::On)),
            (files(Mode::On), Protection::default()),
        ] {
            for steps in 0.. {
                let host = server(WebServer::Nginx)?;
                set(&host, &from)?;
                host.steps.set(Some(steps));
                let done = set(&host, &to).is_ok();
                host.steps.set(None);
                assert!(!host.names_check() || host.exists(CHECK)?, "after {steps} steps");
                count(&host)?;
                assert!(
                    !host.names_check() || host.exists(CHECK)?,
                    "the count after {steps} steps"
                );
                // The panel sends the same again.
                set(&host, &to)?;
                count(&host)?;
                assert_eq!(host.names_check(), to.checks_uploads(), "after {steps} steps");
                assert_eq!(host.exists(CHECK)?, to.checks_uploads(), "after {steps} steps");
                assert_eq!(host.not_loaded(), Vec::<String>::new(), "after {steps} steps");
                if done {
                    break;
                }
            }
        }
        Ok(())
    }

    #[test]
    fn a_refused_reload_brings_the_site_back_and_the_file_goes_later() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        let before = host.files.borrow().clone();
        host.reject.set("try-reload-or-restart");
        assert!(set(&host, &files(Mode::On)).is_err());
        assert_eq!(host.config(POOL)?.as_ref(), before.get(POOL));
        assert!(host.exists(CHECK)?, "PHP can have read the pool that names it");
        host.reject.set("");
        set(&host, &Protection::default())?;
        count(&host)?;
        assert_eq!(names(&host), before.keys().cloned().collect());
        Ok(())
    }

    /// The unit asks it while the command that reloads PHP has every lock.
    #[test]
    fn a_missing_or_another_file_is_put_back_without_a_lock() -> Result<()> {
        use crate::protection::files::ready;
        let host = server(WebServer::Nginx)?;
        ready(&host, 1)?;
        ready(&host, 99)?;
        assert!(!host.exists(CHECK)?, "a site without the check gets no file");
        set(&host, &files(Mode::On))?;
        let right = host.config(CHECK)?.unwrap();
        let _own = crate::host::own_lock(&host, 1)?;
        let _locks = crate::host::site_locks(&host)?;
        host.calls.take();
        ready(&host, 1)?;
        assert_eq!(host.calls.take(), Vec::<String>::new());
        host.gone.set(true);
        for other in [None, Some(""), Some("<?php echo 1;"), Some("\u{FFFD}")] {
            host.install(CHECK, other)?;
            ready(&host, 1)?;
            assert_eq!(host.config(CHECK)?.as_ref(), Some(&right));
        }
        Ok(())
    }

    #[test]
    fn the_count_puts_the_file_back_and_php_loads_it() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(&host, &files(Mode::On))?;
        host.gone.set(true);
        host.install(CHECK, None)?;
        let own = crate::host::own_lock(&host, 1)?;
        count(&host)?;
        assert!(!host.exists(CHECK)?, "another command has the site");
        drop(own);
        host.calls.take();
        count(&host)?;
        assert!(host.exists(CHECK)?);
        position(&host.calls.take(), "try-reload-or-restart app-1-web.service");
        count(&host)?;
        assert!(!host.calls.take().join("\n").contains("reload"));
        Ok(())
    }

    /// The settings were saved, and then the power went. Before the panel sends them again, another site comes and
    /// every pool is written anew.
    #[test]
    fn a_pool_that_is_written_after_a_cut_names_no_file_that_is_not_there() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        host.save(SETTINGS, &serde_json::to_vec(&files(Mode::On))?)?;
        crate::change::share_memory(&host, None)?;
        assert!(!host.no_answer());
        // The panel sends them again.
        set(&host, &files(Mode::On))?;
        assert!(host.names_check() && !host.no_answer());
        assert_eq!(host.not_loaded(), Vec::<String>::new());
        Ok(())
    }

    #[test]
    fn a_file_that_the_site_cannot_read_is_made_readable() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(&host, &files(Mode::On))?;
        host.gone.set(true);
        // Every start and reload asks this.
        host.unreadable.set(true);
        crate::protection::files::ready(&host, 1)?;
        assert!(!host.no_answer());
        // PHP can have started without the agent.
        host.unreadable.set(true);
        host.calls.take();
        count(&host)?;
        assert!(!host.no_answer());
        position(&host.calls.take(), "try-reload-or-restart app-1-web.service");
        Ok(())
    }

    /// The visitors and the way back are more important than the check.
    #[test]
    fn php_goes_without_a_file_that_nobody_can_repair() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(&host, &files(Mode::On))?;
        let pool = host.config(POOL)?;
        host.gone.set(true);
        host.unreadable.set(true);
        host.stuck.set(CHECK);
        host.calls.take();
        let ask = |host: &Machine| -> Result<()> {
            crate::protection::files::check(host, &host.records()?.remove(0));
            Ok(())
        };
        ask(&host)?;
        assert!(
            !host.names_check(),
            "PHP has it already, not only after the next deploy"
        );
        let says = |host: &Machine| -> Result<bool> { Ok(crate::protection::sums(host, 0)?.sites[0].no_file) };
        assert!(says(&host)?);
        // Nothing that writes the pool brings the name back, and the site can still be changed.
        crate::change::share_memory(&host, None)?;
        assert!(!host.names_check());
        let records = host.records()?;
        crate::registered(&host, &records, 1)?;
        count(&host)?;
        assert!(!host.names_check());

        host.stuck.set("");
        host.calls.take();
        count(&host)?;
        assert!(host.names_check() && !host.no_answer(), "the check begins by itself");
        assert!(!says(&host)?);
        assert_eq!(host.config(POOL)?, pool);
        assert_eq!(host.not_loaded(), Vec::<String>::new());
        Ok(())
    }

    /// Its text is damaged, and PHP can read it: every request would end with an error.
    #[test]
    fn php_goes_without_a_damaged_file_that_nobody_can_replace() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(&host, &files(Mode::On))?;
        let pool = host.config(POOL)?;
        for damaged in ["<?php (static function (", "\u{FFFD}"] {
            host.install(CHECK, Some(damaged))?;
            host.stuck.set(CHECK);
            crate::protection::files::ready(&host, 1)?;
            assert!(!host.config(POOL)?.unwrap().contains(CHECK), "{damaged}");
            crate::change::reload(&host, &host.records()?[0].site.target()?)?;
            assert!(crate::protection::sums(&host, 0)?.sites[0].no_file);
            // Nothing that writes the pool brings the name back, and the site can still be changed.
            crate::change::share_memory(&host, None)?;
            configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
            assert!(tuning_errors(&host).is_empty(), "{:?}", tuning_errors(&host));
            count(&host)?;
            assert!(!host.names_check(), "{damaged}");
            host.stuck.set("");
            count(&host)?;
            assert!(host.names_check());
            assert_eq!(host.config(POOL)?, pool);
            assert_eq!(host.not_loaded(), Vec::<String>::new());
        }
        Ok(())
    }

    /// The pool goes without the file, and then the file can be written again.
    fn without_its_file(host: &Machine) -> Result<()> {
        host.gone.set(true);
        host.unreadable.set(true);
        host.stuck.set(CHECK);
        count(host)?;
        assert!(!host.names_check());
        host.stuck.set("");
        Ok(())
    }

    #[test]
    fn the_file_that_comes_back_keeps_how_visitors_arrive() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        let own = Arrival::Proxies(vec![network("203.0.113.7")]);
        crate::apply(&host, spec(WebServer::Nginx, own), &host.records()?)?;
        set(&host, &files(Mode::On))?;
        let (site, beside) = (file(&host)?, host.config(&registry::arrival_path(1))?);
        assert!(beside.is_some());
        without_its_file(&host)?;
        count(&host)?;
        assert!(host.names_check());
        assert_eq!(host.config(&registry::arrival_path(1))?, beside);
        configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
        assert_eq!(file(&host)?, site);

        // One that nobody can read is no reason to save that visitors come straight.
        without_its_file(&host)?;
        host.install(&registry::arrival_path(1), Some("{"))?;
        assert!(registry::one(&host, 1).is_err());
        crate::protection::files::look_after(&host, &[saved(&host, beside.as_deref())?]);
        assert_eq!(host.config(&registry::arrival_path(1))?.as_deref(), Some("{"));
        Ok(())
    }

    fn saved(host: &Machine, beside: Option<&str>) -> Result<registry::Record> {
        registry::Record::decode(&host.config(&registry::path(1))?.unwrap(), beside)
    }

    #[test]
    fn settings_that_are_lost_while_php_goes_without_the_file_are_not_off() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(&host, &files(Mode::On))?;
        let check = host.config(CHECK)?;
        without_its_file(&host)?;
        host.install(SETTINGS, None)?;
        configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
        assert!(tuning_errors(&host).iter().any(|error| error.contains(SETTINGS_LOST)));
        count(&host)?;
        assert!(host.names_check());
        assert_eq!(host.config(CHECK)?, check);
        Ok(())
    }

    #[test]
    fn a_reload_that_failed_once_is_tried_again_by_the_count() -> Result<()> {
        // The last one fails at the record, after PHP has loaded the pool.
        for steps in [None, Some(3), Some(4), Some(5), Some(6)] {
            let host = server(WebServer::Nginx)?;
            set(&host, &files(Mode::On))?;
            without_its_file(&host)?;
            match steps {
                Some(_) => host.steps.set(steps),
                None => host.reject.set("try-reload-or-restart"),
            }
            count(&host)?;
            host.steps.set(None);
            host.reject.set("");
            count(&host)?;
            assert!(host.names_check() && !host.no_answer(), "{steps:?}");
            assert_eq!(host.not_loaded(), Vec::<String>::new(), "{steps:?}");
            assert!(host.records()?[0].coming.is_empty(), "{steps:?}");
        }
        Ok(())
    }

    #[test]
    fn a_reload_that_failed_while_php_lost_the_file_is_tried_again() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(&host, &files(Mode::On))?;
        host.gone.set(true);
        host.install(CHECK, None)?;
        host.stuck.set(CHECK);
        host.reject.set("try-reload-or-restart");
        count(&host)?;
        assert!(!host.config(POOL)?.unwrap().contains(CHECK));
        assert!(host.names_check(), "PHP still has the pool of before");
        host.reject.set("");
        count(&host)?;
        assert!(!host.names_check());
        host.calls.take();
        count(&host)?;
        assert!(!host.calls.take().join("\n").contains("reload"), "once is enough");
        // The other direction. The disk is right after the first count, and PHP is not.
        host.stuck.set("");
        count(&host)?;
        host.install(CHECK, Some("<?php ("))?;
        host.load(|path| path == CHECK);
        host.reject.set("try-reload-or-restart");
        count(&host)?;
        assert_eq!(host.not_loaded(), [CHECK]);
        host.reject.set("");
        count(&host)?;
        assert_eq!(host.not_loaded(), Vec::<String>::new());
        Ok(())
    }

    /// The new file is there before anybody compares what PHP has with it.
    #[test]
    fn a_damaged_file_does_not_keep_php_in_the_mode_of_before() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(&host, &files(Mode::Watch))?;
        host.install(CHECK, Some("<?php ("))?;
        host.gone.set(true);
        set(&host, &files(Mode::On))?;
        assert!(host.loaded.borrow()[CHECK].contains("'mode' => 'on'"));
        assert_eq!(host.not_loaded(), Vec::<String>::new());
        assert!(host.records()?[0].installed[CHECK].contains("'mode' => 'on'"));
        Ok(())
    }

    #[test]
    fn php_reloads_unless_the_agent_knows_that_nothing_would_answer() -> Result<()> {
        use crate::protection::files::ready;
        let host = server(WebServer::Nginx)?;
        assert!(ready(&host, 99)? && ready(&host, 1)?);
        set(&host, &files(Mode::On))?;
        assert!(ready(&host, 1)?);
        host.install(CHECK, Some("<?php ("))?;
        // The disk is full: neither the file nor the pool can be written.
        host.room.set(Some(0));
        assert!(!ready(&host, 1)?);
        host.reject.set("reload-or-restart");
        let site = host.records()?[0].site.target()?;
        let error = format!("{:#}", crate::unit(&host, &site, "reload", "web").unwrap_err());
        assert!(error.contains(sokmo_engine::uploads::UNUSABLE), "{error}");
        host.reject.set("");
        // The file is damaged, and the pool can lose its name.
        host.room.set(None);
        host.stuck.set(CHECK);
        assert!(ready(&host, 1)?);
        assert!(!host.config(POOL)?.unwrap().contains(CHECK));
        Ok(())
    }

    /// `/var` is full, and `/etc` is not. PHP reads both files right after this.
    #[test]
    fn php_starts_well_also_when_the_reload_cannot_be_written_down() -> Result<()> {
        use crate::protection::files::ready;
        let host = server(WebServer::Nginx)?;
        set(&host, &files(Mode::On))?;
        let right = host.config(CHECK)?;
        host.reject.set("/var/lib/sokmo/sites/1.unloaded");
        host.install(CHECK, Some("<?php ("))?;
        assert!(ready(&host, 1)?);
        assert_eq!(host.config(CHECK)?, right);
        host.install(CHECK, Some("<?php ("))?;
        host.stuck.set(CHECK);
        assert!(ready(&host, 1)?);
        assert!(!host.config(POOL)?.unwrap().contains(CHECK));
        // For anybody else, the reload that is owed comes first.
        host.stuck.set("");
        host.gone.set(true);
        count(&host)?;
        assert_eq!(host.config(CHECK)?.as_deref(), Some("<?php ("));
        Ok(())
    }

    #[test]
    fn a_pool_that_was_written_in_spite_of_an_error_is_loaded() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(&host, &files(Mode::On))?;
        host.gone.set(true);
        host.install(CHECK, Some("<?php ("))?;
        host.stuck.set(CHECK);
        host.unsynced.set(POOL);
        host.pool_changed.set(Some(crate::updates::now()?));
        count(&host)?;
        assert!(!host.config(POOL)?.unwrap().contains(CHECK));
        assert!(host.names_check(), "PHP still has the pool of before");
        host.unsynced.set("");
        count(&host)?;
        assert!(!host.names_check());
        // Nothing can be written now, so no count has a reason to reload PHP again.
        host.calls.take();
        count(&host)?;
        assert!(!host.calls.take().join("\n").contains("reload"));
        Ok(())
    }

    #[test]
    fn the_record_of_another_site_repairs_nothing() -> Result<()> {
        use crate::protection::files::{keep_last, ready};
        let host = server(WebServer::Nginx)?;
        set(&host, &files(Mode::On))?;
        host.install(CHECK, Some("<?php ("))?;
        let own = host.config(&registry::path(1))?.unwrap();
        host.install("/var/lib/sokmo/sites/2.json", Some(&own))?;
        assert!(ready(&host, 2).is_err() && keep_last(&host, 2).is_err());
        assert_eq!(host.config(CHECK)?.as_deref(), Some("<?php ("));
        Ok(())
    }

    /// People see `/import/a/b` for both, and PHP allows only one of them.
    #[test]
    fn a_refusal_says_when_its_page_was_written_in_another_way() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(&host, &files(Mode::On))?;
        let mut lines = String::new();
        for path in ["/import/a/b", "/import/a%2Fb", "/import//a/b", "/import/a/b?x=%2F"] {
            lines += &format!(
                "{{\"time\":5,\"does\":\"refuse\",\"reason\":\"no-picture\",\"path\":\"{path}\",\"ext\":\"jpg\",\
                 \"size\":40,\"address\":\"203.0.113.24\"}}\n"
            );
        }
        fs::write(host.uploads_log(), lines)?;
        count(&host)?;
        let seen = crate::protection::seen(&host, 1)?;
        let said: Vec<_> = seen.files.iter().map(|file| (file.path.as_str(), file.never)).collect();
        assert_eq!(
            said,
            [
                ("/import/a/b", false),
                ("/import/a/b", true),
                ("/import/a/b", true),
                ("/import/a/b", false)
            ]
        );
        Ok(())
    }

    /// Its rights or its bytes are wrong, so the agent cannot read it. It is ours all the same.
    #[test]
    fn a_file_that_the_agent_cannot_read_is_a_damaged_one() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(&host, &files(Mode::On))?;
        let right = host.config(CHECK)?;
        host.gone.set(true);
        host.open.set(true);
        crate::protection::files::ready(&host, 1)?;
        assert_eq!(host.config(CHECK)?, right);
        host.open.set(true);
        count(&host)?;
        assert_eq!(host.config(CHECK)?, right);
        // Nobody can replace it, and the site can still be changed.
        host.open.set(true);
        host.stuck.set(CHECK);
        set(&host, &files(Mode::Watch))?;
        assert!(!host.names_check());
        configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
        assert!(tuning_errors(&host).is_empty(), "{:?}", tuning_errors(&host));
        host.stuck.set("");
        count(&host)?;
        assert!(host.config(CHECK)?.unwrap().contains("'mode' => 'watch'"));
        assert!(host.names_check());
        Ok(())
    }

    #[test]
    fn a_damaged_file_does_not_stop_the_way_back_of_a_change() -> Result<()> {
        for (open, stuck) in [(false, ""), (true, ""), (false, CHECK), (true, CHECK)] {
            let host = server(WebServer::Nginx)?;
            set(&host, &files(Mode::On))?;
            host.gone.set(true);
            host.save(&registry::changing(1), br#"{"php":"8.5"}"#)?;
            host.install(CHECK, Some("\u{FFFD}"))?;
            host.open.set(open);
            host.stuck.set(stuck);
            host.install("/etc/systemd/system/app-1-web.service", Some("half"))?;
            crate::change::settle(&host, &host.records()?[0])?;
            assert!(!host.exists(&registry::changing(1))?);
            let web = host.config("/etc/systemd/system/app-1-web.service")?;
            assert_ne!(web.as_deref(), Some("half"));
            assert_eq!(host.names_check(), stuck.is_empty(), "{open} {stuck}");
        }
        Ok(())
    }

    /// The pool with the file is written and not loaded, and then the settings are gone.
    #[test]
    fn settings_that_are_lost_before_php_has_the_file_again_are_not_off() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(&host, &files(Mode::On))?;
        without_its_file(&host)?;
        host.reject.set("try-reload-or-restart");
        count(&host)?;
        host.reject.set("");
        assert!(!host.records()?[0].coming.is_empty());
        host.install(SETTINGS, None)?;
        configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
        assert!(tuning_errors(&host).iter().any(|error| error.contains(SETTINGS_LOST)));
        count(&host)?;
        assert!(host.names_check());
        Ok(())
    }

    /// These two save no record, so they need nothing that stands beside it.
    #[test]
    fn php_starts_and_stops_well_while_nobody_can_read_how_visitors_arrive() -> Result<()> {
        use crate::protection::files::{keep_last, ready};
        let host = server(WebServer::Nginx)?;
        set(&host, &files(Mode::On))?;
        let right = host.config(CHECK)?;
        host.install(&registry::arrival_path(1), Some("{"))?;
        host.gone.set(true);
        host.install(CHECK, None)?;
        ready(&host, 1)?;
        assert_eq!(host.config(CHECK)?, right);
        fs::write(host.uploads_log(), "{\"time\":5,\"does\":\"passed\",\"files\":2}\n")?;
        keep_last(&host, 1)?;
        assert!(
            host.config("/var/lib/sokmo/sites/1.refused")?
                .unwrap()
                .contains("\"reached\":2")
        );
        assert_eq!(host.config(&registry::arrival_path(1))?.as_deref(), Some("{"));
        Ok(())
    }

    #[test]
    fn a_file_that_nobody_can_write_does_not_stop_another_change() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(&host, &files(Mode::On))?;
        host.gone.set(true);
        host.unreadable.set(true);
        host.stuck.set(CHECK);
        set(&host, &files(Mode::Watch))?;
        assert!(!host.names_check());
        assert!(host.config(SETTINGS)?.unwrap().contains("watch"));
        let limits = Protection {
            uploads: files(Mode::On).uploads,
            ..all_on()
        };
        set(&host, &limits)?;
        assert!(file(&host)?.contains("limit_req"));
        assert!(host.records()?[0].coming.is_empty());
        // The next configuration has nothing to do for this site.
        configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
        host.calls.take();
        configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
        assert!(tuning_errors(&host).is_empty(), "{:?}", tuning_errors(&host));
        let calls = host.calls.take().join("\n");
        assert!(
            !calls.contains("reload") && !calls.contains(&registry::path(1)),
            "{calls}"
        );
        host.stuck.set("");
        set(&host, &files(Mode::Watch))?;
        without_its_file(&host)?;
        count(&host)?;
        assert!(host.names_check());
        assert!(host.config(CHECK)?.unwrap().contains("'mode' => 'watch'"));
        Ok(())
    }

    /// The settings were saved, and then the power went.
    #[test]
    fn a_change_that_was_cut_off_gives_nobody_the_file_of_somebody_else() -> Result<()> {
        let mine = Some("<?php // mine");
        let host = server(WebServer::Nginx)?;
        host.save(SETTINGS, &serde_json::to_vec(&files(Mode::On))?)?;
        host.install(CHECK, mine)?;
        // A change of PHP that was cut off goes back, and writes every unit.
        host.save(&registry::changing(1), br#"{"php":"8.5"}"#)?;
        crate::change::settle(&host, &host.records()?[0])?;
        assert!(!host.exists(&registry::changing(1))?);
        assert_eq!(host.config(CHECK)?.as_deref(), mine);
        crate::unregister(&host, &host.records()?, 1, false)?;
        assert_eq!(host.config(CHECK)?.as_deref(), mine);
        Ok(())
    }

    #[test]
    fn a_change_that_left_the_file_out_does_not_take_it_as_ours() -> Result<()> {
        let mine = Some("<?php // mine");
        let host = server(WebServer::Nginx)?;
        host.save(SETTINGS, &serde_json::to_vec(&files(Mode::On))?)?;
        host.install(CHECK, mine)?;
        host.stopped.borrow_mut().insert("app-1-artisan.service".into());
        host.calls.take();
        crate::change::end_temporary(&host, 1)?;
        position(&host.calls.take(), "try-restart app-1-web.service");
        assert!(!host.records()?[0].installed.contains_key(CHECK));
        count(&host)?;
        assert_eq!(host.config(CHECK)?.as_deref(), mine);
        crate::unregister(&host, &host.records()?, 1, false)?;
        assert_eq!(host.config(CHECK)?.as_deref(), mine);
        Ok(())
    }

    /// The panel has to hear when an app has no file of its own any more, or nobody could turn the check on.
    #[test]
    fn a_site_without_a_check_still_says_whether_its_app_has_a_file() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        let nothing = |mode| Protection {
            mode,
            ..Protection::default()
        };
        assert!(crate::protection::sums(&host, 0)?.sites.is_empty());
        set(&host, &nothing(Mode::On))?;
        for (ini, own) in [("auto_prepend_file = first.php\n", true), ("", false)] {
            host.user_ini.set(ini);
            let sums = crate::protection::sums(&host, 0)?;
            assert_eq!(sums.sites.len(), 1);
            assert_eq!((sums.sites[0].own_prepend, sums.sites[0].hours.len()), (own, 0));
        }
        set(&host, &nothing(Mode::Off))?;
        assert!(crate::protection::sums(&host, 0)?.sites.is_empty());
        Ok(())
    }

    #[test]
    fn a_reload_that_the_file_stops_says_so() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(&host, &files(Mode::On))?;
        host.gone.set(true);
        // It was right when the agent looked.
        host.unreadable.set(true);
        host.reject.set("reload-or-restart");
        let site = host.records()?[0].site.target()?;
        for error in [
            crate::change::reload(&host, &site),
            crate::unit(&host, &site, "reload", "web"),
        ] {
            let error = format!("{:#}", error.unwrap_err());
            assert!(error.contains(sokmo_engine::uploads::UNUSABLE), "{error}");
            assert_eq!(error.lines().count(), 1);
        }
        host.unreadable.set(false);
        let other = format!("{:#}", crate::change::reload(&host, &site).unwrap_err());
        assert!(!other.contains(sokmo_engine::uploads::UNUSABLE), "{other}");
        Ok(())
    }

    #[test]
    fn a_file_of_somebody_else_stays() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        host.install(CHECK, Some("<?php // mine"))?;
        host.pool_changed.set(Some(5));
        count(&host)?;
        assert_eq!(host.config(CHECK)?.as_deref(), Some("<?php // mine"));
        let error = format!("{:#}", set(&host, &files(Mode::On)).unwrap_err());
        assert!(error.contains(CHECK), "{error}");
        assert_eq!(host.config(CHECK)?.as_deref(), Some("<?php // mine"));
        assert!(!host.exists(SETTINGS)? && !host.names_check());
        crate::unregister(&host, &host.records()?, 1, false)?;
        assert_eq!(host.config(CHECK)?.as_deref(), Some("<?php // mine"));
        Ok(())
    }

    /// Its file on the disk still names them, and Nginx would refuse every site.
    #[test]
    fn unreadable_settings_keep_what_opens_files_without_scripts() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        let open = Protection {
            mode: Mode::On,
            uploads: Some(Uploads {
                open: true,
                ..Uploads::default()
            }),
            ..Protection::default()
        };
        set(&host, &open)?;
        assert!(host.config(SHARED)?.unwrap().contains("$sokmo_sandbox"));
        host.install(SETTINGS, Some("{"))?;
        crate::protection::refresh(&host, &host.records()?)?;
        assert!(host.config(SHARED)?.unwrap().contains("$sokmo_sandbox"));
        Ok(())
    }

    #[test]
    fn lines_that_could_not_be_taken_away_are_not_counted_again() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(&host, &files(Mode::On))?;
        let line = r#"{"time":5,"does":"refuse","reason":"no-picture","path":"/a","ext":"jpg","size":40,"address":"203.0.113.24"}
{"time":5,"does":"passed","files":2,"refused":1}
"#;
        fs::write(host.uploads_log(), line)?;
        let refused = |host: &Machine| -> Result<(u64, u64)> {
            let sums = crate::protection::sums(host, 0)?;
            let hour = sums.sites[0].hours.values().next().context("no hour")?;
            Ok((hour.refused[&Check::Uploads], hour.files.context("no files")?.reached))
        };
        // PHP writes at this moment, or the site's user keeps the lock for ever.
        let php = fs::File::open(host.uploads_log())?;
        php.lock()?;
        assert_eq!(refused(&host)?, (1, 2));
        assert_eq!(
            fs::read_to_string(host.uploads_log())?,
            line,
            "not while somebody has the lock"
        );
        assert_eq!(refused(&host)?, (1, 2));
        let mut more = fs::OpenOptions::new().append(true).open(host.uploads_log())?;
        std::io::Write::write_all(&mut more, line.as_bytes())?;
        assert_eq!(refused(&host)?, (2, 4));
        // A program that another test starts can hold a copy of the open file for a moment.
        php.unlock()?;
        drop(php);
        assert_eq!(refused(&host)?, (2, 4));
        assert_eq!(fs::read_to_string(host.uploads_log())?, "");
        // Another visitor sends the same in the same second.
        fs::write(host.uploads_log(), line)?;
        assert_eq!(refused(&host)?, (3, 6));
        Ok(())
    }

    /// It can be the way back of a deploy, so nothing about the file stops it.
    #[test]
    fn a_command_that_starts_php_repairs_the_file_first() -> Result<()> {
        use crate::protection::files::check;
        let host = server(WebServer::Nginx)?;
        let asked = |host: &Machine| -> Result<()> {
            check(host, &host.records()?.remove(0));
            Ok(())
        };
        asked(&host)?;
        assert!(host.calls.take().is_empty(), "no check, no question");
        set(&host, &files(Mode::On))?;
        asked(&host)?;
        host.room.set(Some(0));
        host.install(CHECK, None).unwrap();
        host.gone.set(true);
        asked(&host)?;
        assert!(!host.exists(CHECK)?);
        host.room.set(None);
        host.calls.take();
        asked(&host)?;
        assert!(host.exists(CHECK)?);
        position(&host.calls.take(), "try-reload-or-restart app-1-web.service");
        assert!(crate::loads_php(&["site", "release", "1", "x", "migrate"]));
        assert!(crate::loads_php(&["unit", "1", "reload", "web"]));
        assert!(crate::loads_php(&["unit", "1", "refresh", "web"]));
        assert!(!crate::loads_php(&["unit", "1", "stop", "web"]));
        assert!(!crate::loads_php(&["unit", "1", "restart", "workers"]));
        Ok(())
    }

    #[test]
    fn lost_settings_keep_the_check_of_files_too() -> Result<()> {
        for lost in [None, Some("{\"mode\":1}")] {
            let host = server(WebServer::Nginx)?;
            set(&host, &files(Mode::On))?;
            let (pool, check) = (host.config(POOL)?, host.config(CHECK)?);
            host.install(SETTINGS, lost)?;
            configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
            assert!(tuning_errors(&host).iter().any(|error| error.contains(SETTINGS_LOST)));
            count(&host)?;
            assert_eq!((host.config(POOL)?, host.config(CHECK)?), (pool, check));
            set(&host, &Protection::default())?;
            count(&host)?;
            assert!(!host.exists(CHECK)?);
        }
        Ok(())
    }

    #[test]
    fn files_are_counted_and_only_who_looks_at_the_site_sees_an_address() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(&host, &files(Mode::On))?;
        let line = r#"{"time":5,"does":"refuse","reason":"no-picture","path":"/profile/photo","ext":"jpg","size":40,"address":"203.0.113.24"}
{"time":5,"does":"passed","files":2}
"#;
        fs::write(host.uploads_log(), line)?;
        let sums = crate::protection::sums(&host, 0)?;
        assert_eq!(fs::read_to_string(host.uploads_log())?, "");
        crate::kept_answers::keep("protection-sums", &sums);
        assert!(!serde_json::to_string(&sums)?.contains("203.0.113"));
        assert!(!sums.sites[0].own_prepend);
        let hour = sums.sites[0].hours.values().next().unwrap();
        assert_eq!((hour.refused[&Check::Uploads], hour.files.unwrap().reached), (1, 2));
        // PHP stops, and its folder goes.
        fs::write(host.uploads_log(), line)?;
        crate::protection::files::keep_last(&host, 1)?;
        fs::remove_file(host.uploads_log())?;
        let seen = crate::protection::seen(&host, 1)?;
        crate::kept_answers::keep("protection-seen", &seen);
        assert_eq!((seen.rows.len(), seen.rows[0].count, seen.files.len()), (1, 2, 2));
        assert_eq!(seen.files[0].why, Refusal::NoPicture);
        assert_eq!(seen.files[0].address.to_string(), "203.0.113.24/32");
        // The rows of before had no word about it, and the panel can say another mode than the server has.
        let rows = host.config(ROWS)?.unwrap();
        assert!(rows.contains(r#","refused":true"#), "{rows}");
        host.install(ROWS, Some(&rows.replace(r#","refused":true"#, "")))?;
        fs::write(host.uploads_log(), line.replace("refuse", "would-refuse"))?;
        let seen = crate::protection::seen(&host, 1)?;
        let refused: Vec<_> = seen.files.iter().map(|file| file.refused).collect();
        assert_eq!(refused, [None, None, Some(false)]);
        fs::remove_file(host.uploads_log())?;

        host.user_ini.set("auto_prepend_file = first.php\n");
        assert!(crate::protection::sums(&host, 0)?.sites[0].own_prepend);
        crate::unregister(&host, &host.records()?, 1, false)?;
        let left: Vec<_> = names(&host)
            .into_iter()
            .filter(|path| path.contains("app-1-web"))
            .collect();
        assert_eq!(left, Vec::<String>::new());
        Ok(())
    }

    fn spec(web_server: WebServer, arrival: Arrival) -> sokmo_engine::agent::SiteSpec {
        sokmo_engine::agent::SiteSpec {
            web_server,
            arrival: Some(arrival),
            ..php_spec(1)
        }
    }

    fn server(web_server: WebServer) -> Result<Machine> {
        let host = match web_server {
            WebServer::Nginx => nginx_server()?,
            WebServer::Caddy => {
                let host = Machine::default();
                host.php.set(true);
                host.install("/var/lib/sokmo/role.json", Some("\"app\""))?;
                host.install(CADDY, Some(OLD_CADDY))?;
                host
            }
        };
        crate::apply(&host, spec(web_server, Arrival::Direct), &[])?;
        host.known.set(true);
        host.calls.take();
        Ok(host)
    }

    fn set(host: &Machine, protection: &Protection) -> Result<()> {
        crate::protection::apply(host, 1, protection, &host.records()?, None)
    }

    fn file(host: &Machine) -> Result<String> {
        let web_server = web_server(host)?;
        let site = host.records()?[0].site.target()?;
        let path = registry::render(host, &site)?.site.path;
        assert!(path.contains(if web_server == WebServer::Nginx {
            "nginx"
        } else {
            "caddy"
        }));
        Ok(host.config(&path)?.unwrap())
    }

    fn hits(host: &Machine) -> Result<u64> {
        let hours = &crate::protection::sums(host, 0)?.sites[0].hours;
        Ok(hours
            .values()
            .filter_map(|hour| hour.refused.get(&Check::Wordpress))
            .sum())
    }

    fn names(host: &Machine) -> BTreeSet<String> {
        host.files.borrow().keys().cloned().collect()
    }

    #[test]
    fn off_brings_every_file_back_byte_by_byte() -> Result<()> {
        for web_server in [WebServer::Nginx, WebServer::Caddy] {
            let host = server(web_server)?;
            let before = host.files.borrow().clone();
            set(&host, &all_on())?;
            assert_ne!(
                file(&host)?,
                before[&registry::render(&host, &host.records()?[0].site.target()?)?.site.path]
            );
            assert_eq!(host.exists(SHARED)?, web_server == WebServer::Nginx);
            assert_eq!(host.mounted.get(), web_server == WebServer::Nginx);
            // The same again changes nothing.
            host.calls.take();
            set(&host, &all_on())?;
            let calls = host.calls.take().join("\n");
            assert!(!calls.contains(" reload"), "{calls}");

            set(&host, &Protection::default())?;
            let after = host.files.borrow().clone();
            for (path, text) in &before {
                if path != &registry::path(1) {
                    assert_eq!(after.get(path), Some(text), "{path}");
                }
            }
            assert_eq!(names(&host), before.keys().cloned().collect());
            assert!(!host.mounted.get() && host.links.borrow().is_empty());
        }
        Ok(())
    }

    #[test]
    fn nginx_gets_the_memory_and_the_shared_file_before_the_site() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(&host, &all_on())?;
        let calls = host.calls.take();
        let at = |text: &str| {
            calls
                .iter()
                .position(|call| call.contains(text))
                .context(text.to_owned())
        };
        let site = calls
            .iter()
            .position(|call| call == "write /etc/nginx/sites/app-1.conf")
            .context("site")?;
        let order = [
            at("link /var/lib/sokmo/refused")?,
            at(&format!("write {MOUNT}"))?,
            at("daemon-reload")?,
            at("enable --now var-lib-sokmo-refused.mount")?,
            at(&format!("write {SHARED}"))?,
            site,
        ];
        assert!(order.is_sorted(), "{order:?}\n{}", calls.join("\n"));
        Ok(())
    }

    #[test]
    fn without_the_memory_the_site_is_protected_all_the_same() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        host.no_mount.set(true);
        set(&host, &all_on())?;
        assert!(file(&host)?.contains("limit_req zone=sokmo_sign_in_5"));
        assert_eq!(host.links.borrow()["requests.log"], "/dev/null");
        // The next update of the agent says it, and tries again.
        let configured = || configure_server(&host, ProvisionRole::App, Ok((host.records().unwrap(), None)));
        configured();
        assert!(tuning_errors(&host).iter().any(|error| error.contains("protection")));
        host.no_mount.set(false);
        host.calls.take();
        configured();
        assert!(host.mounted.get());
        assert!(
            host.calls.take().iter().any(|call| call.ends_with("reload nginx")),
            "it has the link open"
        );
        Ok(())
    }

    #[test]
    fn a_web_server_that_refuses_the_file_of_the_site_keeps_what_was_there() -> Result<()> {
        for web_server in [WebServer::Nginx, WebServer::Caddy] {
            for before in [
                Protection::default(),
                Protection {
                    mode: Mode::Watch,
                    ..all_on()
                },
            ] {
                let host = server(web_server)?;
                set(&host, &before)?;
                let files = host.files.borrow().clone();
                // Only the check that sees the new file of the site fails, not the one of the shared file.
                host.bad_site.set(Some(if web_server == WebServer::Nginx {
                    "doctype"
                } else {
                    "@sokmo_gone"
                }));
                host.calls.take();
                let mut next = all_on();
                next.pages = vec![Check::Wordpress];
                assert!(set(&host, &next).is_err());
                let calls = host.calls.take();
                assert!(
                    calls
                        .iter()
                        .any(|call| call.starts_with("write /etc") && call.contains("/sites/app-1."))
                );
                host.bad_site.set(None);
                for (path, text) in &files {
                    if path != &registry::path(1) {
                        assert_eq!(host.config(path)?.as_ref(), Some(text), "{path}");
                    }
                }
                assert_eq!(names(&host), files.keys().cloned().collect());
            }
        }
        Ok(())
    }

    /// The panel chooses what a site behind Cloudflare gets. Here each step alone has to be right.
    #[test]
    fn a_protected_site_moves_behind_cloudflare_and_back() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        let networks = "173.245.48.0/20";
        set(&host, &all_on())?;
        let straight = file(&host)?;
        assert!(!straight.contains("cloudflare"));
        let shared = host.config(SHARED)?.unwrap();
        // While visitors should come straight, Cloudflare's own addresses never use up a limit.
        assert!(shared.contains(networks));

        crate::apply(&host, spec(WebServer::Nginx, Arrival::Cloudflare), &host.records()?)?;
        let behind = file(&host)?;
        assert!(behind.contains(WebServer::Nginx.cloudflare_path()));
        assert!(behind.contains("limit_req zone=sokmo_sign_in_5"), "the settings stay");
        assert_eq!(host.config(SHARED)?.unwrap(), shared);

        crate::apply(&host, spec(WebServer::Nginx, Arrival::Direct), &host.records()?)?;
        assert_eq!(file(&host)?, straight);
        Ok(())
    }

    fn network(text: &str) -> Network {
        Network::parse(text).unwrap()
    }

    fn allowing(address: &str) -> Protection {
        let mut protection = all_on();
        for allowed in [
            &mut protection.sign_in.as_mut().unwrap().allowed,
            &mut protection.site.as_mut().unwrap().allowed,
        ] {
            allowed.push(network(address));
        }
        protection
    }

    /// Everything but the record, whose copies of the files tell the way to them, and the second it was made.
    fn state(host: &Machine) -> BTreeMap<String, String> {
        let files = host.files.borrow().clone();
        files
            .into_iter()
            .filter(|(path, _)| *path != registry::path(1) && *path != registry::began_path(1))
            .collect()
    }

    /// Two people save at the same time, or one saves both, one right after the other.
    #[test]
    fn both_settings_end_the_same_whichever_comes_first() -> Result<()> {
        let own = Arrival::Proxies(vec![network("203.0.113.7"), network("10.0.0.0/24")]);
        for web_server in [WebServer::Nginx, WebServer::Caddy] {
            for arrival in [Arrival::Cloudflare, own.clone()] {
                let protection = match web_server {
                    WebServer::Nginx => allowing("198.51.100.80"),
                    WebServer::Caddy => Protection {
                        sign_in: None,
                        site: None,
                        ..all_on()
                    },
                };
                let one = server(web_server)?;
                crate::apply(&one, spec(web_server, arrival.clone()), &one.records()?)?;
                set(&one, &protection)?;
                let other = server(web_server)?;
                set(&other, &protection)?;
                crate::apply(&other, spec(web_server, arrival.clone()), &other.records()?)?;
                assert_eq!(state(&one), state(&other));
                assert_eq!(file(&one)?, file(&other)?);

                let text = file(&one)?;
                let place = |what: &str| text.find(what).with_context(|| format!("no {what} in\n{text}"));
                if web_server == WebServer::Nginx {
                    // Both limits, and who is allowed, look at the visitor and not at the proxy.
                    assert!(place("real_ip_header")? < place("limit_req ")?);
                    assert!(text.contains("198.51.100.80"));
                }
                assert!(one.exists(&registry::arrival_path(1))? && one.exists(SETTINGS)?);

                // An update of the agent changes nothing, and each goes back alone.
                configure_server(&one, ProvisionRole::App, Ok((one.records()?, None)));
                assert!(tuning_errors(&one).is_empty(), "{:?}", tuning_errors(&one));
                assert_eq!(file(&one)?, text);
                crate::apply(&one, spec(web_server, Arrival::Direct), &one.records()?)?;
                set(&other, &Protection::default())?;
                assert!(file(&one)?.contains("# Protection") && !file(&other)?.contains("# Protection"));
                assert!(!one.exists(&registry::arrival_path(1))? && one.exists(SETTINGS)?);
                assert!(other.exists(&registry::arrival_path(1))? && !other.exists(SETTINGS)?);
                assert_eq!(other.records()?[0].site.arrival, Some(arrival));
            }
        }
        Ok(())
    }

    #[test]
    fn limits_go_on_while_nobody_knows_the_list_of_cloudflare() -> Result<()> {
        const STATE: &str = "/var/lib/sokmo/cloudflare.json";
        const NEW: &str = "203.0.112.0/22";
        for damaged in [None, Some("{\"ipv4\":["), Some(r#"{"ipv4":[],"ipv6":[]}"#)] {
            let host = server(WebServer::Nginx)?;
            crate::apply(&host, spec(WebServer::Nginx, Arrival::Cloudflare), &host.records()?)?;
            set(&host, &all_on())?;
            let mut newer = CloudflareNetworks::default();
            newer.ipv4.push(network(NEW));
            let give = || {
                crate::cloudflare::apply(&host, &newer)?;
                crate::protection::refresh(&host, &host.records()?)
            };
            give()?;
            let list = || Ok::<_, anyhow::Error>(host.config(WebServer::Nginx.cloudflare_path())?.unwrap());
            let shared = || Ok::<_, anyhow::Error>(host.config(SHARED)?.unwrap());
            let good = (list()?, shared()?, file(&host)?);
            assert!(good.0.contains(NEW) && good.1.contains(NEW));

            host.install(STATE, damaged)?;
            // Another limit, a change of the site and an update of the agent all work.
            let mut next = all_on();
            next.sign_in.as_mut().unwrap().per_minute = 10;
            set(&host, &next)?;
            crate::apply(&host, spec(WebServer::Nginx, Arrival::Cloudflare), &host.records()?)?;
            configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
            assert!(file(&host)?.contains("limit_req zone=sokmo_sign_in_10"));
            assert_eq!(list()?, good.0, "who may say who a visitor is stays");
            // The agent's own list stands in: Cloudflare is never one visitor.
            assert!(shared()?.contains("173.245.48.0/20"));
            assert!(crate::cloudflare::current(&host, WebServer::Nginx).is_err());

            give()?;
            set(&host, &all_on())?;
            assert_eq!((list()?, shared()?, file(&host)?), good);
        }
        Ok(())
    }

    /// With both files damaged the agent changes nothing, and visitors notice nothing.
    #[test]
    fn two_damaged_files_leave_the_site_as_it_works() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        crate::apply(&host, spec(WebServer::Nginx, Arrival::Cloudflare), &host.records()?)?;
        set(&host, &all_on())?;
        let right = state(&host);
        let arrival = registry::arrival_path(1);
        host.install(SETTINGS, Some("{\"mode\":\"o"))?;
        host.install(&arrival, Some("\"cloudfl"))?;
        let damaged = state(&host);
        assert!(host.records().is_err());
        configure_server(&host, ProvisionRole::App, host.records().map(|records| (records, None)));
        assert!(
            tuning_errors(&host)
                .iter()
                .any(|error| error.contains("how visitors arrive"))
        );
        for (path, text) in damaged.iter().filter(|(path, _)| path.starts_with("/etc/")) {
            assert_eq!(host.config(path)?.as_ref(), Some(text), "{path}");
        }

        // The one is put in order by hand, and the panel sends the other.
        host.install(&arrival, right.get(&arrival).map(String::as_str))?;
        let refused = crate::apply(&host, spec(WebServer::Nginx, Arrival::Cloudflare), &host.records()?).unwrap_err();
        assert!(refused.to_string().contains(SETTINGS_LOST), "{refused:#}");
        set(&host, &all_on())?;
        crate::apply(&host, spec(WebServer::Nginx, Arrival::Cloudflare), &host.records()?)?;
        for (path, text) in right.iter().filter(|(path, _)| path.contains("/sites/")) {
            assert_eq!(host.config(path)?.as_ref(), Some(text), "{path}");
        }
        Ok(())
    }

    /// Such a panel sends `site apply` without a word about protection.
    #[test]
    fn another_change_of_the_site_keeps_its_protection() -> Result<()> {
        for web_server in [WebServer::Nginx, WebServer::Caddy] {
            let host = server(web_server)?;
            set(&host, &all_on())?;
            let mut moved = spec(web_server, Arrival::Direct);
            moved.aliases.push("shop.example.org".into());
            crate::apply(&host, moved, &host.records()?)?;
            let file = file(&host)?;
            assert!(
                file.contains("shop.example.org") && file.contains("Protection"),
                "{file}"
            );
            let record = host.config(&registry::path(1))?.unwrap();
            assert!(!record.contains("\"protection\""), "an older agent refuses it");
        }
        Ok(())
    }

    #[test]
    fn missing_or_damaged_settings_keep_what_works_and_are_reported() -> Result<()> {
        let wrong = serde_json::to_string(&all_on())?.replace("300", "301");
        for web_server in [WebServer::Nginx, WebServer::Caddy] {
            let broken = "{\"mode\":\"\u{FFFD}";
            for damaged in [
                None,
                Some("{\"mode\":\"on\",\"pages\":[\"si"),
                Some(""),
                Some(&*wrong),
                Some(broken),
            ] {
                let host = server(web_server)?;
                set(&host, &all_on())?;
                let right = host.files.borrow().clone();
                host.install(SETTINGS, damaged)?;
                configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
                assert_eq!(file(&host)?, right[&web_server.site_path("app-1")]);
                if web_server == WebServer::Nginx {
                    // Nobody knows which limits the file that stays uses.
                    let shared = host.config(SHARED)?.unwrap();
                    assert!(shared.contains("zone=sokmo_sign_in_60:") && shared.contains("zone=sokmo_site_6000:"));
                }
                let errors = tuning_errors(&host);
                assert!(
                    errors.iter().any(|error| error.contains("settings of site 1")),
                    "{errors:?}"
                );
                // The panel sees that it is not there, and other work on the site goes on.
                assert!(crate::protection::sums(&host, 0)?.sites.is_empty());
                crate::registered(&host, &host.records()?, 1)?;
                // A change of the site would need them.
                let mut moved = spec(web_server, Arrival::Direct);
                moved.aliases.push("shop.example.org".into());
                let refused = crate::apply(&host, moved, &host.records()?).unwrap_err();
                // As `main` prints it, and as the panel reads it.
                let said = format!("{refused:?}");
                assert!(said.lines().last().unwrap().contains(SETTINGS_LOST), "{said}");
                assert_eq!(file(&host)?, right[&web_server.site_path("app-1")]);

                set(&host, &all_on())?;
                for (path, text) in &right {
                    if path.contains("/sites/") && path != &registry::path(1) {
                        assert_eq!(host.config(path)?.as_ref(), Some(text), "{path}");
                    }
                }
                assert_eq!(crate::protection::sums(&host, 0)?.sites.len(), 1);
            }
        }
        Ok(())
    }

    /// The rows of two weeks are lost then, and the counting goes on.
    #[test]
    fn damaged_rows_do_not_stop_the_count() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(&host, &all_on())?;
        host.install(ROWS, Some("{\"rows\":[\"\u{FFFD}"))?;
        host.refused.replace(LINE.into());
        assert_eq!(hits(&host)?, 1);
        Ok(())
    }

    /// The disk is full, or the agent stops, before the rows are saved.
    #[test]
    fn a_count_that_failed_is_made_again() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(&host, &all_on())?;
        host.refused.replace(LINE.into());
        host.reject.set(ROWS);
        assert!(crate::protection::sums(&host, 0).is_err());
        host.reject.set("");
        assert_eq!(hits(&host)?, 1);
        assert_eq!(hits(&host)?, 1, "and only once");
        Ok(())
    }

    /// The newest goes back first: it may have taken the last room, and the older ones need it.
    #[test]
    fn a_count_that_failed_goes_back_in_the_reverse_order() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(&host, &all_on())?;
        for id in [2, 3] {
            let mut spec = sokmo_engine::agent::SiteSpec {
                web_server: WebServer::Nginx,
                ..php_spec(id)
            };
            spec.share_with = Some("owner-1".into());
            crate::apply(&host, spec, &host.records()?)?;
            crate::protection::apply(&host, id, &all_on(), &host.records()?, None)?;
        }
        let lines = |at: &str| -> String {
            let one = LINE.replace("1.5", at);
            (1..=3)
                .map(|id| one.replace(r#""site":"1""#, &format!(r#""site":"{id}""#)))
                .collect()
        };
        host.refused.replace(lines("1.5").into());
        crate::protection::sums(&host, 0)?;
        host.refused.replace(lines("2.5").into());
        host.reject.set("/var/lib/sokmo/sites/3.refused");
        host.calls.take();
        assert!(crate::protection::sums(&host, 0).is_err());
        let calls = host.calls.take();
        let rows = calls
            .iter()
            .filter_map(|call| call.strip_prefix("write /var/lib/sokmo/sites/"));
        let rows: Vec<_> = rows.filter(|name| name.ends_with(".refused")).collect();
        assert_eq!(rows, ["1.refused", "2.refused", "2.refused", "1.refused"]);
        Ok(())
    }

    #[test]
    fn a_removal_that_was_cut_off_leaves_no_address_behind() -> Result<()> {
        for web_server in [WebServer::Nginx, WebServer::Caddy] {
            for steps in 0.. {
                let host = server(web_server)?;
                set(&host, &all_on())?;
                host.save(ROWS, b"{}")?;
                host.power.set(Some(steps));
                let done = crate::unregister(&host, &host.records()?, 1, false).is_ok();
                host.power.set(None);
                crate::unregister(&host, &host.records()?, 1, false)?;
                let left: Vec<_> = names(&host).into_iter().filter(|path| path.contains("/1.")).collect();
                assert!(left.is_empty(), "after {steps} steps: {left:?}");
                if done {
                    break;
                }
            }
        }
        Ok(())
    }

    #[test]
    fn a_removed_site_leaves_nothing_of_its_protection() -> Result<()> {
        for web_server in [WebServer::Nginx, WebServer::Caddy] {
            let host = server(web_server)?;
            set(&host, &all_on())?;
            host.save("/var/lib/sokmo/sites/1.refused", b"{}")?;
            crate::unregister(&host, &host.records()?, 1, false)?;
            let left: Vec<_> = names(&host)
                .into_iter()
                .filter(|path| ["protection", "refused"].iter().any(|word| path.contains(word)))
                .collect();
            assert!(left.is_empty(), "{left:?}");
            assert!(!host.mounted.get());
        }
        Ok(())
    }

    #[test]
    fn the_sums_have_no_address_and_the_rows_have() -> Result<()> {
        let host = server(WebServer::Nginx)?;
        set(
            &host,
            &Protection {
                mode: Mode::Watch,
                ..all_on()
            },
        )?;
        host.refused.replace(
            br#"{"at":1.5,"site":"1","check":"wordpress","path":"/wp-login.php","address":"203.0.113.9"}
{"at":1.5,"site":"99","check":"wordpress","path":"/wp-login.php","address":"203.0.113.9"}
"#
            .to_vec(),
        );
        let sums = crate::protection::sums(&host, 0)?;
        assert_eq!(sums.sites.len(), 1);
        let hour = sums.sites[0].hours.values().next().unwrap();
        assert_eq!((hour.through, hour.refused[&Check::Wordpress]), (Some(0), 1));
        assert!(!serde_json::to_string(&sums)?.contains("203.0.113"));
        assert!(
            crate::protection::sums(&host, sums.read_at + 7200)?.sites[0]
                .hours
                .is_empty()
        );
        let seen = crate::protection::seen(&host, 1)?;
        assert_eq!((seen.rows.len(), seen.rows[0].count, seen.cut), (1, 1, false));
        assert!(crate::protection::seen(&host, 99).is_err());
        // The rows stay when somebody turns it off, and the sums ask no more about the site.
        set(&host, &Protection::default())?;
        assert_eq!(crate::protection::seen(&host, 1)?.rows.len(), 1);
        assert!(crate::protection::sums(&host, 0)?.sites.is_empty());
        Ok(())
    }

    /// Caddy's check opens the log as root.
    #[test]
    fn caddy_owns_its_log_before_every_check() -> Result<()> {
        let host = server(WebServer::Caddy)?;
        set(&host, &all_on())?;
        let calls = host.calls.take();
        let checks = calls.iter().filter(|call| call.contains("caddy validate")).count();
        let touched = calls
            .iter()
            .filter(|call| call.contains("-u caddy -- /usr/bin/touch"))
            .count();
        assert!(checks > 0);
        assert_eq!(checks, touched, "{}", calls.join("\n"));
        // What it wrote goes with the last site. The file stays, because Caddy keeps it open.
        host.refused.replace(LINE.into());
        set(&host, &Protection::default())?;
        assert!(host.refused.borrow().is_empty());
        assert!(
            !host
                .calls
                .take()
                .iter()
                .any(|call| call.contains("delete") || call.contains("/rm "))
        );
        Ok(())
    }
}

/// After the panel went back to an older database, a new site can get the number of one that is still here.
#[test]
fn a_command_for_another_owner_of_the_number_is_refused() -> Result<()> {
    use sokmo_engine::agent::{BY_NUMBER, NUMBER_TAKEN};
    let (host, shop) = upgrade();
    let records = [shop.clone()];
    crate::same_owner(&host, &records, 1, Some("owner-1"))?;
    // An older panel names nobody.
    crate::same_owner(&host, &records, 1, None)?;
    crate::same_owner(&host, &records, 2, Some("docs"))?;
    let refused = |records: &[registry::Record]| {
        let error = crate::same_owner(&host, records, 1, Some("docs")).unwrap_err();
        assert_eq!(error.to_string(), NUMBER_TAKEN);
    };
    refused(&records);
    // Its setup was cut off before it had a record.
    host.save(&registry::creating(1), &serde_json::to_vec(&shop.site)?)?;
    refused(&[]);

    let mut docs = crate::tests::spec(1);
    docs.owner = "docs".into();
    docs.database = Some("docs".into());
    host.calls.borrow_mut().clear();
    let before = host.files.borrow().clone();
    let error = crate::apply(&host, docs, &records).unwrap_err();
    assert_eq!(error.to_string(), NUMBER_TAKEN);
    assert!(host.calls.borrow().is_empty() && *host.files.borrow() == before);

    // The failed jobs of a site can have data of its customers. Nobody reads them without a word about the owner.
    let look = crate::database::sites::Look::Failures(sokmo_engine::failures::Ask::Together {});
    for (owner, said) in [(None, "Name the owner"), (Some("docs"), NUMBER_TAKEN)] {
        let error = crate::site_report(&host, &records, 1, owner, look).unwrap_err();
        assert_eq!(error.to_string(), said);
    }
    assert!(host.calls.borrow().is_empty());
    let asked = sokmo_engine::agent::site_database_failures(1, "docs", sokmo_engine::failures::Ask::Together {})?;
    assert!(
        asked.script.ends_with(" --owner docs db failures 1"),
        "{}",
        asked.script
    );

    for name in BY_NUMBER {
        let words: Vec<_> = ["--owner", "docs"]
            .into_iter()
            .chain(name.split(' '))
            .chain(["1"])
            .collect();
        assert_eq!(crate::owner_in(&words)?, (Some("docs"), &words[2..]));
        assert!(crate::owner_in(&words[..words.len() - 1]).is_err(), "{name}");
    }
    assert_eq!(
        crate::owner_in(&["site", "remove", "1"])?,
        (None, &["site", "remove", "1"][..])
    );
    // They would not look at it.
    for other in [
        &["site", "look", "1"][..],
        &["configure"],
        &["job", "start"],
        &["site", "apply"],
        &[],
    ] {
        assert!(
            crate::owner_in(&[&["--owner", "docs"], other].concat()).is_err(),
            "{other:?}"
        );
    }
    assert!(crate::owner_in(&["--owner", "a b", "site", "remove", "1"]).is_err());
    Ok(())
}

mod horizon;
mod loading;
mod prepare;
mod reboots;
mod records;
mod remove_asleep;
mod restart;
mod sleep;
mod ssh_policy;
mod units;
mod waiting;
