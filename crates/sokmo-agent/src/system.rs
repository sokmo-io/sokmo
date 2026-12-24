//! Server-wide settings the agent depends on, and its own updates.
//!
//! `configure` is the one place that writes them. The package's postinst runs it after every
//! install or upgrade, and the agent bootstrap runs it too, so a new agent version always brings
//! the settings it needs, on every server, without anyone running a script by hand.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};

use crate::host::{Host, System, metadata, read, remove, replace};
use crate::{SYSTEMCTL, account, enable_site, postgres, registry};
use sokmo_engine::WebServer;
use sokmo_engine::database::ownership_sql;
use sokmo_engine::provision::ProvisionRole;

mod guard;
pub(crate) mod mysql_config;
pub(crate) mod postgres_config;
mod tuning;
pub use guard::guard;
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
    let records = match security(role) {
        Ok(records) => records,
        Err(error) => {
            remove(CONFIGURED_STAMP)?;
            return Err(error);
        }
    };
    let sites = if role == ProvisionRole::Database {
        Ok((records, None))
    } else {
        registry::check_parents().and_then(|()| Ok((records, registry::panel_port()?)))
    };
    configure_server(&System, role, sites);
    println!("sokmo-agent {} is configured", env!("CARGO_PKG_VERSION"));
    Ok(())
}

fn security(role: ProvisionRole) -> Result<Vec<registry::Record>> {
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
    let records = registry::load()?;
    ensure!(
        records.is_empty() || role != ProvisionRole::Database,
        "Database servers cannot host sites"
    );
    if role.needs("postgresql") {
        peer(&System, &records)?;
    }
    guard(&System, &records)?;
    if !stamped(&System) {
        System.save(CONFIGURED_STAMP, format!("{}\n", env!("CARGO_PKG_VERSION")).as_bytes())?;
    }
    Ok(records)
}

