//! Server-wide settings the agent depends on, and its own updates.
//!
//! `configure` is the one place that writes them. The package's postinst runs it after every
//! install or upgrade, and the agent bootstrap runs it too, so a new agent version always brings
//! the settings it needs, on every server, without anyone running a script by hand.

use anyhow::{Context, Result, bail, ensure};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::process::Command;
use std::time::{Duration, Instant};

use crate::host::{Host, System, metadata, read, remove, replace, try_own_lock};
use crate::{SYSTEMCTL, account, enable_site, php, postgres, registry, usage};
use sokmo_engine::database::ownership_sql;
use sokmo_engine::job::JobProblem;
use sokmo_engine::provision::ProvisionRole;
use sokmo_engine::{Arrival, SiteFile, SiteFiles, WebServer};

mod database_certificates;
mod files;
mod guard;
pub(crate) mod loading;
pub(crate) mod mysql_config;
pub(crate) mod postgres_config;
pub(crate) mod reboots;
pub(crate) mod restart;
pub(crate) mod start_again;
mod tuning;
pub use files::change;
use files::forget;
pub(crate) use files::install_files;
pub use guard::guard;
use loading::change_and_load;
pub use postgres_config::{peer, pending, restart};
pub(crate) use tuning::Tuning;

/// sshd reads the agent's and site users' keys only from root-owned files.
pub const SSHD_CONF_PATH: &str = "/etc/ssh/sshd_config.d/90-sokmo.conf";
/// The name earlier bootstraps wrote; removed once the new file is in place.
const LEGACY_SSHD_CONF: &str = "/etc/ssh/sshd_config.d/90-sokmo-agent.conf";
pub const SSHD_CONF: &str = "# Managed by the sokmo-agent package; it is rewritten on every update.
# The agent and site users log in only with keys in root-owned files, never
# with a file in their own home that a site could write.
Match User sokmo
    AuthorizedKeysFile /etc/ssh/sokmo/authorized_keys/%u
Match Group sokmo-sites
    AllowTcpForwarding local
    PermitOpen 127.0.0.1:5432
    PermitListen none
    AllowStreamLocalForwarding no
    AuthorizedKeysFile /etc/ssh/sokmo/authorized_keys/%u
Match all
";

pub const SUDOERS_PATH: &str = "/etc/sudoers.d/sokmo";
/// The agent may run the agent as root and dash as a site user, with nothing from its
/// environment. Nothing else.
pub const SUDOERS: &str = "Defaults:sokmo env_reset, !setenv
sokmo ALL=(root) NOPASSWD: NOSETENV: /usr/sbin/sokmo-agent
sokmo ALL=(%sokmo-sites) NOPASSWD: NOSETENV: /usr/bin/dash
";

/// Where apt finds Sokmo's repository; the key is installed by the bootstrap after it checked its
/// fingerprint.
const APT_SOURCE_PATH: &str = "/etc/apt/sources.list.d/sokmo.list";
pub const APT_SOURCE: &str =
    "deb [signed-by=/usr/share/keyrings/sokmo-archive-keyring.gpg] https://apt.sokmo.io stable main\n";
/// Sokmo's repository may supply sokmo-agent and nothing else, and sokmo-agent may come from
/// nowhere else, whatever version another repository offers. Stanzas for one package are matched
/// before `Package: *`, the first match first.
const APT_PIN_PATH: &str = "/etc/apt/preferences.d/sokmo";
pub const APT_PIN: &str = "Package: sokmo-agent
Pin: origin apt.sokmo.io
Pin-Priority: 500

Package: sokmo-agent
Pin: version *
Pin-Priority: -1

