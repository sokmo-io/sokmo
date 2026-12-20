//! The panel and helper share this protocol. Paths and unit names are always derived locally.

use serde::{Deserialize, Serialize};

use crate::{RemoteCommand, Runtime, SiteTarget, UNIT_RESTART_TIMEOUT, ValidationError, Workers};

/// Login used after enrollment.
pub const USER: &str = "sokmo-agent";
/// The only command the agent can run as root.
pub const HELPER: &str = "sudo -n /usr/sbin/sokmo-helper";
/// Reject incompatible helpers before switching login.
pub const PROTOCOL: u32 = 1;

/// The site settings the helper needs to render its own templates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteSpec {
    /// Immutable site row.
    pub id: u64,
    /// Public ID used as the database ownership mark.
    pub owner: String,
    /// File and unit stem.
    pub slug: String,
    /// Primary hostname.
    pub domain: String,
    /// Other hostnames serving the same site.
    pub aliases: Vec<String>,
    /// Redirect the counterpart of the primary hostname.
    pub www_redirect: bool,
    /// Local upstream port.
    pub port: u16,
    /// Executable inside a release.
    pub binary_name: String,
    /// Number of instances.
    pub workers: u8,
    /// Ordered queue names.
    pub queues: Vec<String>,
}

impl SiteSpec {
    /// Reconstruct the target from untrusted JSON. Runtime and health path don't affect rendering.
    pub fn target(&self) -> Result<SiteTarget, ValidationError> {
        let user = crate::database::database_name(self.id);
        let site = SiteTarget {
            base_dir: format!("/home/{user}/{}", self.slug),
            user,
            runtime: Runtime::Rust,
            health_path: "/up".into(),
            domain: self.domain.clone(),
            aliases: self.aliases.clone(),
            www_redirect: self.www_redirect,
            binary_name: self.binary_name.clone(),
            port: self.port,
            workers: Workers {
                count: self.workers,
                queues: self.queues.clone(),
            },
        };
        site.validate()?;
        if self.id == 0
            || !crate::database::valid_owner(&self.owner)
            || site.slug() != self.slug
            || matches!(self.slug.as_str(), "panel" | "sokmo" | "sokmo-panel" | "panel-new")
        {
            return Err(ValidationError::Registration);
        }
        validate_port(site.port)?;
        Ok(site)
    }
}

/// Ports used by Caddy, PostgreSQL and the panel are unavailable to sites.
pub fn validate_port(port: u16) -> Result<(), ValidationError> {
    if matches!(port, 2019 | 5432 | 8000) {
        return Err(ValidationError::ReservedPort(port));
    }
    Ok(())
}

/// Register the site before database creation or any command as the site's user.
pub fn apply(id: u64, owner: String, site: &SiteTarget) -> Result<RemoteCommand, ValidationError> {
    let spec = SiteSpec {
        id,
        owner,
        slug: site.slug().into(),
        domain: site.domain.clone(),
        aliases: site.aliases.clone(),
        www_redirect: site.www_redirect,
        port: site.port,
        binary_name: site.binary_name.clone(),
        workers: site.workers.count,
        queues: site.workers.queues.clone(),
    };
    let target = spec.target()?;
    if target.user != site.user || target.base_dir != site.base_dir {
        return Err(ValidationError::Registration);
    }
    Ok(RemoteCommand {
        key: "site.apply".into(),
        display: format!("apply site {id}"),
        script: format!("{HELPER} site apply"),
        stdin: Some(serde_json::to_vec(&spec).map_err(|_| ValidationError::Registration)?),
        timeout: UNIT_RESTART_TIMEOUT * 2,
    })
}

/// The public key that signs apt.sokmo.io. The bootstrap installs it only if its fingerprint
/// matches the one in `ops/provision/08-agent.sh`.
pub const APT_KEY: &str = include_str!("../../../ops/provision/sokmo-archive-keyring.asc");

/// Root-only enrollment: installs sokmo-helper from apt.sokmo.io. Only the public keys and import
/// approvals appear in argv.
pub fn bootstrap(key: &str, imports: &str) -> RemoteCommand {
    use crate::shell::quote;
    RemoteCommand {
        key: "provision.agent".into(),
        script: format!(
            "env SOKMO_APT_KEY={} SOKMO_AGENT_KEY={} SOKMO_IMPORTS={} bash -c {} 08-agent.sh",
            quote(APT_KEY),
            quote(key),
            quote(imports),
            quote(include_str!("../../../ops/provision/08-agent.sh"))
        ),
        display: "bash ops/provision/08-agent.sh".into(),
        stdin: None,
        timeout: std::time::Duration::from_secs(300),
    }
}

