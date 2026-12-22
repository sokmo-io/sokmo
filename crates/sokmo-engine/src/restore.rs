//! Restoring a backup beside a site's database, and changing the two over.
//!
//! Each is a job of its own ([`crate::job`]). The site's database keeps its name and its data until
//! a person switches. Every other copy has a dated name and a comment that says whose it is, so
//! nothing without that comment is ever renamed over or removed.

use serde::{Deserialize, Serialize};

use crate::database::is_identifier;

/// The first sokmo-agent that restores. An older one answers "Invalid job request".
pub const RESTORE_AGENT: (u64, u64, u64) = (0, 15, 0);

/// A backup to read, and the key of this one file. The team's private key stays in the panel.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Download {
    /// A signed URL that reads this one object.
    pub url: String,
    /// The size of the object.
    pub bytes: u64,
    /// The key inside the file's age header, in hex. It opens this backup and no other.
    pub file_key: String,
}

impl Download {
    /// The URL ends up in curl's settings, where a quote or a line break would add one.
    pub(crate) fn valid(&self) -> bool {
        plain_url(&self.url) && self.bytes > 0 && self.key().is_some()
    }

    /// The key as bytes.
    pub fn key(&self) -> Option<[u8; 16]> {
        let digits = self.file_key.as_bytes();
        if digits.len() != 32 || !digits.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return None;
        }
        let mut key = [0; 16];
        for (byte, pair) in key.iter_mut().zip(self.file_key.as_bytes().chunks(2)) {
            *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
        }
        Some(key)
    }
}

pub(crate) fn plain_url(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://"))
        && url.len() <= 4096
        && url.contains('?')
        && url.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\'))
}

/// What a copy of a site's database is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Copy {
    /// Made from a backup.
    Restored,
    /// The database the site used before a switch.
    Before,
}

/// The name of a copy: `shop_restored_20261223_040506`. `time` is `YYYYMMDD_HHMMSS`.
pub fn copy_name(database: &str, copy: Copy, time: &str) -> String {
    let word = match copy {
        Copy::Restored => "restored",
        Copy::Before => "before",
    };
    format!("{database}_{word}_{time}")
}

/// Whether `name` is one that [`copy_name`] makes for this database.
pub fn is_copy_name(name: &str, database: &str) -> bool {
    let time = name.strip_prefix(database).and_then(|rest| {
        rest.strip_prefix("_restored_")
            .or_else(|| rest.strip_prefix("_before_"))
    });
    is_identifier(database)
        && name.len() <= 63
        && time.is_some_and(|time| {
            time.len() == 15
                && time
                    .bytes()
                    .enumerate()
                    .all(|(at, b)| if at == 8 { b == b'_' } else { b.is_ascii_digit() })
        })
}

/// What a restore made, counted in the new database.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Restored {
    /// Its tables, without those of extensions.
    pub tables: u32,
    /// The rows in all of them.
    pub rows: u64,
    /// Its size on disk.
    pub bytes: u64,
}

/// Disk space, when there is too little of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Space {
    /// What the restore needs, as far as the server can tell before.
    pub needed: u64,
    /// What is free now.
    pub free: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_has_the_name_of_its_database_and_a_time() {
        let name = copy_name("shop", Copy::Restored, "20261223_040506");
        assert_eq!(name, "shop_restored_20261223_040506");
        assert!(is_copy_name(&name, "shop"));
        assert!(is_copy_name(
            &copy_name("site_12", Copy::Before, "20261223_040506"),
            "site_12"
        ));
        let longest = "a".repeat(32);
        assert!(is_copy_name(
            &copy_name(&longest, Copy::Restored, "20261223_040506"),
            &longest
        ));
        for bad in [
            "shop",
            "postgres",
            "shop_restored_",
            "shop_restored_20261223-040506",
            "shop_restored_20261223_04050x",
            "shop_restored_20261223_0405067",
            "shop_kept_20261223_040506",
            "shop2_restored_20261223_040506",
            "shop_restored_20261223_040506\"",
        ] {
            assert!(!is_copy_name(bad, "shop"), "{bad}");
        }
        assert!(!is_copy_name("a\"_before_20261223_040506", "a\""));
    }

    #[test]
    fn a_file_key_is_sixteen_bytes_in_one_spelling() {
        let download = |file_key: &str| Download {
            url: "https://s3.example.com/acme/shop.dump.age?X-Amz-Expires=60".into(),
            bytes: 1,
            file_key: file_key.into(),
        };
        let good = download("000102030405060708090a0b0c0d0eff");
        assert!(good.valid());
        assert_eq!(good.key().map(|key| (key[1], key[15])), Some((1, 255)));
        for bad in [
            "",
            "00",
            "000102030405060708090A0B0C0D0EFF",
            "+00102030405060708090a0b0c0d0eff",
        ] {
            assert!(!download(bad).valid(), "{bad}");
        }
        for (at, edit) in [
            (|d| d.bytes = 0) as fn(&mut Download),
            |d| d.url += "\"\noutput = \"/etc/passwd",
            |d| d.url += " ",
            |d| d.url = "file:///etc/shadow?".into(),
        ]
        .into_iter()
        .enumerate()
        {
            let mut bad = good.clone();
            edit(&mut bad);
            assert!(!bad.valid(), "{at}");
        }
    }
}
