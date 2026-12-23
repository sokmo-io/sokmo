//! The PHP extensions that a site can have, beside the ones that every site has. This list is the only
//! one: no other name reaches apt or a file.
//!
//! It does not say which PHP version has a package. The server knows that, and `php status` tells.

use std::collections::BTreeSet;
use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

use crate::ValidationError;
use crate::php::PhpVersion;

/// One package of PHP extensions.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Extension {
    /// The package without `php8.x-`, also in a record. A name that was offered once stays in the list.
    pub id: &'static str,
    /// The ini files of the package, which are also what PHP calls them when they are loaded.
    pub modules: &'static [&'static str],
    /// In plain words.
    pub name: &'static str,
    /// What it is for.
    pub about: &'static str,
    /// Where it stands on the page.
    pub group: ExtensionGroup,
    /// Who can have it.
    pub kind: ExtensionKind,
    /// What else a person should know. Can be empty.
    pub note: &'static str,
    /// Others of this list that a site needs with it.
    pub needs: &'static [&'static str],
}

/// The parts of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionGroup {
    /// Every site has them.
    Basics,
    /// Images.
    Pictures,
    /// Files such as PDF and Excel.
    Documents,
    /// Databases and search.
    Databases,
    /// Data that is kept for a short time, and made smaller.
    Cache,
    /// Queues of other programs.
    Queues,
    /// Talking to other servers.
    Services,
    /// Numbers, texts and codes.
    Data,
    /// Finding errors and slow code.
    Errors,
}

/// Who can have an extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionKind {
    /// Laravel or Sokmo needs it, so every site has it and nobody can turn it off.
    Needed,
    /// A site has it when somebody adds it.
    Optional,
    /// It makes a site slow, so it ends by itself. See [`MINUTES`].
    Temporary,
    /// It belongs to Laravel Octane, so it is not offered.
    Octane,
}

/// For how many minutes a [`ExtensionKind::Temporary`] extension can be on.
pub const MINUTES: RangeInclusive<u32> = 5..=24 * 60;

/// The parent of the folders in [`folder`].
pub const FOLDERS: &str = "/etc/sokmo-php.d";

const OPTIONAL: Extension = Extension {
    id: "",
    modules: &[],
    name: "",
    about: "",
    group: ExtensionGroup::Basics,
    kind: ExtensionKind::Optional,
    note: "",
    needs: &[],
};
const NEEDED: Extension = Extension {
    kind: ExtensionKind::Needed,
    ..OPTIONAL
};

