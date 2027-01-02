use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions, Permissions, TryLockError};
use std::io::{ErrorKind, Read, Write};
use std::net::IpAddr;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use sokmo_engine::database::LOCKED;
use sokmo_engine::job::readable_line;

use crate::fastcgi::{self, Page};
use crate::follow;
use crate::jobs::build;
use crate::listen::{self, Hear};
use crate::look;
use crate::proof;
use crate::protection;
use crate::redis::client::{self, Reply};
use crate::registry::{self, Record};
use crate::usage;

#[derive(Debug)]
pub struct ForeignDatabase(pub String);

impl std::fmt::Display for ForeignDatabase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The refusal of PostgreSQL with the name it means, and nothing else of the line. A panel from before this knows
/// the first sentence.
fn foreign_role(line: &str) -> String {
    let name = line
        .split_once(" named ")
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .filter(|name| sokmo_engine::database::is_identifier(name));
    match name {
        Some(name) => format!("A PostgreSQL role already exists for another site. It is named {name}."),
        None => "A PostgreSQL role already exists for another site.".into(),
    }
}

pub trait Host {
    fn run(&self, program: &str, args: &[&str], input: &[u8], allowed: &[i32]) -> Result<String>;

    fn now(&self) -> Result<u64> {
        crate::updates::now()
    }

    fn send_certificate(&self, pem: &str) -> Result<()> {
        let mut out = std::io::stdout().lock();
        out.write_all(pem.as_bytes())?;
        Ok(out.flush()?)
    }

    fn check_directory(&self, path: &str) -> Result<()> {
        let m = fs::symlink_metadata(path).with_context(|| path.to_owned())?;
        ensure!(
            m.is_dir() && m.uid() == 0 && m.mode() & 0o022 == 0,
            "Unsafe directory {path}"
        );
        Ok(())
    }

    /// Makes a folder of root for files that no package has a folder for. [`Host::install`] makes none.
    fn folder(&self, path: &str) -> Result<()> {
        if !self.exists(path)? {
            self.exec("/usr/bin/install", &["-d", "-m", "0755", path])?;
        }
        self.check_directory(path)
    }

    /// Makes a folder that only root can look into.
    fn private_folder(&self, path: &str) -> Result<()> {
        private_dir(path)
    }

    fn exists(&self, path: &str) -> Result<bool> {
        Ok(metadata(path)?.is_some())
    }

    fn config(&self, path: &str) -> Result<Option<String>> {
        read(path)
    }

    /// The same for a file whose damage may stop only one site: a byte that is no UTF-8 becomes U+FFFD.
    fn config_lossy(&self, path: &str) -> Result<Option<String>> {
        Ok(match is_ours(path)? {
            true => Some(String::from_utf8_lossy(&fs::read(path)?).into_owned()),
            false => None,
        })
    }

    /// No more than `most` bytes of such a file.
    fn config_start(&self, path: &str, most: u64) -> Result<Option<String>> {
        Ok(match is_ours(path)? {
            true => Some(start_of(path, most)?),
            false => None,
        })
    }

    /// Whose a file is, and since when it is there. Never through a link.
    fn owner(&self, path: &str) -> Result<Option<Owner>> {
        Ok(metadata(path)?.map(|m| Owner {
            uid: m.uid(),
            gid: m.gid(),
            mode: m.mode() & 0o7777,
            changed: m.mtime(),
        }))
    }

    /// The start of a file in a home, which its user can swap for anything at any time.
    fn read_from_home(&self, path: &str, uid: u32, most: u64) -> Result<Option<String>> {
        read_from_home(path, uid, most)
    }

    fn install(&self, path: &str, content: Option<&str>) -> Result<()> {
        match content {
            Some(text) => replace(path, text.as_bytes(), 0o644),
            None => remove(path),
        }
    }

    /// Copies a file beside itself before it changes. Going back is then a rename, and a rename needs no room on a
    /// full disk. Only the real disk does this. Without a copy, the old text is written again.
    fn keep(&self, _path: &str) -> Result<()> {
        Ok(())
    }

    /// Puts the copy back when it has this text, and says whether it did.
    fn put_back(&self, _path: &str, _old: &str) -> Result<bool> {
        Ok(false)
    }

    /// Removes the copy.
    fn forget(&self, _path: &str) -> Result<()> {
        Ok(())
    }

    /// The same for a file that is no text.
    fn install_data(&self, path: &str, data: &[u8]) -> Result<()> {
        replace(path, data, 0o644)
    }

    /// Whether this is a folder or a file itself, and not a link to one or something else.
    fn is_plain(&self, path: &str, folder: bool) -> Result<bool> {
        Ok(metadata(path)?.is_none_or(|m| if folder { m.is_dir() } else { m.is_file() }))
    }

    /// What a folder has, by name. Nothing when it is not there.
    fn names(&self, folder: &str) -> Result<Vec<String>> {
        let names = names(folder)?;
        // Every file counts, also one whose name is no UTF-8. Its other bytes are written out.
        Ok(names.iter().map(|name| in_text(name)).collect())
    }

    /// Makes a folder of links, each with its name and where it leads, and nothing else in it. Without
    /// links it goes.
    fn link(&self, folder: &str, links: &BTreeMap<String, String>) -> Result<()> {
        link(self, folder, links)
    }

    /// A program that everyone may run.
    fn install_script(&self, path: &str, content: &str) -> Result<()> {
        replace(path, content.as_bytes(), 0o755)
    }

    fn save(&self, path: &str, data: &[u8]) -> Result<()> {
        replace(path, data, 0o600)
    }

