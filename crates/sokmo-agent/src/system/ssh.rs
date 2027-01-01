use anyhow::{Result, ensure};

use super::change;
use crate::host::Host;
use crate::{SYSTEMCTL, registry};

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

pub(super) const SSH_KEYS_ONLY: &str = "/etc/ssh/sshd_config.d/00-sokmo.conf";
pub(super) const SSH_POLICY: &str = "# Managed by Sokmo: key login only. Edits are overwritten on the next provision.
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

/// For the server of the panel, whose owner may have only a password there.
const AGENT_POLICY: &str = "# Managed by Sokmo. Key login only for the agent.
Match User sokmo
    PubkeyAuthentication yes
    PasswordAuthentication no
    KbdInteractiveAuthentication no
    PermitEmptyPasswords no
    AuthenticationMethods publickey
    X11Forwarding no
    AllowAgentForwarding no
    ClientAliveInterval 300
    ClientAliveCountMax 2
Match all
";

enum Policy {
    Agent,
    Server(String),
}

fn policy(host: &impl Host) -> Result<Policy> {
    let current = host.config(SSH_KEYS_ONLY)?.unwrap_or_default();
    // Also of another version, and after the panel is gone: the owner may still have only a password.
    if current
        .lines()
        .next()
        .is_some_and(|mark| AGENT_POLICY.lines().next() == Some(mark))
    {
        return Ok(Policy::Agent);
    }
    if registry::panel_unit(host)?.is_none() {
        return server_policy(host).map(Policy::Server);
    }
    if current.trim().is_empty() {
        return Ok(Policy::Agent);
    }

    // Step 04 or an earlier agent may already have secured the whole server. Keep even its root rule.
    ensure!(
        passwords_disabled_globally(&current),
        "Unrecognized SSH policy in {SSH_KEYS_ONLY}. Review the file before retrying setup."
    );
    Ok(Policy::Server(current))
}

fn passwords_disabled_globally(config: &str) -> bool {
    for line in config.lines() {
        let mut words = line.split_whitespace();
        let Some(key) = words.next() else { continue };
        if key.eq_ignore_ascii_case("Match") {
            break;
        }
        if key.eq_ignore_ascii_case("PasswordAuthentication") {
            return words.next() == Some("no");
        }
    }
    false
}

/// sshd keeps the first value it reads and this file sorts first, so it decides root login.
/// Some cloud images ship `PermitRootLogin yes`; keys only is the floor, and an admin's
/// stricter `PermitRootLogin no` anywhere else is kept.
fn server_policy(host: &impl Host) -> Result<String> {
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

// sshd -T prints mixed-case option names on newer OpenSSH releases.
pub fn ssh_setting<'a>(config: &'a str, key: &str) -> Option<&'a str> {
    config.lines().find_map(|line| {
        let (name, value) = line.split_once(' ')?;
        name.eq_ignore_ascii_case(key).then_some(value)
    })
}

pub(super) fn ssh(host: &impl Host) -> Result<()> {
    let policy = policy(host)?;
    let contents = match &policy {
        Policy::Agent => AGENT_POLICY,
        Policy::Server(text) => text,
    };
    // Without it sshd answers no question. On Ubuntu 24.04 only the first connection after a start makes it.
    host.folder("/run/sshd")?;
    change(
        host,
        [
            (SSH_KEYS_ONLY, Some(contents)),
            (SSHD_CONF_PATH, Some(SSHD_CONF)),
            (LEGACY_SSHD_CONF, None),
        ],
        || {
            host.exec("/usr/sbin/sshd", &["-t"])?;
            if matches!(policy, Policy::Server(_)) {
                check_root(host)?;
            }
            check_agent(host, matches!(policy, Policy::Agent))?;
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

fn check_root(host: &impl Host) -> Result<()> {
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
    Ok(())
}

/// `alone`: no rule for the whole server turns passwords off, so it has to be proved for this account.
fn check_agent(host: &impl Host, alone: bool) -> Result<()> {
    let effective = host.exec(
        "/usr/sbin/sshd",
        &["-T", "-C", "user=sokmo,host=localhost,addr=127.0.0.1"],
    )?;
    let setting = |name| ssh_setting(&effective, name);
    ensure!(
        setting("authorizedkeysfile") == Some("/etc/ssh/sokmo/authorized_keys/%u"),
        "another SSH rule overrides the agent's key file"
    );
    if !alone {
        return Ok(());
    }
    ensure!(
        setting("pubkeyauthentication") == Some("yes")
            && setting("passwordauthentication") == Some("no")
            && setting("kbdinteractiveauthentication") == Some("no")
            && setting("permitemptypasswords") == Some("no"),
        "SSH did not confirm key-only sign-in for sokmo. Check the authentication rules in sshd_config."
    );
    let key_only = match setting("authenticationmethods") {
        Some("publickey") => true,
        Some("any") => {
            setting("hostbasedauthentication") == Some("no") && setting("gssapiauthentication") == Some("no")
        }
        _ => false,
    };
    ensure!(
        key_only,
        "SSH did not confirm that one key is sufficient and required for sokmo. Check AuthenticationMethods in sshd_config."
    );
    Ok(())
}