/// Upgrades sokmo-agent from apt.sokmo.io. apt installs only packages signed by Sokmo's key, and
/// the pin lets that repository supply sokmo-agent alone, so this cannot install anything else.
/// The new package's postinst runs `configure`.
pub fn update() -> Result<()> {
    let apt = |args: &[&str]| -> Result<()> {
        let output = Command::new("/usr/bin/apt-get")
            .args(["-q", "-o", "DPkg::Lock::Timeout=120"])
            .args(args)
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .env("DEBIAN_FRONTEND", "noninteractive")
            .output()
            .context("cannot run apt-get")?;
        if !output.status.success() {
            bail!(
                "apt-get {} failed: {}",
                args.first().copied().unwrap_or_default(),
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(())
    };
    apt(&[
        "-o",
        "Dir::Etc::sourcelist=sources.list.d/sokmo.list",
        "-o",
        "Dir::Etc::sourceparts=-",
        "-o",
        "APT::Get::List-Cleanup=0",
        "update",
    ])?;
    apt(&["install", "-y", "--only-upgrade", "sokmo-agent"])?;
    let version = run("/usr/bin/dpkg-query", &["-W", "-f", "${Version}", "sokmo-agent"])?;
    println!("sokmo-agent {version}");
    Ok(())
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
$nrconf{override_rc}{qr(^[a-z0-9-]+-(web|worker@\d+|scheduler)\.service$)} = 0;
$nrconf{override_rc}{qr(^sokmo-(worker|maintenance|background)\.service$)} = 0;
$nrconf{override_rc}{qr(^sokmo-job-[0-9a-f-]+\.service$)} = 0;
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
const REBOOT: &str = "Unattended-Upgrade::Automatic-Reboot \"true\";
Unattended-Upgrade::Automatic-Reboot-Time \"03:30\";
";
const SLICE: &str = "/etc/systemd/system/sokmo-sites.slice";

pub fn reboot_enabled(host: &impl Host) -> Result<bool> {
    Ok(host.config(REBOOT_PATH)?.as_deref() == Some(REBOOT))
}

pub fn reboot_window(host: &impl Host, enabled: bool) -> Result<()> {
    change(host, [(REBOOT_PATH, enabled.then_some(REBOOT))], || {
        let config = host.exec("/usr/bin/apt-config", &["dump"])?;
        let expected = if enabled {
            REBOOT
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

/// Validate the whole set together. For example, every site shares one web server configuration.
pub fn change<'a>(
    host: &impl Host,
    files: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
    apply: impl FnOnce() -> Result<()>,
) -> Result<()> {
    install_files(host, files, |changed| if changed { apply() } else { Ok(()) })
}

pub(crate) fn install_files<'a>(
    host: &impl Host,
    files: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
    apply: impl FnOnce(bool) -> Result<()>,
) -> Result<()> {
    let mut before = Vec::new();
    let result = (|| {
        for (path, next) in files {
            let old = host.config(path)?;
            if old.as_deref() != next {
                before.push((path, old));
                host.install(path, next)?;
            }
        }
        apply(!before.is_empty())
    })();
    if let Err(error) = result {
        for (path, old) in before.into_iter().rev() {
            host.install(path, old.as_deref())
                .with_context(|| format!("Failed to restore {path} after {error}"))?;
        }
        return Err(error);
    }
    Ok(())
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

#[derive(serde::Serialize, serde::Deserialize)]
struct TuningReport {
    version: String,
    failures: Vec<String>,
}

impl TuningReport {
    fn step(&mut self, name: &str, result: Result<()>) {
        if let Err(error) = result {
            let line = format!("{name}: {error:#}").replace(['\r', '\n'], " ");
            eprintln!("{line}");
            self.failures.push(line);
        }
    }

    fn save(&self, host: &impl Host) -> Result<()> {
        let json = serde_json::to_string(self)?;
        if host.config(TUNING_STATUS)?.as_deref() != Some(&json) {
            host.save(TUNING_STATUS, json.as_bytes())?;
        }
        Ok(())
    }
}

pub fn tuning_errors(host: &impl Host) -> Vec<String> {
    let read_report = || -> Result<TuningReport> {
        let text = host.config(TUNING_STATUS)?.context("Missing tuning report")?;
        Ok(serde_json::from_str(&text)?)
    };
    match read_report() {
        Ok(report) => report.failures,
        Err(error) => vec![format!("tuning status: {error}")],
    }
}

fn configure_server(host: &impl Host, role: ProvisionRole, sites: Result<(Vec<registry::Record>, Option<u16>)>) {
    let mut report = TuningReport {
        version: env!("CARGO_PKG_VERSION").into(),
        failures: Vec::new(),
    };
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
    }
    if role == ProvisionRole::Database {
        report.step("PostgreSQL TLS", crate::remote_db::configure(host));
    }
    match crate::database::other(host) {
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
    report.step(
        "journald",
        change(
            host,
            [("/etc/systemd/journald.conf.d/60-sokmo.conf", Some(JOURNAL))],
            || {
                host.exec(SYSTEMCTL, &["restart", "systemd-journald.service"])?;
                Ok(())
            },
        ),
    );
    report.step("PHP source", crate::php::configure(host));
    report.step("updates", crate::updates::configure(host));
    report.step("changes", crate::changes::configure(host));
    if role.has_sites() {
        report.step("PHP changes", crate::change::configure(host));
        report.step("PHP usage", crate::usage::configure(host));
        report.step("PHP extensions", crate::php::extensions::configure(host));
        match web_server(host) {
            Ok(web_server) => report.step(web_server.name(), tune_web_server(host, web_server)),
            Err(error) => report.step("web server", Err(error)),
        }
        report.step("slice", limit_sites(host));
    }
    match sites {
        Ok((records, port)) => {
            for record in &records {
                report.step(
                    &format!("site {}", record.site.id),
                    reconcile(host, record, &records, port),
                );
            }
            if role.has_sites() {
                report.step("visitors", crate::visitors::refresh(host, &records, port, None));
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
        .beside(crate::database::other(host)?)
        .slice();
    change(host, [(SLICE, Some(slice.as_str()))], || {
        host.exec(SYSTEMCTL, &["daemon-reload"])?;
        Ok(())
    })
}

/// After MySQL or MariaDB came: the sites may reach it, and PostgreSQL and the sites leave it its memory.
/// PostgreSQL gives its part back at its next restart, which somebody chooses when there are sites.
pub fn share_with_databases(host: &impl Host) -> Result<()> {
    let records = host.records()?;
    let role = role(host)?;
    if role.has_sites() {
        guard(host, &records)?;
        limit_sites(host)?;
    }
    if role.needs("postgresql")
        && let Err(error) = tune_postgres(host, records.is_empty(), role == ProvisionRole::Database)
    {
        // MySQL works. `configure` reports what is wrong with PostgreSQL.
        eprintln!("PostgreSQL: {error:#}");
    }
    Ok(())
}

fn tune_postgres(host: &impl Host, empty: bool, shared: bool) -> Result<()> {
    postgres_config::configure(host, &Tuning::detect(host)?)?;
    // With sites, the owner chooses when to interrupt connections. A database server does not know
    // the sites of other servers, so there PostgreSQL itself has to be unused.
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
    change(host, [(path, Some(next.config.as_str()))], || {
        crate::reload_web_server(host, web_server)
    })?;
    next.warning.map_or(Ok(()), |warning| bail!(warning))
}

fn reconcile(
    host: &impl Host,
    record: &registry::Record,
    records: &[registry::Record],
    port: Option<u16>,
) -> Result<()> {
    if host.exists(&registry::removing(record.site.id))? {
        return Ok(());
    }
    // During a change this is an error, so the panel runs `configure` again later.
    crate::change::settle(host, record)?;
    let site = registry::validate(&record.site, records, port)?;
    account(host, &site.user, Some(record.uid), None, false)?;
    crate::upgrade_site_keys(host, record, records)?;
    let files = registry::render(host, &site)?;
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
    updated.remember(&files);
    let mut reloaded = false;
    let mut front_reloaded = false;
    let front_changed = host.config(&files.site.path)?.as_ref() != Some(&files.site.contents);
    let pool_changed = match &files.php {
        Some(php) => host.config(&php.pool.path)?.as_ref() != Some(&php.pool.contents),
        None => false,
    };
    let mut pool_reloaded = false;
    let managed = registry::all(&files);
    let managed = managed.iter().map(|f| (f.path.as_str(), Some(f.contents.as_str())));
    let cron = legacy.as_deref().map(|path| (path, None));
    let result = install_files(host, managed.chain(cron), |changed| {
        if changed {
            host.exec(SYSTEMCTL, &["daemon-reload"])?;
            reloaded = true;
            if front_changed {
                crate::reload_web_server(host, files.web_server)?;
                front_reloaded = true;
            }
            if pool_changed {
                crate::change::reload(host, &site)?;
                pool_reloaded = true;
            }
        }
        let result = enable_site(host, &site, &files, None).and_then(|()| {
            if updated.installed != record.installed {
                updated.save(host)?;
            }
            Ok(())
        });
        // An unsuccessful enable --now may already have installed the boot symlink.
        if result.is_err() && legacy.is_some() {
            host.exec(SYSTEMCTL, &["disable", "--now", &site.scheduler_timer()])?;
        }
        result
    });
    if result.is_err() {
        if reloaded {
            host.exec(SYSTEMCTL, &["daemon-reload"])?;
        }
        if front_reloaded {
            crate::reload_web_server(host, files.web_server)?;
        }
        if pool_reloaded {
            crate::change::reload(host, &site)?;
        }
    }
    result
}
