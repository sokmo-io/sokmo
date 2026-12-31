//! The SSH key pair Sokmo logs in to a server with.
//!
//! Each server gets its own ed25519 key pair, generated in-process with the RustCrypto `ssh-key`
//! crate when the server is added: no `ssh-keygen` process and no key file on disk. The private key
//! is stored encrypted in `servers.ssh_private_key`. Enrollment generates a separate key in
//! `servers.agent_private_key`. Each touches disk only as a mode-600
//! temporary file while a command runs (see [`crate::services::remote`]).
//!
//! [`known_host_key`] reads a candidate from ssh-keyscan. [`fingerprint`] gives the `SHA256:...` form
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

/// Writes the file as `ops/provision/08-agent.sh` does. `$1` is its only line. Everything that can stop it stands
/// before the first change. It has no single quote, because it goes to `sh -c` in single quotes.
const PUT_KEY_BACK: &str = r#"set -eu;
stop() { echo "Stopped: $1 Nothing was changed." >&2; exit 1; };
dir=/etc/ssh/sokmo; keys=$dir/authorized_keys; file=$keys/sokmo;
[ "$(id -u)" = 0 ] || stop "Run this command as root.";
id sokmo >/dev/null 2>&1 || stop "There is no user sokmo here. Is this the right server?";
[ -x /usr/sbin/sokmo-agent ] || stop "The Sokmo agent is not installed here. Is this the right server?";
[ -d $dir ] || stop "There is no folder $dir here. Is this the right server?";
busy() { stop "Could not get the lock. Try again in a few seconds."; };
trap busy EXIT; exec 9>/run/sokmo-agent.lock; flock -w 5 9; trap - EXIT;
for path in $dir $keys $file; do [ ! -L $path ] || stop "$path is a link. Remove the link first."; done;
[ ! -e $file ] || [ -f $file ] || stop "$file is not a file.";
now=; [ ! -e $file ] || now=$(cat $file);
[ -z "$now" ] || [ "$now" = "$1" ] || stop "Another key is in $file. Another Sokmo may manage this server.";
install -d -o root -g root -m 0755 $dir $keys;
new=$(mktemp $keys/.sokmo.XXXXXX); trap "rm -f $new" EXIT;
printf "%s\n" "$1" > $new; chown root:root $new; chmod 0644 $new; sync $new;
mv -fT $new $file; sync $keys;
echo "Done. The key is back. Sokmo tries again within 5 minutes.""#;

/// The command that a person runs on a server that lost Sokmo's key. `public_key` is the line of [`public_key`].
pub fn repair_command(public_key: &str) -> String {
    format!(
        "sudo sh -c '{}' sokmo {}",
        PUT_KEY_BACK.replace('\n', " "),
        sokmo_engine::shell::quote(&format!("restrict {public_key}"))
    )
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

    fn repair_path(work: &std::path::Path) -> String {
        // macOS has the flock system call but no flock command.
        if cfg!(target_os = "macos") {
            sokmo_engine::runner::write_program(
                work.join("flock"),
                r#"#!/usr/bin/perl
use Fcntl ":flock";
open my $fd, ">&=$ARGV[2]" or die $!;
exit !flock($fd, LOCK_EX | LOCK_NB);
"#,
            )
            .unwrap();
        }
        format!("{}:{}", work.display(), std::env::var("PATH").unwrap())
    }

    /// The real command in a folder of its own, where nobody is root and there is no agent.
    #[test]
    fn the_repair_writes_a_lost_key_and_leaves_another_one() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let work = tempfile::tempdir().unwrap();
        let dir = work.path().join("sokmo");
        let lock = work.path().join("sokmo-agent.lock");
        let (keys, file) = (dir.join("authorized_keys"), dir.join("authorized_keys/sokmo"));
        let pair = generate("sokmo@web-1").unwrap();
        let command = repair_command(&pair.public_key);
        assert!(!command.contains('\n') && !command.contains("PRIVATE"));
        assert!(!PUT_KEY_BACK.contains('\''));
        let path = repair_path(work.path());
        let run = |changes: &[(&str, &str)]| {
            let mut script = command.clone();
            for (from, to) in [
                ("sudo sh", "dash"),
                ("/run/sokmo-agent.lock", lock.to_str().unwrap()),
                ("/etc/ssh/sokmo", dir.to_str().unwrap()),
                ("$(id -u)", "0"),
                ("id sokmo", "true"),
                ("/usr/sbin/sokmo-agent", "/bin/sh"),
                ("install -d -o root -g root -m 0755", "mkdir -p"),
                ("chown root:root", ":"),
                ("mv -fT", "mv -f"),
            ]
            .iter()
            .chain(changes)
            {
                assert!(script.contains(from), "{from}");
                script = script.replace(from, to);
            }
            let output = std::process::Command::new("sh")
                .env("PATH", &path)
                .args(["-c", &script])
                .output()
                .unwrap();
            let said = String::from_utf8([output.stdout, output.stderr].concat()).unwrap();
            (output.status.success(), said)
        };
        let expected = format!("restrict {}\n", pair.public_key);

        let (done, said) = run(&[]);
        assert!(!done && said.contains("There is no folder"), "{said}");
        std::fs::create_dir(&dir).unwrap();
        for (changes, reason) in [
            (("\"0\" = 0", "\"501\" = 0"), "as root"),
            (("true >/dev/null", "false >/dev/null"), "no user sokmo"),
            (("-x /bin/sh", "-x /nothing"), "agent is not installed"),
        ] {
            let (done, said) = run(&[changes]);
            assert!(
                !done && said.contains(reason) && said.contains("Nothing was changed."),
                "{said}"
            );
            assert!(!keys.exists());
        }

        let busy = std::fs::File::create(&lock).unwrap();
        busy.lock().unwrap();
        let (done, said) = run(&[("flock -w 5 9", "flock -w 0 9")]);
        assert!(
            !done && said.contains("lock") && said.contains("Nothing was changed."),
            "{said}"
        );
        assert!(!keys.exists());
        drop(busy);

        // Missing, there already with rights that sshd cannot use, and empty.
        for _ in 0..2 {
            let (done, said) = run(&[]);
            assert!(done && said.starts_with("Done."), "{said}");
            assert_eq!(
                said.trim(),
                "Done. The key is back. Sokmo tries again within 5 minutes."
            );
            assert_eq!(std::fs::read_to_string(&file).unwrap(), expected);
            assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o644);
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        std::fs::write(&file, "\n").unwrap();
        assert!(run(&[]).0);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), expected);

        let other = format!("restrict {}\n", generate("sokmo@other").unwrap().public_key);
        for there in [
            other.clone(),
            format!("{expected}{other}"),
            format!("{}\n", pair.public_key),
        ] {
            std::fs::write(&file, &there).unwrap();
            let (done, said) = run(&[]);
            assert!(!done && said.contains("Another key is in"), "{said}");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), there);
        }
        std::fs::remove_file(&file).unwrap();
        symlink(work.path().join("elsewhere"), &file).unwrap();
        let (done, said) = run(&[]);
        assert!(!done && said.contains("is a link"), "{said}");
        assert_eq!(std::fs::read_dir(&keys).unwrap().count(), 1);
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