/// Every extension, in the order of the page.
pub static EXTENSIONS: [Extension; 55] = {
    use ExtensionGroup::{Cache, Data, Databases, Documents, Errors, Pictures, Queues, Services};
    use ExtensionKind::{Octane, Temporary};
    [
        Extension {
            id: "bcmath",
            modules: &["bcmath"],
            name: "BCMath",
            about: "Exact sums with decimals, such as prices.",
            ..NEEDED
        },
        Extension {
            id: "curl",
            modules: &["curl"],
            name: "cURL",
            about: "Requests to other websites. Laravel’s HTTP client uses it.",
            ..NEEDED
        },
        Extension {
            id: "gd",
            modules: &["gd"],
            name: "GD",
            about: "Makes and resizes simple pictures.",
            ..NEEDED
        },
        Extension {
            id: "igbinary",
            modules: &["igbinary"],
            name: "igbinary",
            about: "Stores PHP values in less space. Redis needs it.",
            ..NEEDED
        },
        Extension {
            id: "intl",
            modules: &["intl"],
            name: "Intl",
            about: "Dates, numbers and sorting in other languages.",
            ..NEEDED
        },
        Extension {
            id: "mbstring",
            modules: &["mbstring"],
            name: "Multibyte String",
            about: "Text in every alphabet.",
            ..NEEDED
        },
        Extension {
            id: "mysql",
            modules: &["mysqlnd", "mysqli", "pdo_mysql"],
            name: "MySQL",
            about: "Databases on MySQL and MariaDB.",
            ..NEEDED
        },
        Extension {
            id: "opcache",
            modules: &["opcache"],
            name: "OPcache",
            about: "Keeps the app’s code ready in memory. PHP 8.5 has it built in.",
            ..NEEDED
        },
        Extension {
            id: "pgsql",
            modules: &["pgsql", "pdo_pgsql"],
            name: "PostgreSQL",
            about: "Databases on PostgreSQL.",
            ..NEEDED
        },
        Extension {
            id: "redis",
            modules: &["redis"],
            name: "Redis",
            about: "Cache, sessions and queues in Redis or Valkey.",
            ..NEEDED
        },
        Extension {
            id: "sqlite3",
            modules: &["sqlite3", "pdo_sqlite"],
            name: "SQLite",
            about: "Databases in one file.",
            ..NEEDED
        },
        Extension {
            id: "xml",
            modules: &["dom", "simplexml", "xml", "xmlreader", "xmlwriter", "xsl"],
            name: "XML",
            about: "Reads and writes XML and HTML.",
            ..NEEDED
        },
        Extension {
            id: "zip",
            modules: &["zip"],
            name: "Zip",
            about: "Opens and makes zip files. Composer and Excel exports use it.",
            ..NEEDED
        },
        Extension {
            id: "imagick",
            modules: &["imagick"],
            name: "ImageMagick",
            about: "Changes pictures in many formats, and makes previews of PDF files.",
            group: Pictures,
            ..OPTIONAL
        },
        Extension {
            id: "vips",
            modules: &["vips"],
            name: "libvips",
            about: "Resizes large pictures fast and with little memory.",
            group: Pictures,
            note: "The newer versions of its Composer package use FFI instead of this extension.",
            ..OPTIONAL
        },
        Extension {
            id: "tidy",
            modules: &["tidy"],
            name: "Tidy",
            about: "Cleans and repairs HTML.",
            group: Documents,
            ..OPTIONAL
        },
        Extension {
            id: "xlswriter",
            modules: &["xlswriter"],
            name: "XLSWriter",
            about: "Writes very large Excel files with little memory.",
            group: Documents,
            ..OPTIONAL
        },
        Extension {
            id: "yaml",
            modules: &["yaml"],
            name: "YAML",
            about: "Reads and writes YAML faster than PHP code does.",
            group: Documents,
            ..OPTIONAL
        },
        Extension {
            id: "bz2",
            modules: &["bz2"],
            name: "Bzip2",
            about: "Opens and makes .bz2 files.",
            group: Documents,
            ..OPTIONAL
        },
        Extension {
            id: "mongodb",
            modules: &["mongodb"],
            name: "MongoDB",
            about: "Databases on MongoDB.",
            group: Databases,
            ..OPTIONAL
        },
        Extension {
            id: "sybase",
            modules: &["pdo_dblib"],
            name: "SQL Server (FreeTDS)",
            about: "Databases on Microsoft SQL Server and Sybase, through PDO.",
            group: Databases,
            note: "Laravel’s own SQL Server driver uses sqlsrv, which needs a program from Microsoft.",
            ..OPTIONAL
        },
        Extension {
            id: "odbc",
            modules: &["odbc", "pdo_odbc"],
            name: "ODBC",
            about: "Databases that have an ODBC driver.",
            group: Databases,
            note: "The driver of the database is a package of its own.",
            ..OPTIONAL
        },
        Extension {
            id: "interbase",
            modules: &["pdo_firebird"],
            name: "Firebird",
            about: "Databases on Firebird, through PDO.",
            group: Databases,
            ..OPTIONAL
        },
        Extension {
            id: "solr",
            modules: &["solr"],
            name: "Solr",
            about: "Search with Apache Solr.",
            group: Databases,
            ..OPTIONAL
        },
        Extension {
            id: "apcu",
            modules: &["apcu"],
            name: "APCu",
            about: "A small cache in the memory of PHP itself.",
            group: Cache,
            note: "A restart of PHP empties it, and workers do not share it with web pages.",
            ..OPTIONAL
        },
        Extension {
            id: "memcached",
            modules: &["memcached"],
            name: "Memcached",
            about: "Cache and sessions on a Memcached server.",
            group: Cache,
            needs: &["msgpack"],
            ..OPTIONAL
        },
        Extension {
            id: "msgpack",
            modules: &["msgpack"],
            name: "MessagePack",
            about: "Stores values in a small form that other languages read too.",
            group: Cache,
            ..OPTIONAL
        },
        Extension {
            id: "zstd",
            modules: &["zstd"],
            name: "Zstandard",
            about: "Makes data smaller, fast.",
            group: Cache,
            ..OPTIONAL
        },
        Extension {
            id: "lz4",
            modules: &["lz4"],
            name: "LZ4",
            about: "Makes data a little smaller, very fast.",
            group: Cache,
            ..OPTIONAL
        },
        Extension {
            id: "amqp",
            modules: &["amqp"],
            name: "AMQP",
            about: "Queues on RabbitMQ.",
            group: Queues,
            ..OPTIONAL
        },
        Extension {
            id: "rdkafka",
            modules: &["rdkafka"],
            name: "Kafka",
            about: "Messages on Apache Kafka.",
            group: Queues,
            ..OPTIONAL
        },
        Extension {
            id: "gearman",
            modules: &["gearman"],
            name: "Gearman",
            about: "Work on a Gearman server.",
            group: Queues,
            ..OPTIONAL
        },
        Extension {
            id: "stomp",
            modules: &["stomp"],
            name: "STOMP",
            about: "Messages on servers such as ActiveMQ.",
            group: Queues,
            ..OPTIONAL
        },
        Extension {
            id: "soap",
            modules: &["soap"],
            name: "SOAP",
            about: "Older web services, such as those of banks and governments.",
            group: Services,
            ..OPTIONAL
        },
        Extension {
            id: "ldap",
            modules: &["ldap"],
            name: "LDAP",
            about: "Sign in with a company directory, such as Active Directory.",
            group: Services,
            ..OPTIONAL
        },
        Extension {
            id: "imap",
            modules: &["imap"],
            name: "IMAP",
            about: "Reads a mailbox.",
            group: Services,
            note: "PHP itself stopped looking after it in version 8.4.",
            ..OPTIONAL
        },
        Extension {
            id: "mailparse",
            modules: &["mailparse"],
            name: "Mailparse",
            about: "Takes emails apart, with their attachments.",
            group: Services,
            ..OPTIONAL
        },
        Extension {
            id: "ssh2",
            modules: &["ssh2"],
            name: "SSH2",
            about: "Commands and files on other servers through SSH.",
            group: Services,
            note: "Laravel’s SFTP disk does not need it.",
            ..OPTIONAL
        },
        Extension {
            id: "smbclient",
            modules: &["smbclient"],
            name: "SMB",
            about: "Files on Windows shares.",
            group: Services,
            ..OPTIONAL
        },
        Extension {
            id: "snmp",
            modules: &["snmp"],
            name: "SNMP",
            about: "Reads network devices such as routers and printers.",
            group: Services,
            ..OPTIONAL
        },
        Extension {
            id: "grpc",
            modules: &["grpc"],
            name: "gRPC",
            about: "Services that speak gRPC, such as some of Google Cloud.",
            group: Services,
            ..OPTIONAL
        },
        Extension {
            id: "protobuf",
            modules: &["protobuf"],
            name: "Protocol Buffers",
            about: "Reads and writes the messages of gRPC faster than PHP code does.",
            group: Services,
            ..OPTIONAL
        },
        Extension {
            id: "gmp",
            modules: &["gmp"],
            name: "GMP",
            about: "Sums with very large numbers, such as for keys and signatures.",
            group: Data,
            ..OPTIONAL
        },
        Extension {
            id: "ds",
            modules: &["ds"],
            name: "Data Structures",
            about: "Lists and maps that need less memory than arrays.",
            group: Data,
            ..OPTIONAL
        },
        Extension {
            id: "uuid",
            modules: &["uuid"],
            name: "UUID",
            about: "Makes unique codes faster than PHP code does.",
            group: Data,
            ..OPTIONAL
        },
        Extension {
            id: "gnupg",
            modules: &["gnupg"],
            name: "GnuPG",
            about: "Encrypts and signs with GPG keys.",
            group: Data,
            ..OPTIONAL
        },
        Extension {
            id: "maxminddb",
            modules: &["maxminddb"],
            name: "MaxMind DB",
            about: "Finds the country of an address faster than PHP code does.",
            group: Data,
            ..OPTIONAL
        },
        Extension {
            id: "enchant",
            modules: &["enchant"],
            name: "Enchant",
            about: "Checks spelling.",
            group: Data,
            ..OPTIONAL
        },
        Extension {
            id: "pspell",
            modules: &["pspell"],
            name: "Pspell",
            about: "Checks spelling with Aspell.",
            group: Data,
            note: "PHP itself stopped looking after it in version 8.4.",
            ..OPTIONAL
        },
        Extension {
            id: "excimer",
            modules: &["excimer"],
            name: "Excimer",
            about: "Shows where time goes in live requests. Sentry uses it.",
            group: Errors,
            ..OPTIONAL
        },
        Extension {
            id: "opentelemetry",
            modules: &["opentelemetry"],
            name: "OpenTelemetry",
            about: "Sends traces of requests to a monitoring service.",
            group: Errors,
            ..OPTIONAL
        },
        Extension {
            id: "xdebug",
            modules: &["xdebug"],
            name: "Xdebug",
            about: "Follows the code step by step, to find an error.",
            group: Errors,
            kind: Temporary,
            note: "Pages take up to nine times longer while it is on, so it turns off by itself.",
            ..OPTIONAL
        },
        Extension {
            id: "pcov",
            modules: &["pcov"],
            name: "PCOV",
            about: "Shows which code the tests run.",
            group: Errors,
            kind: Temporary,
            note: "Only tests need it, so it turns off by itself.",
            ..OPTIONAL
        },
        Extension {
            id: "swoole",
            modules: &["swoole"],
            name: "Swoole",
            about: "Keeps an app running between requests, for Laravel Octane.",
            kind: Octane,
            note: "It has no use without Octane.",
            ..OPTIONAL
        },
        Extension {
            id: "openswoole",
            modules: &["openswoole"],
            name: "Open Swoole",
            about: "Keeps an app running between requests, for Laravel Octane.",
            kind: Octane,
            note: "It has no use without Octane.",
            ..OPTIONAL
        },
    ]
};

