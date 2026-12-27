//! The keys that sign the package sources.
//!
//! The setup of a server puts most of them there once. A key ends one day, and then the server gets no
//! updates from that source and still looks healthy. So the agent brings the current ones, and a server
//! needs only a newer agent. The keys of PHP, MySQL and MariaDB stand with their programs.
//! `scripts/check-source-keys.sh` looks at all of them every day.

use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;

use anyhow::{Context, Result, anyhow, ensure};
use base64::{Engine, prelude::BASE64_STANDARD};

use crate::database::program::{MARIADB, MYSQL};
use crate::host::Host;
use crate::php;

const GPG: &str = "/usr/bin/gpg";

struct SourceKey {
    /// The file with the source. Without it, or when somebody else wrote it, the key is not ours to change.
    source: &'static str,
    path: &'static str,
    armored: &'static str,
}

const KEYS: [SourceKey; 4] = [
    SourceKey {
        source: "/etc/apt/sources.list.d/sokmo.list",
        path: "/usr/share/keyrings/sokmo-archive-keyring.gpg",
        armored: sokmo_engine::agent::APT_KEY,
    },
    SourceKey {
        source: "/etc/apt/sources.list.d/nginx.list",
        path: "/usr/share/keyrings/nginx-archive-keyring.gpg",
        armored: include_str!("keys/nginx.asc"),
    },
    SourceKey {
        source: "/etc/apt/sources.list.d/caddy-stable.list",
        path: "/usr/share/keyrings/caddy-stable-archive-keyring.gpg",
        armored: include_str!("keys/caddy.asc"),
    },
    SourceKey {
        source: "/etc/apt/sources.list.d/pgdg.sources",
        path: "/usr/share/postgresql-common/pgdg/apt.postgresql.org.asc",
        armored: include_str!("keys/postgresql.asc"),
    },
];

/// Puts the keys in place that are better than those on the server. Whether one changed, also when another
/// one failed.
pub fn renew(host: &impl Host, now: u64) -> (bool, Result<()>) {
    let mut changed = false;
    let mut failed = Vec::new();
    for key in &KEYS {
        match key.renew(host, now) {
            Ok(true) => {
                eprintln!("{}: has the current key", key.path);
                changed = true;
            }
            Ok(false) => {}
            Err(error) => failed.push(format!("{}: {error:#}", key.path)),
        }
    }
    let result = match failed.is_empty() {
        true => Ok(()),
        false => Err(anyhow!("Could not renew a key: {}", failed.join("; "))),
    };
    (changed, result)
}

impl SourceKey {
    fn is_ours(&self, source: &str) -> bool {
        (source.contains("Managed by Sokmo") || source == crate::system::APT_SOURCE)
            && signed_by(source).contains(&self.path)
    }

    fn renew(&self, host: &impl Host, now: u64) -> Result<bool> {
        if !host.config(self.source)?.is_some_and(|source| self.is_ours(&source)) {
            return Ok(false);
        }
        let ours = keys(&listing(host, None, self.armored.as_bytes())?);
        let there = if host.config_lossy(self.path)?.is_none_or(|file| file.is_empty()) {
            Vec::new()
        } else {
            // An error says nothing about the file: gpg can have been killed. A newer key may be in it.
            let there = keys(&listing(host, Some(self.path), &[])?);
            ensure!(!there.is_empty(), "The file has no key that this agent can read");
            there
        };
        if !is_better(&ours, &there, now) {
            return Ok(false);
        }
        // apt goes by the end of the name.
        if self.path.ends_with(".asc") {
            host.install(self.path, Some(self.armored))?;
        } else {
            host.install_data(self.path, &dearmored(self.armored)?)?;
        }
        Ok(true)
    }
}

/// Whether a new agent brings the next key of a file with sources. The PHP and database modules renew theirs.
pub fn is_renewed(file: &str, source: &str) -> bool {
    let is_file = |path: &str| path.rsplit('/').next() == file.rsplit('/').next();
    let named = signed_by(source);
    KEYS.iter().any(|key| is_file(key.source) && key.is_ours(source))
        || [
            (php::SOURCE_PATH, php::KEY_PATH),
            (MYSQL.source_path, MYSQL.key_path),
            (MARIADB.source_path, MARIADB.key_path),
        ]
        .iter()
        .any(|(source, key)| is_file(source) && named.contains(key))
}