    fn proc(&self) -> PathBuf {
        "/proc".into()
    }

    /// Where the locks for sites are.
    fn lock_dir(&self) -> PathBuf {
        "/run".into()
    }

    /// Every registered site.
    fn records(&self) -> Result<Vec<Record>> {
        if self.exists(registry::DIR)? {
            registry::load()
        } else {
            Ok(Vec::new())
        }
    }

    /// Keep individual errors for work that can continue without the contents of an entry.
    fn entries(&self) -> Result<Vec<(String, Result<Record>)>> {
        Ok(self
            .records()?
            .into_iter()
            .map(|r| (registry::path(r.site.id), Ok(r)))
            .collect())
    }

    /// The HTTP status that a site's PHP-FPM gives. See [`fastcgi::status`].
    fn page(&self, socket: &str, owner: Option<u32>, page: &Page, limit: Duration) -> Result<u16> {
        fastcgi::status(socket, owner, page, limit)
    }

    /// The HTTP status of a page that an app gives on its own port. See [`look::web_page`].
    fn web_page(&self, port: u16, domain: &str, path: &str, limit: Duration) -> Result<u16> {
        look::web_page(port, domain, path, limit)
    }

    /// Gives a word to the first caller from one address. See [`proof::hand_over`].
    fn hand_over(&self, address: IpAddr, port: u16, source: IpAddr, word: &str, limit: Duration) -> Result<bool> {
        proof::hand_over(address, port, source, word, limit)
    }

    /// What a site's PHP-FPM says about itself, as JSON.
    fn fpm_status(&self, socket: &str, owner: u32, limit: Duration) -> Result<String> {
        fastcgi::fpm_status(socket, owner, limit)
    }

    /// What a script of the agent says in a site's PHP-FPM. See [`fastcgi::script`].
    fn php_script(&self, socket: &str, path: &str, values: &[(&str, &str)], limit: Duration) -> Result<String> {
        fastcgi::script(socket, path, values, limit)
    }

    /// What the Redis of a site answers to these commands, on one connection. See [`client::ask`].
    fn redis(&self, socket: &str, owner: u32, commands: &[&[&str]], limit: Duration) -> Result<Vec<Reply>> {
        client::ask(socket, owner, commands, limit)
    }

    /// See [`usage::file_size`].
    fn file_size(&self, path: &str, owner: u32) -> Option<u64> {
        usage::file_size(path.as_ref(), owner)
    }

    /// See [`usage::take_requests`].
    fn requests(&self, path: &str, owner: u32) -> Result<usage::Requests> {
        usage::take_requests(path, owner)
    }

    /// What the web server refused and nobody has counted. See [`crate::protection`].
    fn refused(&self, web_server: sokmo_engine::WebServer) -> Result<protection::Lines> {
        protection::refused(self, web_server)
    }

    /// What the check of uploaded files wrote in the folder of a site.
    fn uploads(&self, path: &str, owner: u32) -> Result<protection::Lines> {
        protection::files::read(path.as_ref(), owner)
    }

    /// After those lines were counted and saved.
    fn forget_refused(&self, lines: &protection::Lines) -> Result<()> {
        lines.forget().map(|_| ())
    }

    /// Held by apt's daily work while it looks for updates and installs them.
    fn daily_lock(&self) -> PathBuf {
        crate::updates::DAILY_LOCK.into()
    }

    /// Held while a PHP site is applied and while a version is removed. Otherwise the removal could
    /// look for sites just before one is written.
    fn php_lock(&self) -> PathBuf {
        "/run/sokmo-php-use.lock".into()
    }

    fn session_poll_interval(&self) -> Duration {
        Duration::from_millis(100)
    }