const _: () = assert!(EXTENSIONS.len() <= u128::BITS as usize);

impl Extension {
    /// Such as `php8.5-imagick`.
    pub fn package(&self, version: PhpVersion) -> String {
        format!("php{version}-{}", self.id)
    }

    /// The word for it that Composer and `php -m` use, such as `pdo_dblib` for `sybase`.
    pub fn called(&self) -> &'static str {
        if self.modules.contains(&self.id) {
            self.id
        } else {
            // The one before it is what these need, such as `mysqlnd` for `pdo_mysql`.
            self.modules[self.modules.len() - 1]
        }
    }

    /// Whether a person can add it to a site.
    pub fn offered(&self) -> bool {
        matches!(self.kind, ExtensionKind::Optional | ExtensionKind::Temporary)
    }

    /// The extension that a package belongs to, such as `php8.5-imagick`.
    pub fn of_package(package: &str, version: PhpVersion) -> Option<&'static Self> {
        let id = package.strip_prefix("php")?.strip_prefix(version.as_str())?;
        Self::by_id(id.strip_prefix('-')?)
    }

    /// The extension that Composer calls `ext-…`, given without `ext-`.
    pub fn of_composer(name: &str) -> Option<&'static Self> {
        let name = name.to_ascii_lowercase();
        let name = name.strip_prefix("zend-").unwrap_or(&name);
        EXTENSIONS.iter().find(|extension| extension.modules.contains(&name))
    }

    /// The extension with this [`Self::id`].
    pub fn by_id(id: &str) -> Option<&'static Self> {
        EXTENSIONS.iter().find(|extension| extension.id == id)
    }
}