/// The old key was installed on both accounts. Edit each file as its owner,
/// leaving other keys alone and keeping the bootstrap login until the last rename.
pub fn retire_key(key: &str) -> RemoteCommand {
    use crate::shell::quote;
    let filter = r#"set -eu
if [ "$1" = /home/sokmo/.ssh ] && [ ! -e "$1/authorized_keys" ]; then exit 0; fi
cd "$1"
test -f authorized_keys
test ! -L authorized_keys
umask 077
tmp=$(mktemp .authorized_keys.XXXXXX)
awk -v blob="$2" '{ for(i=2;i<=NF;i++) if($i==blob && $(i-1)=="ssh-ed25519") next; print }' authorized_keys > "$tmp"
if [ "$1" = /root/.ssh ]; then
    printf '%s\n' "$2" > /var/lib/sokmo/.retiring
    mv -fT /var/lib/sokmo/.retiring /var/lib/sokmo/retiring
fi
mv -fT "$tmp" authorized_keys"#;
    let blob = quote(key.split_whitespace().nth(1).unwrap_or_default());
    RemoteCommand {
        key: "agent.retire_key".into(),
        script: format!(
            "set -eu\ncd /\nrm -f /var/lib/sokmo/imports\nrunuser -u sokmo -- /usr/bin/dash -c {0} retire /home/sokmo/.ssh {blob}\nexec /usr/bin/dash -c {0} retire /root/.ssh {blob}",
            quote(filter)
        ),
        display: "Retire the panel bootstrap key".into(),
        stdin: None,
        timeout: std::time::Duration::from_secs(30),
    }
}

/// Check the last rename over the agent when root may already be unavailable.
pub fn retirement() -> RemoteCommand {
    RemoteCommand {
        key: "agent.retirement".into(),
        script: format!("{HELPER} retirement"),
        display: "Check bootstrap key retirement".into(),
        stdin: None,
        timeout: std::time::Duration::from_secs(30),
    }
}

/// Verify the new key and sudo policy over a separate connection.
pub fn version() -> RemoteCommand {
    RemoteCommand {
        key: "agent.version".into(),
        script: format!("{HELPER} version"),
        display: "Check the agent protocol".into(),
        stdin: None,
        timeout: std::time::Duration::from_secs(30),
    }
}

/// The most developer SSH keys one site accepts.
pub const MAX_SITE_KEYS: usize = 50;

/// Key types a site accepts. DSA is gone from OpenSSH; RSA stays for older laptops.
const SSH_KEY_TYPES: [&str; 7] = [
    "ssh-ed25519",
    "sk-ssh-ed25519@openssh.com",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp384",
    "ecdsa-sha2-nistp521",
    "sk-ecdsa-sha2-nistp256@openssh.com",
    "ssh-rsa",
];

/// One public key line, `type base64 [comment]`, with nothing else: no options (the helper adds
/// its own), no second line, and a comment of plain characters. The panel parses keys properly
/// first; this is the shape the helper checks again before it writes them.
pub fn is_ssh_key_line(line: &str) -> bool {
    let parts: Vec<&str> = line.split(' ').collect();
    let (kind, blob, comment) = match parts.as_slice() {
        [kind, blob] => (*kind, *blob, ""),
        [kind, blob, comment] => (*kind, *blob, *comment),
        _ => return false,
    };
    SSH_KEY_TYPES.contains(&kind)
        && (16..=2048).contains(&blob.len())
        && blob
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        && comment.len() <= 100
        && comment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'@' | b'.' | b'_' | b'+' | b'-'))
}

/// The developer keys that may log in as a site's user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteKeys {
    /// One `type base64 [comment]` line per key.
    pub keys: Vec<String>,
}

impl SiteKeys {
    /// Checks the count and every line.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.keys.len() > MAX_SITE_KEYS {
            return Err(ValidationError::TooManySshKeys(MAX_SITE_KEYS));
        }
        if self.keys.iter().all(|key| is_ssh_key_line(key)) {
            Ok(())
        } else {
            Err(ValidationError::SshKey)
        }
    }
}

/// Replaces the developer keys of site `id` with `keys` (empty takes SSH access away).
pub fn site_keys(id: u64, keys: Vec<String>) -> Result<RemoteCommand, ValidationError> {
    let request = SiteKeys { keys };
    request.validate()?;
    Ok(RemoteCommand {
        key: "site.keys".into(),
        display: format!("set {} SSH key(s) for site {id}", request.keys.len()),
        script: format!("{HELPER} site keys {id}"),
        stdin: Some(serde_json::to_vec(&request).map_err(|_| ValidationError::SshKey)?),
        timeout: std::time::Duration::from_secs(60),
    })
}

#[cfg(test)]
mod key_tests {
    use super::*;

    #[test]
    fn only_plain_supported_key_lines_pass() {
        let blob = "AAAAC3NzaC1lZDI1NTE5AAAAIHGyPZOZ7RwcsKpAgGTF20qbMR";
        assert!(is_ssh_key_line(&format!("ssh-ed25519 {blob} dev@laptop")));
        assert!(is_ssh_key_line(&format!("ssh-ed25519 {blob}")));
        for bad in [
            format!("command=\"sh\" ssh-ed25519 {blob}"),
            format!("ssh-dss {blob}"),
            format!("ssh-ed25519 {blob} dev@laptop\nssh-ed25519 {blob}"),
            format!("ssh-ed25519 {blob} two words"),
            format!("ssh-ed25519 {blob} $(id)"),
            "ssh-ed25519 short".to_owned(),
        ] {
            assert!(!is_ssh_key_line(&bad), "{bad}");
        }
        let many = SiteKeys {
            keys: vec![format!("ssh-ed25519 {blob}"); MAX_SITE_KEYS + 1],
        };
        assert_eq!(many.validate(), Err(ValidationError::TooManySshKeys(MAX_SITE_KEYS)));
    }
}