/// When the last of the keys ends that a file with sources names. `None` when one has no end, or when
/// nobody can say.
pub fn end(host: &impl Host, source: &str) -> Option<u64> {
    let mut found = Vec::new();
    for path in signed_by(source) {
        found.extend(keys(&listing(host, Some(path), &[]).ok()?));
    }
    found.iter().map(|key| key.ends).max().filter(|end| *end != NEVER)
}

/// What gpg says about a file with keys, or about `input`.
pub fn listing(host: &impl Host, file: Option<&str>, input: &[u8]) -> Result<String> {
    // Without this and `--quiet`, each look fills the log of the server with warnings. With the trust model
    // "always", gpg 2.4.4 of Ubuntu 24.04 cannot read a key that ended.
    let home = tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir()?;
    let home = home.path().to_str().context("Invalid temporary directory")?;
    let mut args = vec![
        "--batch",
        "--quiet",
        "--trust-model",
        "direct",
        "--homedir",
        home,
        "--no-keyring",
        "--show-keys",
        "--with-colons",
    ];
    args.extend(file);
    host.run(GPG, &args, input, &[0])
}

/// The files with keys that a source names, in both formats of apt.
fn signed_by(source: &str) -> Vec<&str> {
    let mut found = Vec::new();
    for line in source.lines().filter(|line| !line.starts_with('#')) {
        let value = match line.split_once("signed-by=") {
            Some((_, rest)) => rest.split([' ', ']']).next().unwrap_or_default(),
            None => match line.split_once(':') {
                Some((name, value)) if name.eq_ignore_ascii_case("signed-by") => value,
                _ => continue,
            },
        };
        // It can also be a fingerprint or the key itself.
        found.extend(value.split([' ', ',']).filter(|part| part.starts_with('/')));
    }
    found
}

const NEVER: u64 = u64::MAX;

/// A key that signs: a primary key, or one of its subkeys.
#[derive(Debug, PartialEq, Eq)]
struct Key {
    fingerprint: String,
    /// The last moment at which it can sign.
    ends: u64,
}

/// Whether something gets better and no valid key is lost with `ours` in the place of `there`. A server can
/// have a newer key than this agent: from a newer panel, or from a package of the maker.
fn is_better(ours: &[Key], there: &[Key], now: u64) -> bool {
    // Each valid key of the first, as long as the second has it. `None` is less than any time.
    let ends = |keys: &[Key], one: &Key| {
        let same = keys.iter().find(|key| key.fingerprint == one.fingerprint);
        same.map(|key| key.ends)
    };
    let missing = |from: &[Key], other: &[Key]| {
        from.iter()
            .any(|key| key.ends > now && ends(other, key) < Some(key.ends))
    };
    missing(ours, there) && !missing(there, ours)
}

/// Reads `gpg --with-colons`. Whoever has subkeys for signing signs with those, as Caddy does.
fn keys(listing: &str) -> Vec<Key> {
    let mut found: Vec<(Key, Vec<Key>)> = Vec::new();
    for line in listing.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        let field = |at: usize| fields.get(at).copied().unwrap_or_default();
        let key = || Key {
            fingerprint: String::new(),
            // One that somebody took back signs nothing.
            ends: if field(1) == "r" {
                0
            } else {
                field(6).parse().unwrap_or(NEVER)
            },
        };
        match (field(0), found.last_mut()) {
            ("pub", _) => found.push((key(), Vec::new())),
            ("sub", Some((primary, subkeys))) if field(11).contains('s') && field(1) != "r" => {
                let mut key = key();
                key.ends = key.ends.min(primary.ends);
                subkeys.push(key);
            }
            // It stands below the key that it belongs to.
            ("fpr", Some((primary, subkeys))) => {
                let open = std::iter::once(primary)
                    .chain(subkeys)
                    .find(|key| key.fingerprint.is_empty());
                if let Some(key) = open {
                    key.fingerprint = field(9).into();
                }
            }
            _ => {}
        }
    }
    found
        .into_iter()
        .flat_map(|(primary, subkeys)| if subkeys.is_empty() { vec![primary] } else { subkeys })
        .collect()
}

/// The bytes of a key between the lines of text around it.
fn dearmored(armored: &str) -> Result<Vec<u8>> {
    let (_, body) = armored.split_once("\n\n").context("The built-in key has no start")?;
    let text: String = body
        .lines()
        // The last line before the end is a checksum, which begins with this sign.
        .take_while(|line| !line.starts_with(['-', '=']))
        .collect();
    Ok(BASE64_STANDARD.decode(text)?)
}

#[cfg(test)]
mod tests;
