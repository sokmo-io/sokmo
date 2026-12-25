//! Reads the start of a backup file, so a server gets the key of that one file and never the team's.

use std::cell::RefCell;

use age::secrecy::ExposeSecret;
use age::{DecryptError, Decryptor, Identity};
use age_core::format::{FileKey, Stanza};
use sha2::{Digest, Sha256};

#[derive(Debug, PartialEq, Eq)]
pub enum Unopened {
    /// It is not an age file, or its start is gone.
    Damaged,
    /// It was made for another key.
    OtherKey,
}

/// Unwraps with the team's key and remembers what came out.
struct Watched<'a> {
    team: &'a age::x25519::Identity,
    found: RefCell<Option<String>>,
}

impl Identity for Watched<'_> {
    fn unwrap_stanza(&self, stanza: &Stanza) -> Option<Result<FileKey, DecryptError>> {
        let key = self.team.unwrap_stanza(stanza)?;
        if let Ok(key) = &key {
            let hex = key.expose_secret().iter().map(|byte| format!("{byte:02x}")).collect();
            self.found.replace(Some(hex));
        }
        Some(key)
    }
}

/// The key inside the header, in hex. It opens this file and no other. `start` needs the header and
/// a few bytes more, which may be read as text: only the header is used.
pub fn file_key(start: &str, private_key: &str) -> Result<String, Unopened> {
    let team: age::x25519::Identity = private_key.parse().map_err(|_| Unopened::OtherKey)?;
    let watched = Watched {
        team: &team,
        found: RefCell::default(),
    };
    let sealed = Decryptor::new(start.as_bytes()).map_err(|_| Unopened::Damaged)?;
    match sealed.decrypt(std::iter::once(&watched as _)) {
        Ok(_) => watched.found.into_inner().ok_or(Unopened::OtherKey),
        Err(DecryptError::NoMatchingKeys) => Err(Unopened::OtherKey),
        Err(_) => Err(Unopened::Damaged),
    }
}

/// What the panel remembers of a file's key. The key is 128 random bits, so nobody finds it from this.
pub fn seal(file_key: &str) -> String {
    hex::encode(Sha256::digest(format!("sokmo backup {file_key}")))
}

#[cfg(test)]
#[expect(deprecated)]
mod tests {
    use std::io::Write;

    use super::*;

    fn sealed(recipient: &age::x25519::Recipient) -> Vec<u8> {
        let mut file = Vec::new();
        let encryptor = age::Encryptor::with_recipients(std::iter::once(recipient as _)).unwrap();
        let mut writer = encryptor.wrap_output(&mut file).unwrap();
        writer.write_all(&[0xff; 5000]).unwrap();
        writer.finish().unwrap();
        file
    }

    #[test]
    fn only_the_teams_key_finds_the_key_of_a_file() {
        let (team, other) = (age::x25519::Identity::generate(), age::x25519::Identity::generate());
        let secret = |key: &age::x25519::Identity| key.to_string().expose_secret().to_owned();
        let files = [sealed(&team.to_public()), sealed(&team.to_public())];
        let start = |file: &[u8]| String::from_utf8_lossy(file).into_owned();

        let keys = files
            .each_ref()
            .map(|file| file_key(&start(file), &secret(&team)).unwrap());
        assert!(keys.iter().all(|key| key.len() == 32) && keys[0] != keys[1]);
        assert_eq!(file_key(&start(&files[0]), &secret(&other)), Err(Unopened::OtherKey));
        for damaged in ["", "PGDMP", &start(&files[0])[..60]] {
            assert_eq!(file_key(damaged, &secret(&team)), Err(Unopened::Damaged), "{damaged}");
        }
        let changed = start(&files[0]).replacen("--- ", "--- A", 1);
        assert_eq!(file_key(&changed, &secret(&team)), Err(Unopened::Damaged));
    }
}
