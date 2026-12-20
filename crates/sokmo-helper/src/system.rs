//! Server-wide settings the helper depends on, and its own updates.
//!
//! `configure` is the one place that writes them. The package's postinst runs it after every
//! install or upgrade, and the agent bootstrap runs it too, so a new helper version always brings
//! the settings it needs, on every server, without anyone running a script by hand.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};

use crate::host::{metadata, read, remove, replace};

/// sshd reads the agent's and site users' keys only from root-owned files.
pub const SSHD_CONF_PATH: &str = "/etc/ssh/sshd_config.d/90-sokmo.conf";
/// The name earlier bootstraps wrote; removed once the new file is in place.
const LEGACY_SSHD_CONF: &str = "/etc/ssh/sshd_config.d/90-sokmo-agent.conf";
pub const SSHD_CONF: &str = "# Managed by the sokmo-helper package; it is rewritten on every update.
# The agent and site users log in only with keys in root-owned files, never
# with a file in their own home that a site could write.
Match User sokmo-agent
    AuthorizedKeysFile /etc/ssh/sokmo/authorized_keys/%u
Match Group sokmo-sites
    AuthorizedKeysFile /etc/ssh/sokmo/authorized_keys/%u
Match all
";

pub const SUDOERS_PATH: &str = "/etc/sudoers.d/sokmo";
/// The agent may run the helper as root and dash as a site user, with nothing from its
/// environment. Nothing else.
pub const SUDOERS: &str = "Defaults:sokmo-agent env_reset, !setenv
sokmo-agent ALL=(root) NOPASSWD: NOSETENV: /usr/sbin/sokmo-helper
sokmo-agent ALL=(%sokmo-sites) NOPASSWD: NOSETENV: /usr/bin/dash
";

/// Where apt finds Sokmo's repository; the key is installed by the bootstrap after it checked its
/// fingerprint.
const APT_SOURCE_PATH: &str = "/etc/apt/sources.list.d/sokmo.list";
pub const APT_SOURCE: &str =
    "deb [signed-by=/usr/share/keyrings/sokmo-archive-keyring.gpg] https://apt.sokmo.io stable main\n";
/// Sokmo's repository may supply sokmo-helper and nothing else, and sokmo-helper may come from
/// nowhere else, whatever version another repository offers. Stanzas for one package are matched
/// before `Package: *`, the first match first.
const APT_PIN_PATH: &str = "/etc/apt/preferences.d/sokmo";
pub const APT_PIN: &str = "Package: sokmo-helper
Pin: origin apt.sokmo.io
Pin-Priority: 500

Package: sokmo-helper
Pin: version *
Pin-Priority: -1

Package: *
Pin: origin apt.sokmo.io
Pin-Priority: -1
";
/// unattended-upgrades installs new helper versions within a day.
const APT_UPGRADES_PATH: &str = "/etc/apt/apt.conf.d/52sokmo-unattended-upgrades";
pub const APT_UPGRADES: &str = "// Sokmo: keep sokmo-helper current. Only this origin is added here.
Unattended-Upgrade::Origins-Pattern { \"origin=Sokmo,codename=stable\"; };
";

/// Written at the end of a successful `configure` with the helper version, so `version` can tell
/// a server whose settings were applied from one where the package's postinst failed.
pub const CONFIGURED_STAMP: &str = "/var/lib/sokmo/configured";

/// Whether `configure` finished for this helper version.
pub fn configured() -> bool {
    read(CONFIGURED_STAMP)
        .ok()
        .flatten()
        .is_some_and(|stamp| stamp.trim() == env!("CARGO_PKG_VERSION"))
}

/// Where the helper lived before it was a package.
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
    fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    Ok(())
}

/// Serializes `configure` runs (the package's postinst, the panel, the bootstrap) and the check in
/// `site keys` that sshd reads keys from root-owned files. It is not the helper's main lock: the
/// bootstrap holds that one around `apt install`, whose postinst runs `configure`.
pub fn configure_lock() -> Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open("/run/sokmo-configure.lock")?;
    file.lock()?;
    Ok(file)
}

