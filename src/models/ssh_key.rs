use laravel::auth::{Access, policy};
use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use sokmo_engine::agent::is_ssh_key_line;

use crate::models::{Site, TeamRole, User, team_access};

/// A person's public key, available for site grants or owner access during server setup.
#[model(route_key = "public_id")]
pub struct SshKey {
    pub id: u64,
    /// The ID in URLs: a version 7 UUID the database assigns.
    #[default]
    pub public_id: Uuid,
    pub user_id: u64,
    pub name: String,
    /// One line, `type base64 comment`, normalised by [`parse_public_key`].
    pub public_key: String,
    /// `SHA256:...`, as `ssh-keygen -l` prints it.
    pub fingerprint: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub user: BelongsTo<User>,
}

/// A key allowed to log in as a site's user.
#[model]
pub struct SiteSshKey {
    pub id: u64,
    pub site_id: u64,
    pub ssh_key_id: u64,
    pub granted_by_id: Option<u64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
    #[belongs_to]
    pub ssh_key: BelongsTo<SshKey>,
}

/// A pasted public key, checked and rewritten as one plain line with its fingerprint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedKey {
    pub line: String,
    pub fingerprint: String,
}

/// Parses what someone pasted from `~/.ssh/id_ed25519.pub`. Refuses anything with options
/// (`command=...`), more than one key, a DSA or short RSA key, or an odd comment. The comment is
/// kept when it is plain, and dropped otherwise.
pub fn parse_public_key(pasted: &str) -> Result<ParsedKey, &'static str> {
    let text = pasted.trim();
    if pasted.contains(['\r', '\t']) || text.lines().count() != 1 {
        return Err("Paste one public key, on one line.");
    }
    let key = ssh_key::PublicKey::from_openssh(text).map_err(
        |_| "That is not an SSH public key. Paste the contents of a .pub file, such as ~/.ssh/id_ed25519.pub.",
    )?;
    if let ssh_key::public::KeyData::Rsa(rsa) = key.key_data()
        && rsa.key_size() < 3072
    {
        return Err("RSA keys must be at least 3072 bits. An ed25519 key is shorter and stronger.");
    }
    let mut key = key;
    let comment = key.comment().as_bytes().to_vec();
    let plain = comment.len() <= 100
        && comment
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'@' | b'.' | b'_' | b'+' | b'-'));
    if !plain {
        key.set_comment("");
    }
    let line = key.to_openssh().map_err(|_| "That key could not be read.")?;
    let line = line.trim().to_owned();
    if !is_ssh_key_line(&line) {
        return Err("That key type is not supported. Use ed25519, ECDSA or RSA (3072 bits or more).");
    }
    Ok(ParsedKey {
        line,
        fingerprint: key.fingerprint(ssh_key::HashAlg::Sha256).to_string(),
    })
}

pub struct SshKeyPolicy;

#[policy]
impl SshKeyPolicy {
    /// People manage their own keys.
    pub async fn delete(user: &User, key: &SshKey) -> laravel::Result<Access> {
        Ok(if key.user_id == user.id {
            Access::allow()
        } else {
            Access::deny_as_not_found()
        })
    }

    /// Owners and admins decide who may log in to a site's server account.
    pub async fn grant(user: &User, site: &Site) -> laravel::Result<Access> {
        team_access(user, site.team_id, TeamRole::can_manage).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ED25519: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHGyPZOZ7RwcsKpAgGTF20qbMR/+iyB0Ro2LjbvrAfBv dev@laptop";

    #[test]
    fn a_pasted_key_becomes_one_plain_line_with_its_fingerprint() {
        let parsed = parse_public_key(&format!("  {ED25519}\n")).unwrap();
        assert_eq!(parsed.line, ED25519);
        assert!(parsed.fingerprint.starts_with("SHA256:"), "{}", parsed.fingerprint);
    }

    #[test]
    fn options_extra_lines_and_junk_are_refused() {
        for bad in [
            format!("command=\"sh\" {ED25519}"),
            format!("from=\"192.0.2.1\" {ED25519}"),
            format!("restrict {ED25519}"),
            ED25519.replace("ssh-ed25519", "ssh-ed25519-cert-v01@openssh.com"),
            format!("{ED25519}\r\n{ED25519}"),
            format!("{ED25519}\r\n"),
            ED25519.replace("dev@laptop", "dev\tlaptop"),
            ED25519.replacen(' ', "\t", 1),
            format!("{ED25519}\n{ED25519}"),
            "not a key".to_owned(),
            String::new(),
        ] {
            assert!(parse_public_key(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rsa_2048_is_too_short() {
        use base64ct::{Base64, Encoding};
        // SSH strings for the algorithm, public exponent and a 2048-bit modulus.
        let mut blob = b"\0\0\0\x07ssh-rsa\0\0\0\x03\x01\0\x01\0\0\x01\x01\0".to_vec();
        blob.extend([0xff; 256]);
        let key = format!("ssh-rsa {}", Base64::encode_string(&blob));
        assert!(parse_public_key(&key).unwrap_err().contains("3072"));
    }

    #[test]
    fn an_odd_comment_is_dropped_not_kept() {
        let key = ED25519.replace("dev@laptop", "$(id)");
        let parsed = parse_public_key(&key).unwrap();
        assert!(!parsed.line.contains("$(id)"));
    }
}