/// The extensions that somebody added to a site, by [`Extension::id`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<String>", into = "Vec<&'static str>")]
pub struct PhpExtensions(u128);

impl PhpExtensions {
    /// None of them.
    pub const fn none() -> Self {
        Self(0)
    }

    /// Those with these names. Refuses a name that nobody can add.
    pub fn of<'a>(names: impl IntoIterator<Item = &'a str>) -> Result<Self, ValidationError> {
        let mut all = Self::none();
        for name in names {
            let at = EXTENSIONS
                .iter()
                .position(|extension| extension.id == name && extension.offered())
                .ok_or(ValidationError::PhpExtension)?;
            all.0 |= 1 << at;
        }
        Ok(all)
    }

    /// Whether nobody added anything.
    pub fn is_empty(&self) -> bool {
        self.0 == 0
    }

    /// In the order of the list.
    pub fn iter(self) -> impl Iterator<Item = &'static Extension> {
        EXTENSIONS
            .iter()
            .enumerate()
            .filter(move |(at, _)| self.0 >> at & 1 == 1)
            .map(|(_, extension)| extension)
    }

    /// Whether it is one of them.
    pub fn contains(self, id: &str) -> bool {
        self.iter().any(|extension| extension.id == id)
    }

    /// Whether one of them ends by itself.
    pub fn temporary(self) -> bool {
        self != self.lasting()
    }

    /// Without those that end by themselves.
    pub fn lasting(self) -> Self {
        self.filter(|extension| extension.kind != ExtensionKind::Temporary)
    }

    /// With what they need themselves.
    pub fn with_needs(self) -> Self {
        let mut all = self;
        for (at, extension) in EXTENSIONS.iter().enumerate() {
            if self.iter().any(|one| one.needs.contains(&extension.id)) {
                all.0 |= 1 << at;
            }
        }
        all
    }

    /// With those of `among` that need one of these.
    pub fn with_users(self, among: Self) -> Self {
        let needed = |extension: &Extension| extension.needs.iter().any(|id| self.contains(id));
        self.and(among.filter(needed))
    }

    /// Those that are not among `others`.
    pub fn without(self, others: Self) -> Self {
        Self(self.0 & !others.0)
    }

    /// Those that are also among `others`.
    pub fn within(self, others: Self) -> Self {
        Self(self.0 & others.0)
    }

    /// Those of both.
    pub fn and(self, others: Self) -> Self {
        Self(self.0 | others.0)
    }

    fn filter(self, keep: impl Fn(&Extension) -> bool) -> Self {
        let mut kept = self;
        for (at, extension) in EXTENSIONS.iter().enumerate() {
            if !keep(extension) {
                kept.0 &= !(1 << at);
            }
        }
        kept
    }

    /// One that others need cannot go before them.
    pub fn validate(self) -> Result<(), ValidationError> {
        for extension in self.iter() {
            if let Some(missing) = extension.needs.iter().find(|id| !self.contains(id)) {
                return Err(ValidationError::PhpExtensionNeeds(extension.id, missing));
            }
        }
        Ok(())
    }
}

