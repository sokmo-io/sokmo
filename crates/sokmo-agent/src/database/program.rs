//! What differs between MySQL and MariaDB on a server. Everything else is the same code for both.

use anyhow::{Result, bail};
use sokmo_engine::database::DatabaseKind;

use super::first_data::{self, FirstData};
use super::state;
use crate::host::Host;

pub struct Program {
    pub kind: DatabaseKind,
    /// The maker's key, and its whole fingerprint.
    pub key: &'static str,
    pub fingerprint: &'static str,
    pub key_path: &'static str,
    pub source_path: &'static str,
    pub pin_path: &'static str,
    /// Above 500, so Ubuntu's own packages never take turns with these. And nothing else from there.
    /// `VERSION` stands for the one that Sokmo installs.
    pin: &'static str,
    pub apt_path: &'static str,
    /// Whose packages unattended-upgrades may install: the `Origin` of the source.
    origin: &'static str,
    /// What the maker has packages for, in the words of dpkg.
    pub processors: &'static [&'static str],
    pub package: &'static str,
    pub unit: &'static str,
    /// The folder of the unit's own additions.
    pub drop_in: &'static str,
    pub server: &'static str,
    /// Reads the settings, starts nothing, and fails when there is a mistake in them.
    pub check: &'static [&'static str],
    pub client: &'static str,
    /// Options of the client that the other one does not know.
    pub client_options: &'static [&'static str],
    /// The same for every program that signs in over the socket.
    pub socket_options: &'static [&'static str],
    pub admin: &'static str,
    /// The name of the program that writes a backup, in the folder of the client.
    pub dump: &'static str,
    /// Where the program listens and how it encrypts, and nothing else.
    pub listen: &'static str,
    /// After the package's own files. The last value counts.
    pub settings: &'static str,
    pub first_data: FirstData,
}

pub const MYSQL: Program = Program {
    kind: DatabaseKind::Mysql,
    // From https://repo.mysql.com/RPM-GPG-KEY-mysql-2025. It expires on 23 October 2027.
    key: include_str!("mysql.asc"),
    fingerprint: "BCA43417C3B485DD128EC6D4B7B3B788A8D3785C",
    key_path: "/usr/share/keyrings/sokmo-mysql.asc",
    source_path: "/etc/apt/sources.list.d/sokmo-mysql.sources",
    pin_path: "/etc/apt/preferences.d/sokmo-mysql",
    pin: "Package: mysql-common mysql-client mysql-community-*
Pin: origin repo.mysql.com
Pin-Priority: 600

Package: *
Pin: origin repo.mysql.com
Pin-Priority: -1
",
    apt_path: "/etc/apt/apt.conf.d/54sokmo-mysql",
    origin: "MySQL",
    processors: &["amd64"],
    package: "mysql-community-server",
    unit: "mysql.service",
    drop_in: "/etc/systemd/system/mysql.service.d",
    server: "/usr/sbin/mysqld",
    check: &["--validate-config", "--user=mysql"],
    client: "/usr/bin/mysql",
    client_options: &[],
    socket_options: &[],
    admin: "/usr/bin/mysqladmin",
    dump: "mysqldump",
    // Every kind of `my.cnf` reads this folder, also the one of Ubuntu's `mysql-common`.
    listen: "/etc/mysql/conf.d/sokmo-listen.cnf",
    // The package's `mysqld.cnf` sends the log to a file.
    settings: "/etc/mysql/mysql.conf.d/sokmo.cnf",
    first_data: first_data::MYSQL,
};

