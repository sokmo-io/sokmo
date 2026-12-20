//! The SSH key pair Sokmo logs in to a server with.
//!
//! Each server gets its own ed25519 key pair, generated in-process with the RustCrypto `ssh-key`
//! crate when the server is added: no `ssh-keygen` process and no key file on disk. The private key
//! is stored encrypted in `servers.ssh_private_key`. Enrollment generates a separate key in
//! `servers.agent_private_key`. Each touches disk only as a mode-600
//! temporary file while a command runs (see [`crate::services::remote`]).
//!
//! It also reads the server's own host key, which Sokmo pins on first contact: [`known_host_key`]
//! takes it from the `known_hosts` line `ssh` wrote, and [`fingerprint`] gives the `SHA256:...` form
//! that `ssh-keygen -l` prints on the server.

use base64ct::{Base64, Base64Unpadded, Encoding};
use sha2::{Digest, Sha256};
use ssh_key::getrandom::SysRng;
use ssh_key::rand_core::UnwrapErr;
use ssh_key::{Algorithm, LineEnding, PrivateKey};

/// A new key pair in OpenSSH format.
pub struct KeyPair {
    /// The `-----BEGIN OPENSSH PRIVATE KEY-----` block.
    pub private_key: String,
    /// The `ssh-ed25519 AAAA... comment` line for `authorized_keys`.
    pub public_key: String,
}

/// Generates an ed25519 key pair. `comment` ends the public key line, such as `sokmo@web-1`.
pub fn generate(comment: &str) -> laravel::Result<KeyPair> {
    let mut key = PrivateKey::random(&mut UnwrapErr(SysRng), Algorithm::Ed25519).map_err(key_error)?;
    key.set_comment(comment);

    Ok(KeyPair {
        private_key: key.to_openssh(LineEnding::LF).map_err(key_error)?.to_string(),
        public_key: key.public_key().to_openssh().map_err(key_error)?,
    })
}

/// Recover the same public key after an interrupted bootstrap.
pub fn public_key(private: &str) -> laravel::Result<String> {
    PrivateKey::from_openssh(private)
        .map_err(key_error)?
        .public_key()
        .to_openssh()
        .map_err(key_error)
}

/// The key of a `known_hosts` line, as `<type> <base64>`: the host names, any comment and any
/// `@marker` line are left out. `None` when the line holds no well-formed key.
pub fn known_host_key(line: &str) -> Option<String> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') || line.starts_with('@') {
        return None;
    }
    let mut fields = line.split_whitespace();
    let (_hosts, kind, blob) = (fields.next()?, fields.next()?, fields.next()?);
    let kind_ok = kind.len() <= 64
        && kind
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.' | b'@'));
    if !kind_ok || Base64::decode_vec(blob).map_or(true, |bytes| bytes.is_empty()) {
        return None;
    }
    Some(format!("{kind} {blob}"))
}

/// The `SHA256:...` fingerprint of an OpenSSH public key (`<type> <base64> [comment]`), the same
/// text `ssh-keygen -lf <key>.pub` prints.
pub fn fingerprint(public_key: &str) -> Option<String> {
    let blob = public_key.split_whitespace().nth(1)?;
    let bytes = Base64::decode_vec(blob).ok()?;
    Some(format!(
        "SHA256:{}",
        Base64Unpadded::encode_string(&Sha256::digest(&bytes))
    ))
}

fn key_error(error: ssh_key::Error) -> laravel::Error {
    laravel::Error::msg(format!("could not generate the SSH key: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_a_matching_openssh_key_pair() {
        let pair = generate("sokmo@web-1").unwrap();

        assert!(pair.private_key.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----"));
        assert!(pair.public_key.starts_with("ssh-ed25519 AAAA"));
        assert!(pair.public_key.ends_with(" sokmo@web-1"));

        let parsed = PrivateKey::from_openssh(&pair.private_key).unwrap();
        assert_eq!(parsed.public_key().to_openssh().unwrap(), pair.public_key);
        assert_ne!(generate("x").unwrap().private_key, pair.private_key);
    }

    #[test]
    fn reads_a_known_hosts_line_and_fingerprints_it_like_ssh_keygen() {
        let pair = generate("root@web-1").unwrap();
        let line = format!("[203.0.113.10]:2222 {}", pair.public_key);
        let key = known_host_key(&line).unwrap();
        assert!(key.starts_with("ssh-ed25519 AAAA") && !key.contains("root@web-1"));

        let expected = PrivateKey::from_openssh(&pair.private_key)
            .unwrap()
            .public_key()
            .fingerprint(ssh_key::HashAlg::Sha256)
            .to_string();
        assert_eq!(fingerprint(&key).unwrap(), expected);
        assert!(expected.starts_with("SHA256:"));

        for bad in [
            "",
            "# comment",
            "@revoked * ssh-ed25519 AAAA",
            "host ssh-ed25519",
            "host ssh-ed25519 !!!",
            "host SSH;id AAAA",
        ] {
            assert_eq!(known_host_key(bad), None, "{bad:?}");
        }
    }
}
