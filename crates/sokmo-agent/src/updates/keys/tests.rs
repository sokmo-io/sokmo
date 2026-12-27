use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use anyhow::bail;

use super::*;

// Real output of gpg about the makers' keys, 26 December 2026.
const CADDY: &str = "pub:-:4096:1:155B6D79CA56EA34:1459530465:::-:::scSC::::::23::0:
fpr:::::::::65760C51EDEA2017CEA2CA15155B6D79CA56EA34:
uid:-::::1459530465::5DC4EF9D2C43F76F794A3D222C63D6FFA263435E::Caddy Web Server <contact@caddyserver.com>::
sub:e:2048:1:5884A18B779C85D1:1459530465:1711818465:::::e::::::23:
fpr:::::::::15136FB52CCAE0C37FD951B45884A18B779C85D1:
sub:e:2048:1:531A6B20FA058A70:1459530465:1711818465:::::sa::::::23:
fpr:::::::::D59FC5219C50B989D95FCE4E531A6B20FA058A70:
";
const CADDY_NOW: &str = "sub:-:4096:1:ABA1F9B8875A6661:1609276560::::::s::::::23:
fpr:::::::::2F5C3BE9886ACD2913299EFBABA1F9B8875A6661:
";
const PHP: &str = "pub:-:3072:1:B188E2B695BD4743:1552904095:1833274803::-:::scESC::::::23::0:
fpr:::::::::15058500A0235D97F5D10063B188E2B695BD4743:
sub:-:3072:1:B214EAC28059B8AC:1552904095:1833274801:::::e::::::23:
fpr:::::::::45BEA3E529112086C622F8A4B214EAC28059B8AC:
";
const NOW: u64 = 1_798_240_000;
const CADDY_KEY: &str = "/usr/share/keyrings/caddy-stable-archive-keyring.gpg";
const CADDY_SOURCE: &str = "/etc/apt/sources.list.d/caddy-stable.list";
const CADDY_LINE: &str = "# Managed by Sokmo.
deb [signed-by=/usr/share/keyrings/caddy-stable-archive-keyring.gpg] https://dl.cloudsmith.io/public/caddy/stable/deb/debian any-version main
";

/// A server with Caddy.
struct Server {
    files: RefCell<HashMap<String, String>>,
    /// What gpg says about the key that is there. Empty: it cannot read it.
    there: RefCell<String>,
    written: RefCell<Vec<(String, Vec<u8>)>>,
    is_missing: Cell<bool>,
    is_empty: Cell<bool>,
}

impl Server {
    fn new(source: &str, there: &str) -> Self {
        Self {
            files: RefCell::new([(CADDY_SOURCE.to_owned(), source.to_owned())].into()),
            there: RefCell::new(there.into()),
            written: RefCell::default(),
            is_missing: Cell::new(false),
            is_empty: Cell::new(false),
        }
    }
}

impl Host for Server {
    fn exists(&self, path: &str) -> Result<bool> {
        Ok(path == CADDY_KEY && !self.is_missing.get())
    }

    fn config(&self, path: &str) -> Result<Option<String>> {
        Ok(self.files.borrow().get(path).cloned())
    }

    fn config_lossy(&self, path: &str) -> Result<Option<String>> {
        assert_eq!(path, CADDY_KEY);
        Ok((!self.is_missing.get()).then(|| if self.is_empty.get() { "" } else { "some keys" }.into()))
    }

    fn install_data(&self, path: &str, data: &[u8]) -> Result<()> {
        self.written.borrow_mut().push((path.into(), data.into()));
        *self.there.borrow_mut() = format!("{CADDY}{CADDY_NOW}");
        Ok(())
    }

    fn run(&self, program: &str, args: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
        ensure!(program == GPG, "unexpected {program}");
        if args.last() == Some(&CADDY_KEY) {
            let there = self.there.borrow().clone();
            ensure!(!there.is_empty(), "no valid OpenPGP data found");
            // gpg 2.4.4 of Ubuntu 24.04 ends there, and reads the other keys.
            let is_ended = there.lines().any(|line| line.starts_with("pub:e:"));
            ensure!(!is_ended || !args.contains(&"always"), "can't open 'trustdb.gpg'");
            return Ok(there);
        }
        if input == include_bytes!("caddy.asc") {
            return Ok(format!("{CADDY}{CADDY_NOW}"));
        }
        bail!("unexpected {args:?}")
    }
}

fn renewed(host: &Server, now: u64) -> bool {
    renew(host, now).0
}