pub const MARIADB: Program = Program {
    kind: DatabaseKind::Mariadb,
    // From https://mariadb.org/mariadb_release_signing_key.pgp. It does not expire.
    key: include_str!("mariadb.asc"),
    fingerprint: "177F4010FE56CA3336300305F1656F24C74CD1D8",
    key_path: "/usr/share/keyrings/sokmo-mariadb.asc",
    source_path: "/etc/apt/sources.list.d/sokmo-mariadb.sources",
    pin_path: "/etc/apt/preferences.d/sokmo-mariadb",
    // The maker has one address for each version, but all on one server. The first that fits counts, and
    // Ubuntu can have the same version.
    pin: "Package: libmariadb3 mariadb-* mysql-common
Pin: release o=Ubuntu
Pin-Priority: 500

Package: libmariadb3 mariadb-* mysql-common
Pin: version 1:VERSION.*
Pin-Priority: 600

Package: galera-4
Pin: origin deb.mariadb.org
Pin-Priority: 600

Package: *
Pin: origin deb.mariadb.org
Pin-Priority: -1
",
    apt_path: "/etc/apt/apt.conf.d/54sokmo-mariadb",
    origin: "MariaDB",
    processors: &["amd64", "arm64"],
    package: "mariadb-server",
    unit: "mariadb.service",
    drop_in: "/etc/systemd/system/mariadb.service.d",
    server: "/usr/sbin/mariadbd",
    check: &["--verbose", "--help", "--user=mysql"],
    client: "/usr/bin/mariadb",
    // It would repeat a statement that failed, with the data in it.
    client_options: &["--skip-print-query-on-error"],
    // They want TLS there too, and then "too many connections" looks like a server that is down.
    socket_options: &["--skip-ssl"],
    admin: "/usr/bin/mariadb-admin",
    dump: "mariadb-dump",
    // The package's `50-server.cnf` in this folder has an address too.
    listen: "/etc/mysql/mariadb.conf.d/90-sokmo-listen.cnf",
    settings: "/etc/mysql/mariadb.conf.d/90-sokmo.cnf",
    first_data: first_data::MARIADB,
};

impl Program {
    pub fn of(kind: DatabaseKind) -> Result<&'static Self> {
        match kind {
            DatabaseKind::Mysql => Ok(&MYSQL),
            DatabaseKind::Mariadb => Ok(&MARIADB),
            DatabaseKind::Postgresql => bail!("PostgreSQL comes with the setup of the server"),
        }
    }

    /// The one that Sokmo installed here, or is installing.
    pub fn here(host: &impl Host) -> Result<Option<&'static Self>> {
        state(host)?.map(|installed| Self::of(installed.kind)).transpose()
    }

    /// In this order: without the pin, the source could replace other packages. The source has one
    /// version only, so an update never brings the next one.
    pub fn source_files(&self, version: &str, codename: &str) -> [(&'static str, String); 4] {
        let place = if self.kind == DatabaseKind::Mariadb {
            format!("URIs: https://deb.mariadb.org/{version}/ubuntu/\nSuites: {codename}\nComponents: main\n")
        } else {
            format!(
                "URIs: https://repo.mysql.com/apt/ubuntu/\nSuites: {codename}\nComponents: mysql-{version}-lts\nArchitectures: amd64\n"
            )
        };
        let source = format!(
            "# Managed by the sokmo-agent package.\nTypes: deb\n{place}Signed-By: {}\n",
            self.key_path
        );
        let apt = format!(
            "// Managed by the sokmo-agent package.
Unattended-Upgrade::Origins-Pattern {{ \"origin={},codename=${{distro_codename}}\"; }};
",
            self.origin
        );
        [
            (self.key_path, self.key.into()),
            (self.pin_path, self.pin.replace("VERSION", version)),
            (self.source_path, source),
            (self.apt_path, apt),
        ]
    }

    /// Whether this line of `apt-cache policy` is about the source with this version.
    pub fn is_source(&self, version: &str, codename: &str, line: &str) -> bool {
        line.contains(&if self.kind == DatabaseKind::Mariadb {
            format!("://deb.mariadb.org/{version}/ubuntu {codename}/main ")
        } else {
            format!("://repo.mysql.com/apt/ubuntu {codename}/mysql-{version}-lts ")
        })
    }

    /// What Sokmo writes for it, without [`Self::drop_in_path`].
    pub fn files(&self) -> [&'static str; 6] {
        [
            self.source_path,
            self.pin_path,
            self.apt_path,
            self.key_path,
            self.listen,
            self.settings,
        ]
    }

    /// The folders of the files that Sokmo writes. The package can still be missing.
    pub fn folders(&self) -> [&'static str; 3] {
        let folder = |path: &'static str| path.rsplit_once('/').map_or(path, |(folder, _)| folder);
        [folder(self.listen), folder(self.settings), self.drop_in]
    }

    pub fn drop_in_path(&self) -> String {
        format!("{}/50-sokmo.conf", self.drop_in)
    }
}