    /// Kills every process in the user's login slice (`user-<uid>.slice`: SSH sessions, what
    /// they started, and the user's own systemd) at once, with cgroup v2's `cgroup.kill`. No
    /// process can dodge it by forking or by hiding its owner. A site's units run in
    /// `sokmo-sites.slice` and are not touched.
    fn kill_user_slice(&self, uid: u32) -> Result<()> {
        let kill = format!("/sys/fs/cgroup/user.slice/user-{uid}.slice/cgroup.kill");
        match fs::write(&kill, "1") {
            Ok(()) => Ok(()),
            // No slice: the user has no session.
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error).with_context(|| kill),
        }
    }

    /// How many processes are left in the user's login slice, in every cgroup below it.
    fn user_slice_processes(&self, uid: u32) -> Result<usize> {
        fn count(dir: &Path) -> Result<usize> {
            let mut total = match fs::read_to_string(dir.join("cgroup.procs")) {
                Ok(text) => text.lines().filter(|line| !line.trim().is_empty()).count(),
                Err(error) if error.kind() == ErrorKind::NotFound => return Ok(0),
                Err(error) => return Err(error.into()),
            };
            for entry in fs::read_dir(dir)? {
                let entry = entry?;
                if entry.file_type()?.is_dir() {
                    total += count(&entry.path())?;
                }
            }
            Ok(total)
        }
        count(Path::new(&format!("/sys/fs/cgroup/user.slice/user-{uid}.slice")))
    }

    fn check_home(&self, home: &str, uid: u32, gid: u32, creating: bool) -> Result<()> {
        if creating {
            if metadata(home)?.is_none() {
                fs::create_dir(home)?;
            }
            let m = fs::symlink_metadata(home)?;
            if m.is_dir() && m.uid() == 0 && m.gid() == 0 {
                fs::set_permissions(home, Permissions::from_mode(0o750))?;
                std::os::unix::fs::chown(home, Some(uid), Some(gid))?;
            }
        }
        let m = fs::symlink_metadata(home)?;
        ensure!(
            m.is_dir() && m.uid() == uid && m.gid() == gid && m.mode() & 0o7777 == 0o750,
            "Unsafe home {home}"
        );
        Ok(())
    }

    fn exec(&self, program: &str, args: &[&str]) -> Result<String> {
        self.run(program, args, &[], &[0])
    }

    /// Runs a program whose output goes straight to the panel. Returns its exit code.
    fn stream(&self, program: &str, args: &[String], input: &[u8]) -> Result<i32> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(if input.is_empty() {
                Stdio::null()
            } else {
                Stdio::piped()
            })
            .spawn()
            .with_context(|| format!("starting {program}"))?;
        if let Some(mut stdin) = child.stdin.take()
            && let Err(error) = stdin.write_all(input)
            && error.kind() != ErrorKind::BrokenPipe
        {
            return Err(error.into());
        }
        Ok(child.wait()?.code().unwrap_or(1))
    }

    /// Runs a program for as long as the panel reads what it prints. See [`follow::supervise`].
    fn follow(&self, program: &str, args: &[String], longest: Duration, hide: Option<follow::Hide>) -> Result<()> {
        follow::supervise(program, args, longest, hide)
    }

    /// Runs apt or dpkg without questions, and lets `hear` hear what it prints. Returns whether it
    /// ended well, and its errors in English.
    fn packages(&self, program: &str, args: &[&str], hear: Hear) -> Result<(bool, String)> {
        listen::run(
            Command::new(program)
                .args(args)
                .env("LC_ALL", "C.UTF-8")
                .env("DEBIAN_FRONTEND", "noninteractive")
                .env("UCF_FORCE_CONFFOLD", "1")
                // Like dpkg, bring a lost file back only when a package is installed over itself.
                .envs(args.contains(&"--reinstall").then_some(("UCF_FORCE_CONFFMISS", "1")))
                // Only list services that use old libraries. The next automatic update restarts them.
                .env("NEEDRESTART_MODE", "l"),
            hear,
        )
    }

    /// Runs one step of a build with `input`, and lets `hear` hear it, also when it is silent. Returns its exit
    /// code, or none after a signal.
    fn work(&self, program: &str, args: &[&str], input: &[u8], hear: Hear) -> Result<Option<i32>> {
        let mut command = Command::new(program);
        let (status, _) = listen::run_with(command.args(args), input, listen::OFTEN, readable_line, hear)?;
        Ok(status.code())
    }

    /// What a site that goes kept for its builds.
    fn forget_builds(&self, id: u64) -> Result<()> {
        build::forget(build::DIR.as_ref(), id)
    }

    /// The room of the file system with this folder.
    fn room(&self, folder: &str) -> Result<Room> {
        let folder = std::ffi::CString::new(folder)?;
        // SAFETY: the path ends with a zero, and the numbers are read only after a success.
        let numbers = unsafe {
            let mut numbers: libc::statvfs = std::mem::zeroed();
            ensure!(
                libc::statvfs(folder.as_ptr(), &raw mut numbers) == 0,
                std::io::Error::last_os_error()
            );
            numbers
        };
        #[allow(clippy::unnecessary_cast, reason = "macOS has other types")]
        Ok(Room {
            size: numbers.f_blocks as u64 * numbers.f_frsize as u64,
            free: numbers.f_bavail as u64 * numbers.f_frsize as u64,
            // Some file systems have no limit, and say 0.
            files: (numbers.f_files > 0).then_some(numbers.f_favail as u64),
        })
    }

    /// What a program prints, when it is short. [`Host::run`] keeps all of it in memory, however much comes.
    fn short(&self, program: &str, args: &[&str], most: u64) -> Result<String> {
        short(Command::new(program).args(args), most)
    }

    /// Whether a program ended well, and its errors.
    fn outcome(&self, program: &str, args: &[&str]) -> Result<(bool, String)> {
        outcome(Command::new(program).args(args))
    }
}

pub fn short(command: &mut Command, most: u64) -> Result<String> {
    let program = command.get_program().display().to_string();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .with_context(|| format!("starting {program}"))?;
    let mut said = Vec::new();
    let read = match child.stdout.take() {
        Some(pipe) => pipe.take(most + 1).read_to_end(&mut said),
        None => Ok(0),
    };
    let too_much = said.len() as u64 > most;
    if too_much || read.is_err() {
        // It can have ended by itself.
        let _ = child.kill();
    }
    let status = child.wait()?;
    read?;
    ensure!(!too_much, "{program} gave more than {most} bytes");
    let args: Vec<_> = command.get_args().map(OsStr::to_string_lossy).collect();
    ensure!(status.success(), "{program} {} failed ({status})", args.join(" "));
    Ok(String::from_utf8_lossy(&said).into_owned())
}