#[test]
fn a_key_ends_with_what_signs() {
    // The two subkeys of 2016 ended. The primary key has no end, but nothing is signed with it.
    let old = keys(CADDY);
    assert_eq!((old.len(), old[0].ends), (1, 1_711_818_465));
    assert_eq!(old[0].fingerprint, "D59FC5219C50B989D95FCE4E531A6B20FA058A70");
    let now = keys(&format!("{CADDY}{CADDY_NOW}"));
    assert_eq!((now.len(), now[1].ends), (2, NEVER));
    // One that somebody took back does not count.
    let revoked = CADDY_NOW.replace("sub:-:", "sub:r:");
    assert_eq!(keys(&format!("{CADDY}{revoked}"))[0].ends, 1_711_818_465);
    // The subkey of PHP is for something else, so the primary key signs.
    assert_eq!(keys(PHP)[0].ends, 1_833_274_803);
    assert_eq!(keys(&format!("{PHP}{CADDY}")).len(), 2);
    assert!(keys("").is_empty());
}

#[test]
fn both_formats_of_apt_name_their_keys() {
    let path = "/usr/share/keyrings/one.gpg";
    for source in [
        "deb [signed-by=/usr/share/keyrings/one.gpg] https://example.com stable main\n",
        "deb [arch=amd64 signed-by=/usr/share/keyrings/one.gpg arch-=i386] https://example.com stable main\n",
        "Types: deb\nURIs: https://example.com\nSigned-By: /usr/share/keyrings/one.gpg\n",
        "signed-by:/usr/share/keyrings/one.gpg\n",
    ] {
        assert_eq!(signed_by(source), [path], "{source}");
    }
    assert_eq!(
        signed_by("deb [signed-by=/a.gpg,/b.asc] https://example.com x y"),
        ["/a.gpg", "/b.asc"]
    );
    for source in [
        "# deb [signed-by=/usr/share/keyrings/one.gpg] https://example.com stable main\n",
        "deb https://example.com stable main\n",
        "Signed-By:\n -----BEGIN PGP PUBLIC KEY BLOCK-----\n",
        "Signed-By: 65760C51EDEA2017CEA2CA15155B6D79CA56EA34\n",
    ] {
        assert!(signed_by(source).is_empty(), "{source}");
    }
}

#[test]
fn an_ended_or_missing_key_is_replaced_once() {
    let ended = Server::new(CADDY_LINE, CADDY);
    let empty = Server::new(CADDY_LINE, "");
    empty.is_empty.set(true);
    let missing = Server::new(CADDY_LINE, "");
    missing.is_missing.set(true);
    for server in [ended, empty, missing] {
        assert!(renewed(&server, NOW));
        {
            let written = server.written.borrow();
            assert_eq!((written.len(), written[0].0.as_str()), (1, CADDY_KEY));
        }
        server.is_missing.set(false);
        server.is_empty.set(false);
        assert!(!renewed(&server, NOW), "the second time");
    }
}

/// Nginx signs with a primary key, so gpg says that the whole key ended.
#[test]
fn a_primary_key_that_ended_is_read_and_replaced() {
    let ended = "pub:e:2048:1:ABF5BD827BD9BF62:1313747554:1718617969::-:::sc::::::23::0:
fpr:::::::::573BFD6B3D8FBC641079A6ABABF5BD827BD9BF62:
";
    let server = Server::new(CADDY_LINE, ended);
    assert_eq!(end(&server, CADDY_LINE), Some(1_718_617_969));
    let (changed, result) = renew(&server, NOW);
    assert!(changed && result.is_ok(), "{result:?}");
    assert_eq!(server.written.borrow().len(), 1);
}

/// gpg can be killed when memory is short. The key that it did not read can be a newer one.
#[test]
fn a_key_that_nobody_could_read_stays() {
    let server = Server::new(CADDY_LINE, "");
    let _ = renewed(&server, NOW);
    assert!(server.written.borrow().is_empty(), "gpg failed");
    // It ended well and named no key, so the file has something that this agent does not understand.
    server.there.borrow_mut().push_str("tru::1:1798240000:0:3:1:5\n");
    let _ = renewed(&server, NOW);
    assert!(server.written.borrow().is_empty(), "no key in the answer");
}

/// While a maker changes its key, a file has both.
#[test]
fn another_valid_key_in_the_file_is_never_lost() {
    let other = |ends: &str| {
        format!(
            "pub:-:4096:1:AAAAAAAAAAAAAAAA:1500000000:{ends}::-:::scESC::::::23::0:\nfpr:::::::::{}:\n",
            "A".repeat(40)
        )
    };
    // Ours is better than the ended one beside it, and newer than the other.
    let both = Server::new(CADDY_LINE, &format!("{CADDY}{}", other("")));
    let _ = renewed(&both, NOW);
    let alone = Server::new(CADDY_LINE, &other("1900000000"));
    let _ = renewed(&alone, NOW);
    for server in [both, alone] {
        assert!(server.written.borrow().is_empty());
    }
    // Another subkey that signs is another key too.
    let subkey = CADDY_NOW
        .replace("ABA1F9B8875A6661", "BBBBBBBBBBBBBBBB")
        .replace("1609276560::", "1609276560:1900000000:");
    let server = Server::new(CADDY_LINE, &format!("{CADDY}{subkey}"));
    let _ = renewed(&server, NOW);
    assert!(server.written.borrow().is_empty());
    // One that ended is no loss.
    let ended = Server::new(CADDY_LINE, &format!("{CADDY}{}", other("1700000000")));
    let _ = renewed(&ended, NOW);
    assert_eq!(ended.written.borrow().len(), 1);
}