/// Writes the sshd rule, sudoers and key directories, and removes what earlier versions left.
/// Safe to run any number of times; it changes only what differs and keeps SSH working: a rule
/// sshd rejects is put back as it was.
pub fn configure() -> Result<()> {
    let _lock = configure_lock()?;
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

    let current = read(SSHD_CONF_PATH)?;
    let legacy = read(LEGACY_SSHD_CONF)?;
    if current.as_deref() != Some(SSHD_CONF) || legacy.is_some() {
        replace(SSHD_CONF_PATH, SSHD_CONF.as_bytes(), 0o644)?;
        remove(LEGACY_SSHD_CONF)?;
        let checked = run("/usr/sbin/sshd", &["-t"]).and_then(|_| {
            let effective = run(
                "/usr/sbin/sshd",
                &["-T", "-C", "user=sokmo-agent,host=localhost,addr=127.0.0.1"],
            )?;
            ensure!(
                effective
                    .lines()
                    .any(|line| line == "authorizedkeysfile /etc/ssh/sokmo/authorized_keys/%u"),
                "another SSH rule overrides the agent's key file"
            );
            Ok(())
        });
        if let Err(error) = checked {
            match &current {
                Some(text) => replace(SSHD_CONF_PATH, text.as_bytes(), 0o644)?,
                None => remove(SSHD_CONF_PATH)?,
            }
            if let Some(text) = &legacy {
                replace(LEGACY_SSHD_CONF, text.as_bytes(), 0o644)?;
            }
            return Err(error.context("sshd rejected the Sokmo rule; the previous one is back"));
        }
        // Ubuntu 24.04 may start sshd from its socket; then each login reads the new file anyway.
        if Command::new("/usr/bin/systemctl")
            .args(["is-active", "--quiet", "ssh.service"])
            .status()
            .is_ok_and(|status| status.success())
        {
            run("/usr/bin/systemctl", &["reload", "ssh.service"])?;
        }
        println!("Updated {SSHD_CONF_PATH}");
    }

    // The sudoers rule names the agent, so it exists only once the agent account does.
    let agent = Command::new("/usr/bin/getent")
        .args(["passwd", "sokmo-agent"])
        .output()
        .is_ok_and(|output| output.status.success());
    if agent && read(SUDOERS_PATH)?.as_deref() != Some(SUDOERS) {
        let staged = "/etc/sudoers.d/.sokmo.new";
        replace(staged, SUDOERS.as_bytes(), 0o440)?;
        if let Err(error) = run("/usr/sbin/visudo", &["-cf", staged]) {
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

    crate::host::private_dir("/var/lib/sokmo")?;
    replace(
        CONFIGURED_STAMP,
        format!("{}\n", env!("CARGO_PKG_VERSION")).as_bytes(),
        0o600,
    )?;
    println!("sokmo-helper {} is configured", env!("CARGO_PKG_VERSION"));
    Ok(())
}

/// Upgrades sokmo-helper from apt.sokmo.io. apt installs only packages signed by Sokmo's key, and
/// the pin lets that repository supply sokmo-helper alone, so this cannot install anything else.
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
    apt(&["install", "-y", "--only-upgrade", "sokmo-helper"])?;
    let version = run("/usr/bin/dpkg-query", &["-W", "-f", "${Version}", "sokmo-helper"])?;
    println!("sokmo-helper {version}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sudoers_rule_allows_only_the_helper_and_dash() {
        let rules: Vec<_> = SUDOERS.lines().filter(|line| line.starts_with("sokmo-agent")).collect();
        assert_eq!(
            rules,
            [
                "sokmo-agent ALL=(root) NOPASSWD: NOSETENV: /usr/sbin/sokmo-helper",
                "sokmo-agent ALL=(%sokmo-sites) NOPASSWD: NOSETENV: /usr/bin/dash",
            ]
        );
    }

    #[test]
    fn the_pin_lets_sokmo_supply_only_the_helper_and_nobody_else_supply_it() {
        let stanzas: Vec<_> = APT_PIN.split("\n\n").collect();
        assert_eq!(stanzas.len(), 3);
        assert!(
            stanzas[0].contains("Package: sokmo-helper")
                && stanzas[0].contains("Pin: origin apt.sokmo.io")
                && stanzas[0].contains("500")
        );
        assert!(
            stanzas[1].contains("Package: sokmo-helper")
                && stanzas[1].contains("Pin: version *")
                && stanzas[1].contains("-1")
        );
        assert!(stanzas[2].contains("Package: *") && stanzas[2].contains("-1"));
    }

    #[test]
    fn the_sshd_rule_ends_its_match_blocks() {
        assert!(SSHD_CONF.trim_end().ends_with("Match all"));
        assert_eq!(
            SSHD_CONF
                .matches("AuthorizedKeysFile /etc/ssh/sokmo/authorized_keys/%u")
                .count(),
            2
        );
    }
}