fn outcome(command: &mut Command) -> Result<(bool, String)> {
    let output = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .with_context(|| format!("starting {}", command.get_program().display()))?;
    Ok((
        output.status.success(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

/// See [`Host::room`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Room {
    /// Bytes in all.
    pub size: u64,
    /// Bytes that a program without special rights can still write.
    pub free: u64,
    /// How many files can still be made, where that has a limit.
    pub files: Option<u64>,
}

pub struct System;

/// What a database client that failed says about its statements. `NotConnected`: none reached the server.
/// `ConnectionAborted`: the server can still be carrying one out. `None`: the server refused one.
fn client_failure(args: &[&str], code: Option<i32>, stderr: &str) -> Option<ErrorKind> {
    let postgres = args.contains(&"/usr/bin/psql");
    if !postgres && !args.contains(&"/usr/bin/mysql") && !args.contains(&"/usr/bin/mariadb") {
        return None;
    }
    match code {
        // `runuser` and `timeout` could not start the client.
        Some(126 | 127) => return Some(ErrorKind::NotConnected),
        None | Some(124 | 128..) => return Some(ErrorKind::ConnectionAborted),
        _ => {}
    }
    if postgres {
        let refused = |line: &str| line.starts_with("psql: error: connection to server") && line.contains(" failed: ");
        return (code == Some(2)).then(|| {
            if stderr.lines().any(refused) {
                ErrorKind::NotConnected
            } else {
                ErrorKind::ConnectionAborted
            }
        });
    }
    let errors = || {
        stderr
            .lines()
            .filter_map(|line| Some((line, line.strip_prefix("ERROR ")?.split_whitespace().next()?)))
    };
    if errors().any(|(_, number)| matches!(number, "2006" | "2013" | "2055")) {
        return Some(ErrorKind::ConnectionAborted);
    }
    match errors().next() {
        // With the number of a line it is a second try, after a statement.
        Some((line, "2002" | "2003")) if line.contains(" at line ") => Some(ErrorKind::ConnectionAborted),
        Some((_, "2002" | "2003")) => Some(ErrorKind::NotConnected),
        _ => None,
    }
}

impl Host for System {
    fn keep(&self, path: &str) -> Result<()> {
        keep(path)
    }

    fn put_back(&self, path: &str, old: &str) -> Result<bool> {
        put_back(path, old)
    }

    fn forget(&self, path: &str) -> Result<()> {
        remove(&kept(path)?)
    }

    fn entries(&self) -> Result<Vec<(String, Result<Record>)>> {
        if self.exists(registry::DIR)? {
            registry::entries(registry::DIR.as_ref(), read)
        } else {
            Ok(Vec::new())
        }
    }

    fn run(&self, program: &str, args: &[&str], input: &[u8], allowed: &[i32]) -> Result<String> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(if input.is_empty() {
                Stdio::inherit()
            } else {
                Stdio::piped()
            })
            .spawn()
            .with_context(|| format!("starting {program}"))?;
        if let Some(mut pipe) = child.stdin.take() {
            pipe.write_all(input)?;
        }
        let out = child.wait_with_output()?;
        let accepted = out.status.code().is_some_and(|s| allowed.contains(&s));
        let failure = || format!("{program} {} failed ({})", args.join(" "), out.status);
        if !out.status.success() && !input.is_empty() {
            // Only relay the fixed ownership errors. psql can quote a failed statement.
            let error = String::from_utf8_lossy(&out.stderr);
            if let Some(line) = error.lines().find(|line| line.contains("Sokmo did not make it")) {
                bail!(ForeignDatabase(foreign_role(line)));
            }
            ensure!(
                !error.contains("another owner"),
                ForeignDatabase("The PostgreSQL database has another owner.".into())
            );
            ensure!(!error.contains(LOCKED), "PostgreSQL gave up {LOCKED}.");
            if let Some(kind) = client_failure(args, out.status.code(), &error).filter(|_| !accepted) {
                return Err(std::io::Error::new(kind, failure()).into());
            }
        }
        ensure!(accepted, failure());
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

pub fn metadata(path: &str) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// What [`Host::owner`] says.
#[derive(Clone, Copy, Debug)]
pub struct Owner {
    pub uid: u32,
    pub gid: u32,
    pub mode: u32,
    pub changed: i64,
}

/// The check and the reading use one open file, so a link that appears in between leads nowhere. A pipe
/// does not stop it, and a file of anybody else is refused.
fn read_from_home(path: &str, uid: u32, most: u64) -> Result<Option<String>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path);
    let file = match file {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        file => file?,
    };
    let m = file.metadata()?;
    ensure!(m.is_file() && (m.uid() == uid || m.uid() == 0), "Unsafe file {path}");
    let mut data = Vec::new();
    file.take(most).read_to_end(&mut data)?;
    Ok(Some(String::from_utf8_lossy(&data).into_owned()))
}

pub fn read(path: &str) -> Result<Option<String>> {
    Ok(match is_ours(path)? {
        true => Some(fs::read_to_string(path)?),
        false => None,
    })
}

fn start_of(path: &str, most: u64) -> Result<String> {
    let mut data = Vec::new();
    File::open(path)?.take(most).read_to_end(&mut data)?;
    Ok(String::from_utf8_lossy(&data).into_owned())
}

/// Whether a file is there. One that somebody else could change is an error.
fn is_ours(path: &str) -> Result<bool> {
    let Some(m) = metadata(path)? else { return Ok(false) };
    ensure!(
        m.is_file() && m.uid() == 0 && m.mode() & 0o022 == 0 && m.nlink() == 1,
        "Unsafe file {path}"
    );
    if path.ends_with(".json") && Path::new(path).parent() == Some(Path::new(registry::DIR)) {
        ensure!(m.mode() & 0o7777 == 0o600, "Unsafe file {path}");
    }
    Ok(true)
}

/// How the name of a file begins while it is written.
fn unfinished(path: &Path) -> Result<String> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("missing name")?;
    Ok(format!(".tmp-{name}~"))
}

const COPY: &str = "before";

/// The copy of a file while it changes. The next change of the file replaces one that a killed agent left. Caddy,
/// nginx, sshd and systemd read their folders by the ending of a name, and none has this one.
fn kept(path: &str) -> Result<String> {
    let name = unfinished(Path::new(path))?;
    let kept = Path::new(path).with_file_name(format!("{name}{COPY}"));
    Ok(kept.to_str().context("Invalid path")?.to_owned())
}

fn keep(path: &str) -> Result<()> {
    let (kept, now) = (kept(path)?, fs::metadata(path)?);
    replace(&kept, &fs::read(path)?, now.mode() & 0o7777)?;
    // A person may have given it to the group of the program that reads it.
    std::os::unix::fs::chown(&kept, None, Some(now.gid()))?;
    Ok(())
}

fn put_back(path: &str, old: &str) -> Result<bool> {
    let kept = kept(path)?;
    if metadata(&kept)?.is_none() || fs::read(&kept)? != old.as_bytes() {
        return Ok(false);
    }
    fs::rename(kept, path)?;
    File::open(Path::new(path).parent().context("missing parent")?)?.sync_all()?;
    Ok(true)
}

/// Removes what a killed agent left while it wrote this file.
fn clear(path: &Path, age: Duration) -> Result<()> {
    let Some(dir) = path.parent().filter(|dir| dir.is_dir()) else {
        return Ok(());
    };
    let prefix = unfinished(path)?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_name().to_str().is_some_and(|name| name.starts_with(&prefix)) {
            continue;
        }
        // Another agent may just have finished it.
        let Ok(about) = entry.metadata() else { continue };
        // The copy of a change that still runs stays, also when the change takes the file away.
        let copy = entry.file_name().to_str() == Some(&format!("{prefix}{COPY}"));
        let age = if copy { registry::UNFINISHED } else { age };
        if about.is_file() && about.modified()?.elapsed().unwrap_or_default() >= age {
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(())
}

pub fn replace(path: impl AsRef<Path>, bytes: &[u8], mode: u32) -> Result<()> {
    let path = path.as_ref();
    let dir = path.parent().context("missing parent")?;
    clear(path, registry::UNFINISHED)?;
    let mut temp = tempfile::Builder::new().prefix(&unfinished(path)?).tempfile_in(dir)?;
    temp.write_all(bytes)?;
    temp.as_file().set_permissions(Permissions::from_mode(mode))?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    File::open(dir)?.sync_all()?;
    Ok(())
}

fn in_text(name: &OsStr) -> String {
    match name.to_str() {
        Some(name) => name.to_owned(),
        None => name.as_encoded_bytes().escape_ascii().to_string(),
    }
}

fn names(folder: &str) -> Result<Vec<OsString>> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(|| folder.to_owned()),
    };
    let mut names = Vec::new();
    for entry in entries {
        names.push(entry?.file_name());
    }
    names.sort();
    Ok(names)
}