#[test]
fn a_newer_key_or_the_source_of_somebody_else_stays() {
    // Made in 2025: a newer panel or a package of the maker put it there.
    let newer = CADDY_NOW.replace("sub:", "pub:").replace("1609276560", "1750000000");
    assert!(!renewed(&Server::new(CADDY_LINE, &newer), NOW));
    // It ended already, so ours is better.
    let ended = newer.replace(":1750000000::", ":1750000000:1790000000:");
    assert!(renewed(&Server::new(CADDY_LINE, &ended), NOW));
    let own = CADDY_LINE.replace("# Managed by Sokmo.\n", "");
    assert!(!renewed(&Server::new(&own, CADDY), NOW));
    let elsewhere = CADDY_LINE.replace("caddy-stable-archive-keyring", "mine");
    assert!(!renewed(&Server::new(&elsewhere, CADDY), NOW));
}

#[test]
fn the_end_of_a_source_is_the_one_of_its_key() {
    let server = Server::new(CADDY_LINE, CADDY);
    assert_eq!(end(&server, CADDY_LINE), Some(1_711_818_465));
    server.there.borrow_mut().push_str(CADDY_NOW);
    assert_eq!(end(&server, CADDY_LINE), None);
    // Nobody can say, so there is no date either.
    server.there.borrow_mut().clear();
    assert_eq!(end(&server, CADDY_LINE), None);
    assert_eq!(end(&server, "deb https://example.com stable main"), None);
}

/// A byte too few or too many, and apt trusts nothing in the file.
#[test]
fn each_built_in_key_becomes_whole_packets() {
    for key in &KEYS {
        let data = dearmored(key.armored).unwrap();
        let mut rest = data.as_slice();
        let mut tags = Vec::new();
        while let [head, more @ ..] = rest {
            assert_eq!(head & 0x80, 0x80, "{}", key.path);
            let (tag, length, more) = if head & 0x40 == 0 {
                match (head & 3, more) {
                    (0, [a, more @ ..]) => (head >> 2 & 15, usize::from(*a), more),
                    (1, [a, b, more @ ..]) => (head >> 2 & 15, usize::from(u16::from_be_bytes([*a, *b])), more),
                    _ => panic!("{}: a length that gpg does not write", key.path),
                }
            } else {
                match more {
                    [a @ 0..192, more @ ..] => (head & 63, usize::from(*a), more),
                    [a @ 192..224, b, more @ ..] => {
                        (head & 63, (usize::from(*a) - 192) * 256 + usize::from(*b) + 192, more)
                    }
                    _ => panic!("{}: a length that gpg does not write", key.path),
                }
            };
            tags.push(tag);
            rest = &more[length..];
        }
        assert_eq!(tags[0], 6, "{}: begins with a public key", key.path);
        assert_eq!(tags.iter().filter(|tag| **tag == 6).count(), 1, "{}", key.path);
    }
}

#[test]
fn a_key_of_the_agent_is_told_from_one_of_somebody_else() {
    let php = "Types: deb\nSigned-By: /usr/share/keyrings/sokmo-php.asc\n";
    assert!(is_renewed(CADDY_SOURCE, CADDY_LINE));
    assert!(is_renewed("/etc/apt/sources.list.d/sokmo-php.sources", php));
    let mysql = php.replace("php", "mysql");
    assert!(is_renewed("/etc/apt/sources.list.d/sokmo-mysql.sources", &mysql));
    // The same source and key in a file that somebody else wrote.
    assert!(!is_renewed("/etc/apt/sources.list.d/company.list", CADDY_LINE));
    assert!(!is_renewed(
        CADDY_SOURCE,
        &CADDY_LINE.replace("Managed by Sokmo", "Ours")
    ));
    assert!(!is_renewed(
        CADDY_SOURCE,
        &CADDY_LINE.replace("caddy-stable-archive-keyring", "mine")
    ));
}

/// The other key failed, and at the next try nothing is new. So this one has to say it.
#[test]
fn a_change_is_told_beside_the_error_of_another_key() {
    let server = Server::new(CADDY_LINE, CADDY);
    let nginx = "# Managed by Sokmo.\ndeb [signed-by=/usr/share/keyrings/nginx-archive-keyring.gpg] x y z\n";
    server
        .files
        .borrow_mut()
        .insert("/etc/apt/sources.list.d/nginx.list".into(), nginx.into());
    let (changed, result) = renew(&server, NOW);
    assert!(changed && result.is_err());
}