impl TryFrom<Vec<String>> for PhpExtensions {
    type Error = ValidationError;

    fn try_from(names: Vec<String>) -> Result<Self, ValidationError> {
        Self::of(names.iter().map(String::as_str))
    }
}

impl From<PhpExtensions> for Vec<&'static str> {
    fn from(extensions: PhpExtensions) -> Self {
        extensions.iter().map(|extension| extension.id).collect()
    }
}

/// What a job gives a site: all the extensions to have afterwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtensionChoice {
    /// Every other one goes.
    pub on: PhpExtensions,
    /// From now until the temporary ones among them end. Absent, the time that the site has stays, so
    /// it is only needed to turn one on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u32>,
    /// Those that PHP does not load on this site: the server installs their newest packages and tries
    /// them again. The choice itself stays as it is.
    #[serde(default, skip_serializing_if = "PhpExtensions::is_empty")]
    pub again: PhpExtensions,
}

impl ExtensionChoice {
    /// Checks the needs and the time.
    pub fn validate(self) -> Result<(), ValidationError> {
        self.on.validate()?;
        if !self.again.without(self.on).is_empty() || (!self.again.is_empty() && self.minutes.is_some()) {
            return Err(ValidationError::PhpExtension);
        }
        match self.minutes {
            Some(minutes) if !self.on.temporary() || !MINUTES.contains(&minutes) => {
                Err(ValidationError::PhpExtensionTime)
            }
            _ => Ok(()),
        }
    }
}