pub(crate) fn link(host: &(impl Host + ?Sized), folder: &str, links: &BTreeMap<String, String>) -> Result<()> {
    let path = Path::new(folder);
    let parents = path.ancestors().skip(1).take(2);
    if links.is_empty() {
        for name in names(folder)? {
            fs::remove_file(path.join(name))?;
        }
        if metadata(folder)?.is_some() {
            fs::remove_dir(path)?;
        }
        for parent in parents {
            // It stays while it has something else.
            let _ = fs::remove_dir(parent);
        }
        return Ok(());
    }
    let mut folders: Vec<_> = parents.chain([path]).collect();
    folders.sort();
    for folder in folders {
        let name = folder.to_str().context("Invalid folder")?;
        if metadata(name)?.is_none() {
            fs::create_dir(folder)?;
            // Every site reads its own, whatever the umask is.
            fs::set_permissions(folder, Permissions::from_mode(0o755))?;
        }
        host.check_directory(name)?;
    }
    for name in names(folder)? {
        let path = path.join(&name);
        let leads = fs::read_link(&path).ok();
        let wanted = name.to_str().and_then(|name| links.get(name));
        if leads.as_deref() != wanted.map(Path::new) {
            fs::remove_file(path)?;
        }
    }
    for (name, target) in links {
        let path = path.join(name);
        if fs::symlink_metadata(&path).is_err() {
            std::os::unix::fs::symlink(target, path)?;
        }
    }
    Ok(())
}

/// A lock on a file. It ends when this is dropped, also when the process is killed.
#[must_use]
pub struct Lock(File);