Package: *
Pin: origin apt.sokmo.io
Pin-Priority: -1
";
/// unattended-upgrades installs new agent versions within a day.
const APT_UPGRADES_PATH: &str = "/etc/apt/apt.conf.d/52sokmo-unattended-upgrades";
pub const APT_UPGRADES: &str = "// Sokmo: keep sokmo-agent current. Only this origin is added here.
Unattended-Upgrade::Origins-Pattern { \"origin=Sokmo,codename=stable\"; };
";

/// How long an update of the agent waits while another program works with packages.
const APT_WAIT: Duration = Duration::from_secs(120);

/// Only required security settings gate the configured stamp.
pub const CONFIGURED_STAMP: &str = "/var/lib/sokmo/configured";

/// Whether security setup finished for this agent version.
pub fn configured(host: &impl Host) -> bool {
    stamped(host) && guard::installed(host).unwrap_or(false)
}

fn stamped(host: &impl Host) -> bool {
    host.config(CONFIGURED_STAMP)
        .ok()
        .flatten()
        .is_some_and(|stamp| stamp.trim() == env!("CARGO_PKG_VERSION"))
}

/// Where the agent lived before it was a package.
const LEGACY_HELPER: &str = "/usr/local/sbin/sokmo-helper";

fn run(program: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(program)
        .args(args)
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .output()
        .with_context(|| format!("cannot run {program}"))?;
    ensure!(
        output.status.success(),
        "{program} {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// A root-owned directory that only root may write to, created if missing.
fn root_dir(path: &str) -> Result<()> {
    if metadata(path)?.is_none() {
        fs::create_dir(path).with_context(|| path.to_owned())?;
    }
    let m = fs::symlink_metadata(path)?;
    ensure!(m.is_dir() && m.uid() == 0, "{path} is not a root-owned directory");
    if m.mode() & 0o7777 != 0o755 {
        fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    }
    Ok(())
}

pub fn role(host: &impl Host) -> Result<ProvisionRole> {
    match host.config("/var/lib/sokmo/role.json")? {
        Some(json) => Ok(serde_json::from_str(&json)?),
        None => Ok(ProvisionRole::AppDatabase),
    }
}

/// Every server without this file has Caddy. An agent that does not know the name leaves the web server
/// and the sites alone.
pub fn web_server(host: &impl Host) -> Result<WebServer> {
    match host.config("/var/lib/sokmo/web_server.json")? {
        Some(json) => serde_json::from_str(&json).context("Unknown web server"),
        None => Ok(WebServer::Caddy),
    }
}

/// Reconcile server settings and every registered site after installation or upgrade.
pub fn configure() -> Result<()> {
    let _lock = crate::host::configure_lock(&System)?;
    crate::host::private_dir("/var/lib/sokmo")?;
    let role = role(&System)?;
    if let Err(error) = security(role) {
        remove(CONFIGURED_STAMP)?;
        return Err(error);
    }
    let sites = if role == ProvisionRole::Database {
        Ok((Vec::new(), None))
    } else {
        registry::check_parents().and_then(|()| Ok((registry::load()?, registry::panel_port()?)))
    };
    configure_server(&System, role, sites);
    println!("sokmo-agent {} is configured", env!("CARGO_PKG_VERSION"));
    Ok(())
}

fn security(role: ProvisionRole) -> Result<()> {
    root_dir("/etc/ssh/sokmo")?;
    root_dir("/etc/ssh/sokmo/authorized_keys")?;

    for (path, contents) in [
        (APT_SOURCE_PATH, APT_SOURCE),
        (APT_PIN_PATH, APT_PIN),
        (APT_UPGRADES_PATH, APT_UPGRADES),
    ] {
        if read(path)?.as_deref() != Some(contents) {
            replace(path, contents.as_bytes(), 0o644)?;
            println!("Updated {path}");
        }
    }

    ssh(&System)?;

    // The sudoers rule names the agent, so it exists only once the agent account does.
    let agent = Command::new("/usr/bin/getent")
        .args(["passwd", "sokmo"])
        .output()
        .is_ok_and(|output| output.status.success());
    if agent && read(SUDOERS_PATH)?.as_deref() != Some(SUDOERS) {
        let staged = "/etc/sudoers.d/.sokmo.new";
        replace(staged, SUDOERS.as_bytes(), 0o440)?;
        if let Err(error) = run("/usr/sbin/visudo", &["-c", "-f", staged]) {
            remove(staged)?;
            return Err(error);
        }
        fs::rename(staged, SUDOERS_PATH)?;
        println!("Updated {SUDOERS_PATH}");
    }

    if let Some(m) = metadata(LEGACY_HELPER)?
        && m.is_file()
    {
        remove(LEGACY_HELPER)?;
        println!("Removed {LEGACY_HELPER}");
    }

    crate::host::private_dir(registry::DIR)?;
    restrict(&System, role)
}

/// The firewall and the sign-in to the databases, for all sites at once. They need to know who each site is, and
/// nothing else of its record.
fn restrict(host: &impl Host, role: ProvisionRole) -> Result<()> {
    let records = registry::registrations(host, None)?;
    ensure!(
        records.is_empty() || role != ProvisionRole::Database,
        "Database servers cannot host sites"
    );
    if role.needs("postgresql") {
        peer(host, &records)?;
    }
    guard(host, &records)?;
    if !stamped(host) {
        host.save(CONFIGURED_STAMP, format!("{}\n", env!("CARGO_PKG_VERSION")).as_bytes())?;
    }
    Ok(())
}

/// Upgrades sokmo-agent from apt.sokmo.io. The pin lets that repository supply sokmo-agent alone.
/// The new package's postinst runs `configure`.
pub fn update() -> Result<()> {
    update_packages(&System, |step, args| apt(php::APT_GET, step, args, APT_WAIT))?;
    let version = run("/usr/bin/dpkg-query", &["-W", "-f", "${Version}", "sokmo-agent"])?;
    println!("sokmo-agent {version}");
    Ok(())
}

pub(crate) fn update_packages(host: &impl Host, apt: impl Fn(&str, &[&str]) -> Result<()>) -> Result<()> {
    apt(
        "update",
        &[
            "-o",
            "Dir::Etc::sourcelist=sources.list.d/sokmo.list",
            "-o",
            "Dir::Etc::sourceparts=-",
            "-o",
            "APT::Get::List-Cleanup=0",
        ],
    )?;
    let upgrade = || apt("install", &["-y", "--only-upgrade", "sokmo-agent"]);
    let Err(error) = upgrade() else { return Ok(()) };
    if php::busy(&format!("{error:#}")) {
        return Err(error);
    }
    // Only now: a package that is installed again can restart its service, and nobody asked for this update.
    php::Php::new(host, APT_WAIT).repair()?;
    upgrade()
}

/// apt itself waits only for the locks of dpkg. For those of the lists and the downloads it is asked again.
/// All of it together waits for `wait`.
fn apt(program: &str, step: &str, args: &[&str], wait: Duration) -> Result<()> {
    let give_up = Instant::now() + wait;
    loop {
        let left = give_up.saturating_duration_since(Instant::now());
        let output = Command::new(program)
            .args(["-q", "-o", &format!("DPkg::Lock::Timeout={}", left.as_secs()), step])
            .args(args)
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .env("LC_ALL", "C.UTF-8")
            .env("DEBIAN_FRONTEND", "noninteractive")
            .output()
            .context("cannot run apt-get")?;
        if output.status.success() {
            return Ok(());
        }
        let errors = String::from_utf8_lossy(&output.stderr);
        let left = give_up.saturating_duration_since(Instant::now());
        if !php::busy(&errors) || left.is_zero() {
            // In one line, because the panel shows only the last one.
            let lines = || errors.lines().map(str::trim).filter(|line| !line.is_empty());
            let mut said: Vec<_> = lines().filter(|line| line.starts_with("E: ")).collect();
            if said.is_empty() {
                said = lines().collect();
            }
            bail!("apt-get {step} failed: {}", said.join(" "));
        }
        std::thread::sleep(left.min(Duration::from_secs(2)));
    }
}

#[cfg(test)]
mod tests;

const SSH_KEYS_ONLY: &str = "/etc/ssh/sshd_config.d/00-sokmo.conf";
const SSH_POLICY: &str = "# Managed by Sokmo: key login only. Edits are overwritten on the next provision.
PubkeyAuthentication yes
PasswordAuthentication no
KbdInteractiveAuthentication no
PermitEmptyPasswords no
LoginGraceTime 30
MaxStartups 30:30:100
PerSourceMaxStartups 10
X11Forwarding no
AllowAgentForwarding no
ClientAliveInterval 300
ClientAliveCountMax 2
";

/// sshd keeps the first value it reads and this file sorts first, so it decides root login.
/// Some cloud images ship `PermitRootLogin yes`; keys only is the floor, and an admin's
/// stricter `PermitRootLogin no` anywhere else is kept.
fn ssh_policy(host: &impl Host) -> Result<String> {
    // Lists the files that say `no`. One inside a Match block counts too: stricter, never weaker.
    let stricter = host.run(
        "/usr/bin/grep",
        &[
            "-rlsiE",
            "--exclude=00-sokmo.conf",
            "--exclude=.tmp-*",
            r"^[[:space:]]*PermitRootLogin[[:space:]]+no([[:space:]]|$)",
            "/etc/ssh/sshd_config",
            "/etc/ssh/sshd_config.d",
        ],
        &[],
        &[0, 1],
    )?;
    let root = if stricter.trim().is_empty() {
        "prohibit-password"
    } else {
        "no"
    };
    Ok(format!("{SSH_POLICY}PermitRootLogin {root}\n"))
}
const NEEDRESTART: &str = r"# Managed by Sokmo. Edits are overwritten on the next provision.
$nrconf{restart} = 'a';
$nrconf{override_rc}{qr(^[a-z0-9-]+-(web|worker@\d+|scheduler|redis)\.service$)} = 0;
$nrconf{override_rc}{qr(^sokmo-(worker|maintenance|background)\.service$)} = 0;
$nrconf{override_rc}{qr(^sokmo-(job|build|refresh)-[0-9a-z-]+\.service$)} = 0;
# Short work of the agent. Some of it waits for dpkg, and dpkg would wait for its restart.
$nrconf{override_rc}{qr(^sokmo-(changes|updates|openings|php-usage|php-extensions|php-repair|guard|certificates)\.service$)} = 0;
$nrconf{override_rc}{qr(^(postgresql|mysql|mariadb))} = 0;
# Print kernel and microcode hints without waiting for a key press.
$nrconf{kernelhints} = -1;
$nrconf{ucodehints} = 0;
";
const JOURNAL: &str = "# Managed by Sokmo. Edits are overwritten on the next provision.
[Journal]
SystemMaxUse=500M
SystemMaxFileSize=50M
ForwardToSyslog=no
";
const REBOOT_PATH: &str = "/etc/apt/apt.conf.d/53sokmo-reboot";
const REBOOT_TIME: &str = "03:30";
const POSTGRES_UNIT: &str = "/etc/systemd/system/postgresql@.service.d/50-sokmo.conf";
const POSTGRES_NETWORK: &str = "# Managed by the sokmo-agent package.
[Unit]
Wants=network-online.target
After=network-online.target
";
const SLICE: &str = "/etc/systemd/system/sokmo-sites.slice";

fn reboot_rule() -> String {
    format!(
        "Unattended-Upgrade::Automatic-Reboot \"true\";\n\
         Unattended-Upgrade::Automatic-Reboot-Time \"{REBOOT_TIME}\";\n"
    )
}

pub fn reboot_enabled(host: &impl Host) -> Result<bool> {
    Ok(host.config(REBOOT_PATH)? == Some(reboot_rule()))
}

pub fn reboot_window(host: &impl Host, enabled: bool) -> Result<()> {
    let rule = reboot_rule();
    let _updates = if !enabled && reboot_enabled(host)? {
        // An update run reads the setting when it starts and plans the restart when it ends.
        let updates = crate::host::try_lock(host.daily_lock())?
            .context("The server is looking for updates or installing them. Try again in a few minutes.")?;
        // First: after an interruption here the setting is still on, and the next try goes on.
        reboots::cancel_nightly(host)?;
        Some(updates)
    } else {
        None
    };
    change(host, [(REBOOT_PATH, enabled.then_some(rule.as_str()))], || {
        let config = host.exec("/usr/bin/apt-config", &["dump"])?;
        let expected = if enabled {
            rule.as_str()
        } else {
            "Unattended-Upgrade::Automatic-Reboot \"false\";"
        };
        ensure!(
            expected.lines().all(|line| config.lines().any(|s| s == line)),
            "Another apt rule overrides the reboot window"
        );
        Ok(())
    })
}

/// There while the web server may not have loaded its files that belong to no site. For a site, the record
/// says it: see [`stale`].
const LOADING: &str = "/var/lib/sokmo/web-server-loading";

/// The same for systemd and its files that belong to no site.
const UNITS_LOADING: &str = "/var/lib/sokmo/systemd-loading";

/// Changes files of the web server that belong to no site. `visit` runs after the load.
pub(crate) fn change_web_server<'a>(
    host: &impl Host,
    web_server: WebServer,
    files: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
    visit: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let load = || crate::reload_web_server(host, web_server);
    let files: Vec<_> = files.into_iter().collect();
    let on_disk = || -> Result<Vec<_>> { files.iter().map(|(path, _)| host.config(path)).collect() };
    let before = on_disk()?;
    let changed = before
        .iter()
        .zip(&files)
        .any(|(old, (_, next))| old.as_deref() != *next);
    let Some(pending) = loading::begin(host, LOADING, changed)? else {
        return Ok(());
    };
    let mut loaded = pending.interrupted;
    let result = install_files(host, files.iter().copied(), |_| {
        load()?;
        loaded = true;
        visit()
    });
    if result.is_err() {
        if loaded {
            load().context("Could not load the files of before")?;
        }
        if on_disk()? != before {
            return result;
        }
    }
    // One that stays costs a second load at the next change, and undoes nothing of this one.
    if let Err(error) = pending.finish(host) {
        eprintln!("{error:#}");
    }
    result
}

/// systemd follows a unit file from the reload on, also for a program that runs.
pub(crate) fn change_unit(host: &impl Host, path: &str, text: &str) -> Result<()> {
    if let Some(pending) = loading::reload(host, UNITS_LOADING, [(path, Some(text))])?
        && let Err(error) = pending.finish(host)
    {
        // A second daemon reload costs no restart.
        eprintln!("{error:#}");
    }
    Ok(())
}

/// Whether the program that reads this file of a site may have another text loaded. When a change was cut
/// off, the text on the disk does not say it.
pub(crate) fn stale(host: &impl Host, record: &registry::Record, file: &SiteFile) -> Result<bool> {
    Ok(!record.coming.is_empty() || host.config(&file.path)?.as_ref() != Some(&file.contents))
}

/// The same for what PHP-FPM reads when it reloads.
pub(crate) fn pool_stale(host: &impl Host, record: &registry::Record, files: &SiteFiles) -> Result<bool> {
    if crate::protection::files::owes_reload(host, record.site.id)? {
        return Ok(true);
    }
    let left_out = crate::protection::files::left_out(files);
    let read = files.php.iter().flat_map(|php| [Some(&php.pool), php.uploads.as_ref()]);
    for file in read.flatten().filter(|file| Some(file.path.as_str()) != left_out) {
        if stale(host, record, file)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// PHP-FPM starts a process for the answer, which took up to 3 ms without other work. No answer means a reload, so
/// a server with many sites must not ask for more than PHP can do.
const LEAST_STATUS: Duration = Duration::from_millis(25);

/// The sites share one status timeout, and from 40 on each has [`LEAST_STATUS`].
pub(crate) fn has_requests(host: &impl Host, record: &registry::Record, sites: usize) -> bool {
    let limit = usage::STATUS / u32::try_from(sites.max(1)).unwrap_or(u32::MAX);
    usage::fpm(host, &record.site.slug, record, limit.max(LEAST_STATUS)).is_some_and(|fpm| fpm.active > 0)
}

fn keep_busy_pool(host: &impl Host, record: &registry::Record, files: &mut SiteFiles, sites: usize) -> Result<bool> {
    let Some(php) = &mut files.php else { return Ok(false) };
    let Some(old) = record.installed.get(&php.pool.path) else {
        return Ok(false);
    };
    if !record.coming.is_empty()
        || host.config(&php.pool.path)?.as_ref() != Some(old)
        || crate::protection::files::changes_check(host, record, php, old)?
        || !has_requests(host, record, sites)
    {
        return Ok(false);
    }
    crate::change::will_share(host)?;
    // A deploy can reload before the next count. Keep the old text on disk and in the record.
    php.pool.contents.clone_from(old);
    Ok(true)
}

pub(crate) fn enabled(host: &impl Host, unit: &str) -> Result<bool> {
    Ok(host.run(SYSTEMCTL, &["is-enabled", unit], &[], &[0, 1, 4])?.trim() == "enabled")
}

/// Now, and at every start of the server.
pub(crate) fn turn_on(host: &impl Host, unit: &str) -> Result<()> {
    if !enabled(host, unit)? || host.run(SYSTEMCTL, &["is-active", unit], &[], &[0, 3, 4])?.trim() != "active" {
        host.exec(SYSTEMCTL, &["enable", "--now", unit])?;
    }
    Ok(())
}

/// Installs a timer of the agent. It asks each time whether the timer is on: the run that wrote the files
/// can have been cut off right after them. Without the file `waits_for`, systemd does not start it.
pub(crate) fn timer<'a>(
    host: &impl Host,
    name: &str,
    files: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
    waits_for: Option<&str>,
) -> Result<()> {
    let mark = loading::timer_mark(name);
    if let Some(pending) = change_and_load(host, &mark, files, || {
        host.exec(SYSTEMCTL, &["daemon-reload"])?;
        // A timer that already waits would keep its old times.
        host.exec(SYSTEMCTL, &["reenable", name])?;
        host.exec(SYSTEMCTL, &["restart", name])?;
        Ok(())
    })? {
        return pending.finish(host);
    }
    match waits_for {
        Some(path) if !host.exists(path)? => {
            if !enabled(host, name)? {
                host.exec(SYSTEMCTL, &["enable", name])?;
            }
            Ok(())
        }
        _ => turn_on(host, name),
    }
}

/// Installs a site's files, and then its record. Before the first file changes, the record has the new
/// ones beside those that are there. After a cut-off the agent still knows them all as its own, and that
/// they may not be loaded. `undo` loads the old files after an error.
pub(crate) fn install_site(
    host: &impl Host,
    before: &registry::Record,
    record: &mut registry::Record,
    files: &SiteFiles,
    cron: Option<&str>,
    apply: impl FnOnce(bool) -> Result<()>,
    undo: impl FnOnce() -> Result<()>,
) -> Result<()> {
    record.remember(files, before);
    record.coming.clear();
    let left_out = crate::protection::files::left_out(files);
    let mut managed = registry::all(files);
    managed.retain(|file| Some(file.path.as_str()) != left_out);
    let on_disk = || -> Result<BTreeMap<String, String>> {
        let mut found = BTreeMap::new();
        for file in &managed {
            if let Some(text) = host.config(&file.path)? {
                found.insert(file.path.clone(), text);
            }
        }
        Ok(found)
    };
    let old = on_disk()?;
    // Also when `files::place` wrote it before: until PHP has loaded it, the record has to know both.
    let changes = managed.iter().any(|file| {
        let new = Some(&file.contents);
        old.get(&file.path) != new || before.installed.get(&file.path) != new
    });
    let note = registry::path(record.site.id);
    let id = record.site.id;
    let mut noted = Vec::new();
    for path in [note, registry::arrival_path(id), registry::horizon_path(id)] {
        if let Some(text) = host.config(&path)? {
            noted.push((path, text));
        }
    }
    let forget_notes = || noted.iter().for_each(|(path, _)| forget(host, path));
    if changes {
        let mut begun = before.clone();
        begun.installed.extend(old.clone());
        begun.coming.clone_from(&record.installed);
        let kept = noted.iter().try_for_each(|(path, _)| host.keep(path));
        if let Err(error) = kept.and_then(|()| begun.save(host)) {
            forget_notes();
            return Err(error);
        }
    }
    let managed = managed.iter().map(|f| (f.path.as_str(), Some(f.contents.as_str())));
    let result = install_files(host, managed.chain(cron.map(|path| (path, None))), |changed| {
        let done = apply(changed).and_then(|()| {
            if changes || serde_json::to_vec(record)? != serde_json::to_vec(before)? {
                record.save(host)?;
            }
            Ok(())
        });
        // An unsuccessful enable --now may already have installed the boot symlink.
        if done.is_err() && cron.is_some() {
            host.exec(
                SYSTEMCTL,
                &["disable", "--now", &record.site.target()?.scheduler_timer()],
            )?;
        }
        done
    });
    // Until this is saved, the next run takes any of these files and loads its own.
    if result.is_err() && undo().is_ok() && changes && on_disk().is_ok_and(|now| now == old) {
        // On a full disk only the copy can go back.
        if before.save(host).is_err() {
            // The record last: until then it says that a change is not done.
            for (path, text) in noted.iter().rev() {
                let _ = host.put_back(path, text);
            }
        }
    }
    if changes {
        forget_notes();
    }
    result
}

// sshd -T prints mixed-case option names on newer OpenSSH releases.
pub fn ssh_setting<'a>(config: &'a str, key: &str) -> Option<&'a str> {
    config.lines().find_map(|line| {
        let (name, value) = line.split_once(' ')?;
        name.eq_ignore_ascii_case(key).then_some(value)
    })
}

fn ssh(host: &impl Host) -> Result<()> {
    let policy = ssh_policy(host)?;
    // Without it sshd answers no question. On Ubuntu 24.04 only the first connection after a start makes it.
    host.folder("/run/sshd")?;
    change(
        host,
        [
            (SSH_KEYS_ONLY, Some(policy.as_str())),
            (SSHD_CONF_PATH, Some(SSHD_CONF)),
            (LEGACY_SSHD_CONF, None),
        ],
        || {
            host.exec("/usr/sbin/sshd", &["-t"])?;
            let root = host.exec(
                "/usr/sbin/sshd",
                &["-T", "-C", "user=root,host=localhost,addr=127.0.0.1"],
            )?;
            ensure!(
                ssh_setting(&root, "pubkeyauthentication") == Some("yes"),
                "Public key authentication is disabled for root"
            );
            ensure!(
                matches!(
                    ssh_setting(&root, "permitrootlogin"),
                    Some("without-password" | "prohibit-password" | "no")
                ),
                "A Match block lets root log in with a password"
            );
            let effective = host.exec(
                "/usr/sbin/sshd",
                &["-T", "-C", "user=sokmo,host=localhost,addr=127.0.0.1"],
            )?;
            ensure!(
                ssh_setting(&effective, "authorizedkeysfile") == Some("/etc/ssh/sokmo/authorized_keys/%u"),
                "another SSH rule overrides the agent's key file"
            );
            if host
                .run(SYSTEMCTL, &["is-active", "ssh.service"], &[], &[0, 3, 4])?
                .trim()
                == "active"
            {
                host.exec(SYSTEMCTL, &["reload", "ssh.service"])?;
            }
            Ok(())
        },
    )
}

const TUNING_STATUS: &str = "/var/lib/sokmo/tuning.json";
const UNFINISHED: &str = "The settings of this version are not finished.";
#[derive(serde::Serialize, serde::Deserialize)]
struct TuningReport {
    version: String,
    failures: Vec<String>,
}

impl TuningReport {
    fn step(&mut self, name: &str, result: Result<()>) {
        if let Err(error) = result {
            self.failure(format!("{name}: {}", reason(&error)));
        }
    }

    fn failure(&mut self, line: String) {
        eprintln!("{line}");
        self.failures.push(line);
    }

    fn save(&self, host: &impl Host) -> Result<()> {
        let json = serde_json::to_string(self)?;
        if host.config(TUNING_STATUS)?.as_deref() != Some(&json) {
            host.save(TUNING_STATUS, json.as_bytes())?;
        }
        Ok(())
    }
}

/// The reasons of an error in one line. A failed command names all it was given, also a whole script: that is
/// left out when something else says what failed.
fn reason(error: &anyhow::Error) -> String {
    let reasons: Vec<_> = error.chain().map(ToString::to_string).collect();
    let short: Vec<_> = reasons.iter().filter(|text| !text.contains('\n')).cloned().collect();
    let kept = if short.is_empty() { reasons } else { short };
    kept.join(": ").replace(['\r', '\n'], " ")
}

/// Whether Ubuntu did not finish the installation of the agent, such as after a setup that failed. An error means
/// that Ubuntu could not tell. It ends with 1 when the agent did not come from a package.
pub fn package_unfinished(host: &impl Host) -> Result<bool> {
    let status = host.run(
        "/usr/bin/dpkg-query",
        &["-W", "-f", "${db:Status-Status}", "sokmo-agent"],
        &[],
        &[0, 1],
    )?;
    Ok(["unpacked", "half-configured", "half-installed"].contains(&status.trim()))
}

pub fn tuning_errors(host: &impl Host) -> Vec<String> {
    let read_report = || -> Result<TuningReport> {
        let text = host.config(TUNING_STATUS)?.context("Missing tuning report")?;
        Ok(serde_json::from_str(&text)?)
    };
    let mut errors = match read_report() {
        Ok(report) if report.version != env!("CARGO_PKG_VERSION") => vec![UNFINISHED.into()],
        Ok(report) => report.failures,
        Err(error) => vec![format!("tuning status: {error}")],
    };
    if role(host).is_ok_and(|role| role == ProvisionRole::Database)
        && let Some(problem) = crate::remote_db::listener_problem(host)
        && !errors.contains(&problem)
    {
        errors.push(problem);
    }
    errors.extend(database_certificates::problems(host));
    errors.extend(restart::owed(host));
    errors
}

fn postgres_network(host: &impl Host) -> Result<()> {
    host.folder("/etc/systemd/system/postgresql@.service.d")?;
    change_unit(host, POSTGRES_UNIT, POSTGRES_NETWORK)
}

fn journald(host: &impl Host) -> Result<()> {
    host.folder("/etc/systemd/journald.conf.d")?;
    let path = "/etc/systemd/journald.conf.d/60-sokmo.conf";
    let mark = "/var/lib/sokmo/journald-loading";
    if let Some(pending) = change_and_load(host, mark, [(path, Some(JOURNAL))], || {
        host.exec(SYSTEMCTL, &["restart", "systemd-journald.service"]).map(drop)
    })? {
        pending.finish(host)?;
    }
    Ok(())
}

fn configure_server(host: &impl Host, role: ProvisionRole, sites: Result<(Vec<registry::Record>, Option<u16>)>) {
    let mut report = TuningReport {
        version: env!("CARGO_PKG_VERSION").into(),
        failures: vec![UNFINISHED.into()],
    };
    // Until the end. Without room for it, no report is better than the one of the last run.
    if report.save(host).is_err() {
        let _ = host.install(TUNING_STATUS, None);
    }
    report.failures.clear();
    report.step("sysctl", Tuning::sysctl(host));
    report.step(
        "swap",
        Tuning::memory(host).and_then(|ram| Tuning::new(ram, 0).swap(host)),
    );
    let empty = sites.as_ref().is_ok_and(|(records, _)| records.is_empty());
    if role.needs("postgresql") {
        report.step(
            "PostgreSQL",
            tune_postgres(host, empty, role == ProvisionRole::Database),
        );
        report.step("PostgreSQL after a crash", start_again::postgresql(host));
    }
    if role == ProvisionRole::Database {
        report.step("PostgreSQL network", postgres_network(host));
        report.step("PostgreSQL addresses", crate::remote_db::keep_listening(host));
        report.step("PostgreSQL TLS", crate::remote_db::renew_certificate(host));
        report.step("test ports", crate::openings::configure(host));
    }
    match crate::database::there(host) {
        Ok(None) => {}
        Ok(Some(kind)) => report.step(kind.name(), crate::database::configure(host)),
        Err(error) => report.step("database", Err(error)),
    }
    let path = "/etc/needrestart/conf.d/50-sokmo.conf";
    report.step(
        "needrestart",
        change(host, [(path, Some(NEEDRESTART))], || {
            host.exec("/usr/bin/perl", &["-c", path])?;
            Ok(())
        }),
    );
    report.step("journald", journald(host));
    report.step("PHP source", crate::php::configure(host));
    report.step("updates", crate::updates::configure(host));
    report.step("changes", crate::changes::configure(host));
    if role.has_sites() {
        report.step("PHP changes", crate::change::configure(host));
        report.step("PHP usage", crate::usage::configure(host));
        report.step("PHP extensions", crate::php::extensions::configure(host));
        match web_server(host) {
            Ok(web_server) => {
                report.step(web_server.name(), tune_web_server(host, web_server));
                let step = format!("{} after a crash", web_server.name());
                report.step(&step, start_again::web_server(host, web_server));
            }
            Err(error) => report.step("web server", Err(error)),
        }
        report.step("slice", limit_sites(host));
    }
    match sites {
        Ok((records, port)) => {
            if records
                .iter()
                .any(|record| record.site.arrival == Some(Arrival::Cloudflare))
            {
                let ready = web_server(host).and_then(|web_server| {
                    crate::cloudflare::ready(host, web_server)?;
                    crate::cloudflare::current(host, web_server).map(drop)
                });
                report.step("Cloudflare", ready);
            }
            // Without a known web server, the step above says it.
            let protects = role.has_sites() && web_server(host).is_ok();
            if protects {
                report.step("protection", crate::protection::configure(host, &records));
            }
            for record in &records {
                report.step(
                    &format!("site {}", record.site.id),
                    reconcile(host, record, &records, port).and_then(|()| restart::settle(host, record)),
                );
            }
            if role.has_sites() {
                report.step("visitors", crate::visitors::refresh(host, &records, port, None));
            }
            if protects {
                report.step("shared protection", crate::protection::refresh(host, &records));
            }
        }
        Err(error) => report.step("registry", Err(error)),
    }
    if let Err(error) = report.save(host) {
        eprintln!("Cannot save tuning report: {error:#}");
    }
}

fn limit_sites(host: &impl Host) -> Result<()> {
    host.check_directory("/etc/systemd/system")?;
    let slice = Tuning::new(Tuning::memory(host)?, 0)
        .beside(crate::database::there(host)?)
        .slice();
    change_unit(host, SLICE, &slice)
}

/// After MySQL or MariaDB came: the sites may reach it, and PostgreSQL and the sites leave it its memory.
/// When the panel or a site is here, the owner chooses when to restart PostgreSQL to free that memory.
/// Refusing the new settings is an error.
pub fn share_with_databases(host: &impl Host) -> Result<()> {
    let records = registry::registrations(host, None)?;
    let role = role(host)?;
    if role.has_sites() {
        guard(host, &records)?;
        limit_sites(host)?;
    }
    if role.needs("postgresql") {
        // A try that was cut off can have written the file without telling PostgreSQL.
        Tuning::detect(host)
            .and_then(|tuning| postgres_config::write(host, &tuning, true))
            .context(JobProblem::PostgresRefused)?;
        // Now only the restart is left. `configure` reports what keeps it away.
        if let Err(error) = tune_postgres(host, records.is_empty(), role == ProvisionRole::Database) {
            eprintln!("PostgreSQL: {error:#}");
        }
    }
    Ok(())
}

fn tune_postgres(host: &impl Host, no_sites: bool, shared: bool) -> Result<()> {
    postgres_config::configure(host, &Tuning::detect(host)?)?;
    let empty = no_sites && registry::panel_unit(host)?.is_none();
    // A remote site still needs its listener even when PostgreSQL reports no users.
    if empty && postgres_config::pending(host)? && (!shared || postgres_config::unused(host).unwrap_or(false)) {
        postgres_config::restart(host)?;
        println!("PostgreSQL restarted with the new settings");
    }
    Ok(())
}

fn tune_web_server(host: &impl Host, web_server: WebServer) -> Result<()> {
    for folder in web_server.folders() {
        host.check_directory(folder)?;
    }
    let path = web_server.config();
    let current = host
        .config(path)?
        .with_context(|| format!("Missing {}", path.rsplit('/').next().unwrap_or(path)))?;
    let next = web_server.tune(&current).map_err(anyhow::Error::msg)?;
    change_web_server(host, web_server, [(path, Some(next.config.as_str()))], || Ok(()))?;
    next.warning.map_or(Ok(()), |warning| bail!(warning))
}

pub(crate) fn reconcile(
    host: &impl Host,
    record: &registry::Record,
    records: &[registry::Record],
    port: Option<u16>,
) -> Result<()> {
    if host.exists(&registry::removing(record.site.id))? {
        return Ok(());
    }
    // During a restart or a change this is an error, so the panel runs `configure` again later.
    let _own = try_own_lock(host, record.site.id)?.context("A command of this site is running")?;
    crate::change::settle(host, record)?;
    let site = registry::validate(&record.site, records, port)?;
    account(host, &site.user, Some(record.uid), None, false)?;
    crate::upgrade_site_keys(host, record, records)?;
    let mut files = registry::render_to_write(host, &site, Some(record))?;
    let legacy = registry::check_files(host, &site, &files, registry::Access::Update(record, &files))?;
    if role(host)?.needs("postgresql") {
        postgres(
            host,
            &ownership_sql(&site.database, &record.site.owner, false).map_err(anyhow::Error::msg)?,
        )?;
    }

    // Without the folder, the next start of PHP would come without the extensions.
    crate::php::extensions::link(host, &site, record.site.php_extensions_held)?;
    crate::change::offer_job_memory(host, &files)?;

    let mut updated = record.clone();
    let front_changed = stale(host, record, &files.site)?;
    let pool_changed = pool_stale(host, record, &files)? && !keep_busy_pool(host, record, &mut files, records.len())?;
    let (reloaded, front_reloaded, pool_reloaded) = (Cell::new(false), Cell::new(false), Cell::new(false));
    let apply = |changed: bool| {
        if changed || pool_changed || !record.coming.is_empty() {
            host.exec(SYSTEMCTL, &["daemon-reload"])?;
            reloaded.set(true);
            if front_changed {
                crate::reload_web_server(host, files.web_server)?;
                front_reloaded.set(true);
            }
            if pool_changed {
                crate::change::reload(host, &site)?;
                pool_reloaded.set(true);
            }
        }
        enable_site(host, &site, &files)
    };
    let undo = || {
        if reloaded.get() {
            host.exec(SYSTEMCTL, &["daemon-reload"])?;
        }
        if front_reloaded.get() {
            crate::reload_web_server(host, files.web_server)?;
        }
        if pool_reloaded.get() {
            crate::change::reload(host, &site)?;
        }
        Ok(())
    };
    crate::excess::end_before(host, &site, || {
        install_site(host, record, &mut updated, &files, legacy.as_deref(), apply, undo)
    })
}