/// Where the links to the ini files of a site's extensions are. Another choice or another version gets
/// another folder, and the units name the one they read. So the old units and the new ones always find
/// what belongs to them.
pub fn folder(slug: &str, version: PhpVersion, extensions: PhpExtensions) -> Option<String> {
    let ids: BTreeSet<_> = extensions.iter().map(|extension| extension.id).collect();
    if ids.is_empty() {
        return None;
    }
    // FNV-1a. It only tells the choices of one site apart.
    let sum = ids
        .iter()
        .flat_map(|id| id.bytes().chain(*b" "))
        .fold(0xcbf2_9ce4_8422_2325_u64, |sum, byte| {
            (sum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    Some(format!("{FOLDERS}/{slug}/{version}-{sum:016x}"))
}

/// The variable that makes PHP read `folder` after its own ini files. The colon stands for those.
pub fn variable(folder: &str) -> String {
    format!("{VARIABLE}=:{folder}")
}

/// See [`variable`].
pub const VARIABLE: &str = "PHP_INI_SCAN_DIR";

/// The names that `php -m` shows, in small letters.
pub fn loaded(modules: &str) -> BTreeSet<String> {
    modules.lines().map(|line| line.trim().to_ascii_lowercase()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(text: &str) -> Result<PhpExtensions, serde_json::Error> {
        serde_json::from_str(text)
    }

    #[test]
    fn the_list_is_complete_and_safe_for_a_path() {
        let plain = |name: &str| {
            !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        };
        let ids: BTreeSet<_> = EXTENSIONS.iter().map(|extension| extension.id).collect();
        let modules: Vec<_> = EXTENSIONS.iter().flat_map(|extension| extension.modules).collect();
        assert_eq!(ids.len(), EXTENSIONS.len());
        assert_eq!(modules.iter().collect::<BTreeSet<_>>().len(), modules.len());
        assert!(ids.iter().all(|id| plain(id)) && modules.iter().all(|module| plain(module)));
        for extension in &EXTENSIONS {
            let Extension {
                id, name, about, note, ..
            } = extension;
            assert!(
                !extension.modules.is_empty() && !name.is_empty() && about.ends_with('.'),
                "{id}"
            );
            assert!(note.is_empty() || note.ends_with('.'), "{id}");
            assert_eq!(extension.group == ExtensionGroup::Basics, !extension.offered(), "{id}");
            assert!(
                extension
                    .needs
                    .iter()
                    .all(|id| Extension::by_id(id).is_some_and(Extension::offered)),
                "{id}"
            );
            // One step is enough for `with_needs`.
            assert!(
                extension
                    .needs
                    .iter()
                    .all(|id| Extension::by_id(id).unwrap().needs.is_empty()),
                "{id}"
            );
        }
        let temporary = EXTENSIONS.iter().filter(|one| one.kind == ExtensionKind::Temporary);
        assert_eq!(temporary.map(|one| one.id).collect::<Vec<_>>(), ["xdebug", "pcov"]);
    }

    #[test]
    fn what_every_site_has_is_what_sokmo_installs() {
        let needed: BTreeSet<_> = EXTENSIONS
            .iter()
            .filter(|extension| extension.kind == ExtensionKind::Needed)
            .map(|extension| extension.package(PhpVersion::V8_4))
            .collect();
        let mut installed: BTreeSet<_> = PhpVersion::V8_4.packages().into_iter().collect();
        assert!(installed.remove("php8.4-fpm") && installed.remove("php8.4-cli"));
        // It comes with redis.
        installed.insert("php8.4-igbinary".into());
        assert_eq!(needed, installed);
    }

    #[test]
    fn only_names_that_a_person_can_add_get_in() {
        let two = some(r#"["soap","imagick"]"#).unwrap();
        assert_eq!(serde_json::to_string(&two).unwrap(), r#"["imagick","soap"]"#);
        assert_eq!(some("[]").unwrap(), PhpExtensions::none());
        for bad in [
            r#"["redis"]"#,
            r#"["swoole"]"#,
            r#"["pdo_dblib"]"#,
            r#"["Imagick"]"#,
            r#"["imagick "]"#,
            r#"["../imagick"]"#,
            r#"[""]"#,
            r#""imagick""#,
        ] {
            assert!(some(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn one_that_another_needs_stays() {
        let alone = some(r#"["memcached"]"#).unwrap();
        assert_eq!(
            alone.validate().unwrap_err().to_string(),
            "the PHP extension memcached needs msgpack"
        );
        let both = alone.with_needs();
        assert_eq!(both, some(r#"["memcached","msgpack"]"#).unwrap());
        both.validate().unwrap();
        assert_eq!(
            (both.without(alone).and(alone), alone.without(both)),
            (both, some("[]").unwrap())
        );
        some(r#"["msgpack"]"#).unwrap().validate().unwrap();
    }

    #[test]
    fn only_a_temporary_one_has_a_time() {
        let choice = |on: &str, minutes| ExtensionChoice {
            on: some(on).unwrap(),
            minutes,
            again: PhpExtensions::none(),
        };
        choice(r#"["xdebug","imagick"]"#, Some(60)).validate().unwrap();
        // The site can have a time already, which only the server knows.
        choice(r#"["pcov"]"#, None).validate().unwrap();
        choice("[]", None).validate().unwrap();
        for bad in [
            choice(r#"["imagick"]"#, Some(60)),
            choice("[]", Some(60)),
            choice(r#"["xdebug"]"#, Some(0)),
            choice(r#"["xdebug"]"#, Some(24 * 60 + 1)),
            choice(r#"["memcached"]"#, None),
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        assert_eq!(
            some(r#"["pcov","gmp"]"#).unwrap().lasting(),
            some(r#"["gmp"]"#).unwrap()
        );
        assert!(serde_json::from_str::<ExtensionChoice>(r#"{"on":[],"package":"x"}"#).is_err());
    }

    #[test]
    fn only_one_that_the_site_has_is_tried_again() {
        let choice = |text| serde_json::from_str::<ExtensionChoice>(text).unwrap();
        let again = r#"{"on":["imagick","xdebug"],"again":["imagick"]}"#;
        choice(again).validate().unwrap();
        assert_eq!(serde_json::to_string(&choice(again)).unwrap(), again);
        // An answer to an older question has no such field.
        assert_eq!(
            serde_json::to_string(&choice(r#"{"on":["gmp"]}"#)).unwrap(),
            r#"{"on":["gmp"]}"#
        );
        for bad in [
            r#"{"on":["gmp"],"again":["imagick"]}"#,
            r#"{"on":["xdebug"],"minutes":60,"again":["xdebug"]}"#,
        ] {
            assert!(choice(bad).validate().is_err(), "{bad}");
        }
        let both = some(r#"["memcached","msgpack"]"#).unwrap();
        let of = |text, among| some(text).unwrap().with_users(among);
        assert_eq!(of(r#"["msgpack"]"#, both), both);
        assert_eq!(of(r#"["memcached"]"#, both), some(r#"["memcached"]"#).unwrap());
        assert_eq!(
            of(r#"["msgpack"]"#, some("[]").unwrap()),
            some(r#"["msgpack"]"#).unwrap()
        );
    }

    #[test]
    fn each_choice_has_a_folder_of_its_own() {
        let of = |version, text| folder("shop", version, some(text).unwrap());
        assert_eq!(of(PhpVersion::V8_5, "[]"), None);
        // Units on servers name it, so it must never change.
        assert_eq!(
            of(PhpVersion::V8_5, r#"["imagick"]"#).unwrap(),
            "/etc/sokmo-php.d/shop/8.5-ad2cee6761458f04"
        );
        assert_eq!(
            of(PhpVersion::V8_5, r#"["soap","gmp"]"#),
            of(PhpVersion::V8_5, r#"["gmp","soap"]"#)
        );
        assert_ne!(of(PhpVersion::V8_5, r#"["gmp"]"#), of(PhpVersion::V8_4, r#"["gmp"]"#));
        assert_ne!(of(PhpVersion::V8_5, r#"["gmp"]"#), of(PhpVersion::V8_5, r#"["soap"]"#));
    }

    #[test]
    fn a_package_and_a_name_from_composer_lead_to_the_extension() {
        let version = PhpVersion::V8_5;
        for extension in &EXTENSIONS {
            assert_eq!(
                Extension::of_package(&extension.package(version), version),
                Some(extension)
            );
        }
        for other in ["php8.4-gmp", "php8.5-fpm", "php8.5", "gmp", "php8.5gmp"] {
            assert_eq!(Extension::of_package(other, version), None, "{other}");
        }
        let id = |name| Extension::of_composer(name).map(|extension| extension.id);
        assert_eq!(
            [id("imagick"), id("PDO_Dblib"), id("zend-opcache"), id("acme")],
            [Some("imagick"), Some("sybase"), Some("opcache"), None]
        );
        let called = |id| Extension::by_id(id).unwrap().called();
        assert_eq!(
            ["odbc", "sybase", "mysql"].map(called),
            ["odbc", "pdo_dblib", "pdo_mysql"]
        );
    }

    #[test]
    fn what_php_shows_is_compared_in_small_letters() {
        let names = loaded("[PHP Modules]\nCore\nPDO_ODBC\nStomp\n\n[Zend Modules]\nXdebug\nZend OPcache\n");
        assert!(["pdo_odbc", "stomp", "xdebug"].iter().all(|name| names.contains(*name)));
        assert!(!names.contains("imagick"));
    }
}