impl Drop for Lock {
    /// Closing the file is not enough: a program that starts at this moment holds a copy of it, and
    /// the lock with it, until it runs.
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// For a command that can wait long for systemd: it keeps this lock of its one site, and lets go of
/// [`site_locks`] meanwhile, so that no other site waits. Taken before those. Whoever has those only
/// tries it.
pub fn own_lock(host: &impl Host, id: u64) -> Result<Lock> {
    lock(own_path(host, id))
}

pub fn try_own_lock(host: &impl Host, id: u64) -> Result<Option<Lock>> {
    try_lock(own_path(host, id))
}

fn own_path(host: &impl Host, id: u64) -> PathBuf {
    host.lock_dir().join(format!("sokmo-site-{id}.lock"))
}

const AGENT_LOCK: &str = "sokmo-agent.lock";
const CONFIGURE_LOCK: &str = "sokmo-configure.lock";

/// Every command that changes a site takes both. `configure` takes only the second, because the
/// bootstrap holds the first across apt and its postinst.
pub fn site_locks(host: &impl Host) -> Result<(Lock, Lock)> {
    let dir = host.lock_dir();
    Ok((lock(dir.join(AGENT_LOCK))?, configure_lock(host)?))
}

/// For a command that dpkg runs: whoever has the locks can be waiting for this very dpkg.
pub fn try_site_locks(host: &impl Host) -> Result<Option<(Lock, Lock)>> {
    let take = |name: &str| try_lock(host.lock_dir().join(name));
    let Some(agent) = take(AGENT_LOCK)? else {
        return Ok(None);
    };
    Ok(take(CONFIGURE_LOCK)?.map(|configure| (agent, configure)))
}

pub fn configure_lock(host: &impl Host) -> Result<Lock> {
    lock(host.lock_dir().join(CONFIGURE_LOCK))
}

/// Waits for the lock.
pub fn lock(path: impl AsRef<Path>) -> Result<Lock> {
    let file = lock_file(path)?;
    file.lock()?;
    Ok(Lock(file))
}

/// `None` when another process holds the lock.
pub fn try_lock(path: impl AsRef<Path>) -> Result<Option<Lock>> {
    let file = lock_file(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Lock(file))),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

fn lock_file(path: impl AsRef<Path>) -> Result<File> {
    Ok(OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?)
}

pub fn remove(path: &str) -> Result<()> {
    if metadata(path)?.is_some() {
        fs::remove_file(path)?;
    }
    clear(Path::new(path), Duration::ZERO)
}

pub fn private_dir(path: &str) -> Result<()> {
    if metadata(path)?.is_none() {
        fs::create_dir(path)?;
    }
    let m = fs::symlink_metadata(path)?;
    ensure!(
        m.is_dir() && m.uid() == 0 && m.mode() & 0o022 == 0,
        "Unsafe registry directory {path}"
    );
    if m.mode() & 0o7777 != 0o700 {
        fs::set_permissions(path, Permissions::from_mode(0o700))?;
    }
    Ok(())
}

pub fn account(
    host: &impl Host,
    user: &str,
    expected: Option<u32>,
    pending: Option<&sokmo_engine::agent::SiteSpec>,
    applying: bool,
) -> Result<(u32, u32)> {
    let home = format!("/home/{user}");
    let mut entry = host.run("/usr/bin/getent", &["passwd", user], &[], &[0, 2])?;
    let mut creating = false;
    let comment = pending.map(|spec| format!("sokmo-{}", spec.owner)).unwrap_or_default();
    if let Some(spec) = pending {
        let owner = &spec.owner;
        let path = format!("{}/{user}.pending", crate::registry::DIR);
        if entry.is_empty() {
            ensure!(
                host.run("/usr/bin/getent", &["group", user], &[], &[0, 2])?.is_empty(),
                "Unix group {user} already exists"
            );
        }
        match host.config(&path)? {
            Some(mark) => ensure!(mark == *owner, "Site identity changed"),
            None => {
                ensure!(entry.is_empty(), "Unmanaged user {user}");
                ensure!(metadata(&home)?.is_none(), "Unmanaged home {home}");
                // The account can exist before the registry entry if useradd or the guard is interrupted.
                let mut spec = spec.clone();
                // An older agent has to read it.
                spec.arrival = None;
                spec.horizon = false;
                host.save(&crate::registry::creating(spec.id), &serde_json::to_vec(&spec)?)?;
                host.save(&path, owner.as_bytes())?;
            }
        }
        creating = true;
        if entry.is_empty() {
            ensure!(metadata(&home)?.is_none(), "Unmanaged home {home}");
            host.exec(
                "/usr/sbin/useradd",
                &[
                    "-M",
                    "-U",
                    "-d",
                    &home,
                    "-s",
                    "/usr/sbin/nologin",
                    "-p",
                    "*",
                    "-c",
                    &comment,
                    user,
                ],
            )?;
            entry = host.exec("/usr/bin/getent", &["passwd", user])?;
        }
    } else {
        ensure!(expected.is_some(), "Unmanaged user {user}");
        ensure!(!entry.is_empty(), "Missing registered account or unmanaged home {home}");
    }
    let fields: Vec<_> = entry.trim_end().split(':').collect();
    ensure!(
        fields.len() == 7
            && fields[0] == user
            && fields[5] == home
            // bash only while developer keys are granted (`site keys`).
            && matches!(fields[6], "/usr/sbin/nologin" | "/bin/bash"),
        "Unsafe account {user}"
    );
    let uid: u32 = fields[2].parse()?;
    let gid: u32 = fields[3].parse()?;
    ensure!(
        uid != 0 && gid != 0 && expected.is_none_or(|id| id == uid),
        "UID mismatch for {user}"
    );
    ensure!(!creating || fields[4] == comment, "Unmanaged user {user}");
    let group = host.exec("/usr/bin/getent", &["group", fields[3]])?;
    let members: Vec<_> = group.trim_end().split(':').collect();
    ensure!(
        members.len() == 4 && members[0] == user && (members[3].is_empty() || members[3] == user),
        "Expected a private group for {user}"
    );
    let passwd = host.exec("/usr/bin/getent", &["passwd"])?;
    for line in passwd.lines() {
        let other: Vec<_> = line.split(':').collect();
        ensure!(
            other.len() == 7 && (other[0] == user || (other[2] != fields[2] && other[3] != fields[3])),
            "Shared UID or group for {user}"
        );
    }
    let groups = host.exec("/usr/bin/id", &["-nG", user])?;
    ensure!(
        site_groups(&groups, user) || (applying && groups.trim() == user),
        "Unexpected group memberships for {user}"
    );
    host.check_home(&home, uid, gid, creating)?;
    Ok((uid, gid))
}

fn site_groups(groups: &str, user: &str) -> bool {
    let groups = groups.trim();
    groups == format!("{user} sokmo-sites") || groups == format!("sokmo-sites {user}")
}

pub fn grant_access(host: &impl Host, user: &str) -> Result<()> {
    if host.exec("/usr/bin/id", &["-nG", user])?.trim() == user {
        host.exec("/usr/sbin/usermod", &["-aG", "sokmo-sites", user])?;
    }
    ensure!(
        site_groups(&host.exec("/usr/bin/id", &["-nG", user])?, user),
        "Unexpected group memberships for {user}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use tempfile::NamedTempFile;

    use super::*;

    #[test]
    fn only_the_start_of_a_large_file_is_read() {
        let mut file = NamedTempFile::new().unwrap();
        file.write_all(b"here=no\xff\n").unwrap();
        file.as_file().set_len(64 * 1024 * 1024).unwrap();
        let path = file.path().to_str().unwrap();
        // Not the texts: a failure would print all of them.
        assert_eq!(start_of(path, 7).unwrap().len(), 7);
        assert!(start_of(path, 8).unwrap() == "here=no\u{fffd}");
    }

    #[test]
    fn a_name_that_is_no_utf_8_counts_too() {
        use std::os::unix::ffi::OsStrExt;

        let dir = tempfile::tempdir().unwrap();
        let name = std::ffi::OsStr::from_bytes(b"caf\xe9.sql");
        assert_eq!(in_text(name), "caf\\xe9.sql");
        assert_eq!(in_text("caf\u{e9}.sql".as_ref()), "caf\u{e9}.sql");
        if fs::write(dir.path().join(name), "").is_err() {
            eprintln!("skipped: macOS refuses such a name");
            return;
        }
        assert_eq!(System.names(dir.path().to_str().unwrap()).unwrap(), ["caf\\xe9.sql"]);
    }

    #[test]
    fn failed_grant_keeps_only_the_ownership_refusal_from_postgres() {
        for (said, expected) in [
            (
                "A PostgreSQL role named shop already exists and Sokmo did not make it for this site",
                "A PostgreSQL role already exists for another site. It is named shop.",
            ),
            (
                "A PostgreSQL database named shop already exists with another owner",
                "The PostgreSQL database has another owner.",
            ),
        ] {
            let input = format!("ERROR: {said}\nquoted statement");
            let error = System
                .run("/bin/sh", &["-c", "cat >&2; exit 3"], input.as_bytes(), &[0])
                .unwrap_err();
            assert!(error.is::<ForeignDatabase>());
            assert_eq!(error.to_string(), expected);
            assert!(!format!("{error:?}").contains("quoted statement"));
        }
    }

    #[test]
    fn failed_grant_distinguishes_a_lost_client_from_a_rejected_statement() {
        const LOST: Option<ErrorKind> = Some(ErrorKind::ConnectionAborted);
        const NEVER: Option<ErrorKind> = Some(ErrorKind::NotConnected);
        let socket = "connection to server on socket \"/var/run/postgresql/.s.PGSQL.5432\" failed: No such file";
        for (client, exit, message, kind) in [
            ("psql", 2, "psql:<stdin>:4: error: connection to server was lost", LOST),
            ("psql", 2, &format!("psql: error: {socket}"), NEVER),
            ("psql", 3, "ERROR: rejected", None),
            ("psql", 127, "runuser: failed to execute /usr/bin/psql", NEVER),
            ("mysql", 124, "", LOST),
            ("mysql", 127, "timeout: failed to run command", NEVER),
            ("mysql", 1, "ERROR 2013 (HY000) at line 3: Lost connection", LOST),
            ("mariadb", 1, "ERROR 2006 (HY000) at line 3: Gone", LOST),
            ("mariadb", 1, "ERROR 2002 (HY000) at line 3: Cannot connect", LOST),
            ("mariadb", 1, "ERROR 2002 (HY000): Cannot connect", NEVER),
            ("mariadb", 1, "ERROR 1006 (HY000) at line 3: Rejected", None),
        ] {
            let script = format!("cat >/dev/null; echo '{message}' >&2; exit {exit}");
            let error = System
                .run(
                    "/bin/sh",
                    &["-c", &script, &format!("/usr/bin/{client}")],
                    b"SELECT 1",
                    &[0],
                )
                .unwrap_err();
            let found = error.downcast_ref::<std::io::Error>().map(std::io::Error::kind);
            assert_eq!(found, kind, "{client} {exit} {message}");
        }
    }

    #[test]
    fn a_locked_table_is_told_without_what_psql_quotes() {
        let failed = |words: &str| {
            let script = format!("cat >/dev/null; echo 'ERROR: {words}, secret' >&2; exit 3");
            let error = System.run("/bin/sh", &["-c", &script], b"SELECT 1", &[0]);
            error.unwrap_err().to_string()
        };
        let told = failed("canceling statement due to lock timeout");
        assert!(told.contains(LOCKED) && !told.contains("secret"), "{told}");
        assert!(!failed("no such table").contains(LOCKED));
    }

    #[test]
    fn a_role_of_somebody_else_is_named_and_nothing_else_is_told() {
        let sql = sokmo_engine::database::unused_role_sql("shop").unwrap();
        let line = sql.lines().find(|line| line.contains("RAISE EXCEPTION")).unwrap();
        assert_eq!(
            foreign_role(line),
            "A PostgreSQL role already exists for another site. It is named shop."
        );
        assert_eq!(
            foreign_role("ERROR: A role named 'x;secret exists and Sokmo did not make it"),
            "A PostgreSQL role already exists for another site."
        );
    }

    #[test]
    fn a_file_that_was_cut_off_goes_with_the_next_write_or_the_removal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shop.service");
        let names = || {
            let mut names: Vec<_> = fs::read_dir(dir.path())
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        };
        let left = dir.path().join(".tmp-shop.service~a1b2c3");
        let other = dir.path().join(".tmp-shop.service.d~a1b2c3");
        for file in [&left, &other] {
            fs::write(file, "half").unwrap();
        }
        // It can belong to an agent that writes at this moment.
        replace(&path, b"one", 0o644).unwrap();
        assert!(left.exists());
        let old = std::time::SystemTime::now() - registry::UNFINISHED * 2;
        File::options()
            .write(true)
            .open(&left)
            .unwrap()
            .set_modified(old)
            .unwrap();
        replace(&path, b"two", 0o644).unwrap();
        assert_eq!(names(), [".tmp-shop.service.d~a1b2c3", "shop.service"]);
        fs::write(&left, "half").unwrap();
        remove(path.to_str().unwrap()).unwrap();
        assert_eq!(names(), [".tmp-shop.service.d~a1b2c3"]);
    }

    #[test]
    fn the_copy_of_a_file_goes_back_with_its_mode_and_only_when_it_is_the_right_one() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("shop.caddy");
        let path = file.to_str().unwrap();
        let count = || fs::read_dir(dir.path()).unwrap().count();
        replace(path, b"old", 0o600).unwrap();
        keep(path).unwrap();
        replace(path, b"new", 0o644).unwrap();
        assert!(!put_back(path, "other").unwrap());
        assert_eq!(fs::read(path).unwrap(), b"new");
        assert!(put_back(path, "old").unwrap());
        assert_eq!(fs::read(path).unwrap(), b"old");
        assert_eq!(fs::metadata(path).unwrap().mode() & 0o7777, 0o600);
        assert_eq!(count(), 1);
        assert!(!put_back(path, "old").unwrap(), "it is there only once");

        // The change can also take the file away. The agent asks for all of this through its host.
        System.keep(path).unwrap();
        remove(path).unwrap();
        assert!(System.put_back(path, "old").unwrap());
        System.keep(path).unwrap();
        assert_eq!(count(), 2);
        System.forget(path).unwrap();
        assert_eq!(count(), 1);

        // A killed agent left this one.
        keep(path).unwrap();
        assert!(!kept(path).unwrap().ends_with(".caddy"));
        let old = std::time::SystemTime::now() - registry::UNFINISHED * 2;
        let left = File::options().write(true).open(kept(path).unwrap()).unwrap();
        left.set_modified(old).unwrap();
        replace(path, b"next", 0o644).unwrap();
        assert_eq!(count(), 1);
    }

    /// Checks no owner, because a test does not run as root.
    struct Anyone;

    impl Host for Anyone {
        fn run(&self, _: &str, _: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            Ok(String::new())
        }
        fn check_directory(&self, _: &str) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_program_that_prints_without_end_is_stopped_at_the_limit() {
        let short = |script: &str| Anyone.short("/bin/sh", &["-c", script], 1000);
        assert_eq!(short("printf 2.11.4").unwrap(), "2.11.4");
        assert_eq!(short("printf %1000s x").unwrap().len(), 1000);
        let error = short("exec yes").unwrap_err().to_string();
        assert!(error.contains("more than 1000 bytes"), "{error}");
        assert!(short("printf %1001s x").is_err());
        assert!(short("exit 22").unwrap_err().to_string().contains("22"));
    }

    #[test]
    fn a_folder_of_links_has_exactly_these_and_goes_without_any() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("php.d/shop/8.5-1");
        let other = dir.path().join("php.d/shop/8.5-2");
        let [folder, other] = [&folder, &other].map(|path| path.to_str().unwrap().to_owned());
        let links = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs
                .iter()
                .map(|(name, target)| (name.to_string(), target.to_string()))
                .collect()
        };
        assert!(Anyone.names(&folder).unwrap().is_empty());
        Anyone
            .link(
                &folder,
                &links(&[("20-gmp.ini", "/a/gmp.ini"), ("20-soap.ini", "/a/soap.ini")]),
            )
            .unwrap();
        assert_eq!(Anyone.names(&folder).unwrap(), ["20-gmp.ini", "20-soap.ini"]);
        // One leads elsewhere, one is a file, and one is too many.
        fs::write(format!("{folder}/20-yaml.ini"), "extension=evil.so").unwrap();
        let next = links(&[("20-gmp.ini", "/b/gmp.ini"), ("20-yaml.ini", "/a/yaml.ini")]);
        for _ in 0..2 {
            Anyone.link(&folder, &next).unwrap();
            assert_eq!(Anyone.names(&folder).unwrap(), ["20-gmp.ini", "20-yaml.ini"]);
            for (name, target) in &next {
                assert_eq!(fs::read_link(format!("{folder}/{name}")).unwrap(), Path::new(target));
            }
        }
        assert_eq!(fs::metadata(&folder).unwrap().mode() & 0o777, 0o755);
        Anyone.link(&other, &next).unwrap();
        Anyone.link(&folder, &links(&[])).unwrap();
        assert_eq!(
            Anyone.names(&format!("{}/php.d/shop", dir.path().display())).unwrap(),
            ["8.5-2"]
        );
        Anyone.link(&other, &links(&[])).unwrap();
        Anyone.link(&other, &links(&[])).unwrap();
        assert!(Anyone.names(dir.path().to_str().unwrap()).unwrap().is_empty());
    }

    #[test]
    fn a_lock_ends_although_a_program_still_holds_a_copy_of_its_file() {
        let file = NamedTempFile::new().unwrap();
        let held = lock(file.path()).unwrap();
        assert!(try_lock(file.path()).unwrap().is_none());
        let copy = held.0.try_clone().unwrap();
        drop(held);
        assert!(try_lock(file.path()).unwrap().is_some());
        drop(copy);
    }
}
