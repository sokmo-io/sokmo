//! The 14 checks: what each one is called, why it matters and who says so.

use serde::{Deserialize, Serialize};

/// One thing that Sokmo looks after on a server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Check {
    /// Only keys open the server.
    KeysOnly,
    /// Every key has a name, and is used.
    Keys,
    /// Only known people have full rights.
    FullRights,
    /// Only the ports that are needed are open.
    Ports,
    /// No database answers the internet.
    Databases,
    /// Repeated wrong sign-ins are blocked.
    WrongSignIns,
    /// Security updates install by themselves.
    SecurityUpdates,
    /// No restart waits.
    Restart,
    /// Everything still gets fixes.
    Versions,
    /// Each site keeps its files to itself.
    SiteFiles,
    /// Error pages show no secrets.
    ErrorPages,
    /// Every site has HTTPS with a good certificate.
    Certificates,
    /// A backup is somewhere else, and locked.
    Backups,
    /// A backup was put back as a test.
    RestoreTests,
}

/// The part of the server that a check is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    /// Who can sign in.
    SignIn,
    /// What answers from outside.
    Network,
    /// Whether fixes arrive.
    Updates,
    /// How sites are kept apart.
    Sites,
    /// Databases and backups.
    Data,
}

/// Who recommends a check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Source {
    /// Its name for a person.
    pub name: &'static str,
    /// The page.
    pub url: &'static str,
}

const fn source(name: &'static str, url: &'static str) -> Source {
    Source { name, url }
}

const CIS: Source = source(
    "CIS Benchmark for Ubuntu 24.04",
    "https://github.com/ComplianceAsCode/content/blob/master/controls/cis_ubuntu2404.yml",
);
const UBUNTU_USERS: Source = source(
    "Ubuntu, user management",
    "https://ubuntu.com/server/docs/how-to/security/user-management/",
);
const UBUNTU_UPDATES: Source = source(
    "Ubuntu, automatic updates",
    "https://ubuntu.com/server/docs/how-to/software/automatic-updates/",
);
const CISA: Source = source(
    "CISA, StopRansomware guide",
    "https://www.cisa.gov/stopransomware/ransomware-guide",
);

impl Check {
    /// All of them, in the order of the page.
    pub const ALL: [Self; 14] = [
        Self::KeysOnly,
        Self::Keys,
        Self::FullRights,
        Self::Ports,
        Self::Databases,
        Self::WrongSignIns,
        Self::SecurityUpdates,
        Self::Restart,
        Self::Versions,
        Self::SiteFiles,
        Self::ErrorPages,
        Self::Certificates,
        Self::Backups,
        Self::RestoreTests,
    ];

    /// Its word in the database and in JSON.
    pub fn key(self) -> &'static str {
        match self {
            Self::KeysOnly => "keys_only",
            Self::Keys => "keys",
            Self::FullRights => "full_rights",
            Self::Ports => "ports",
            Self::Databases => "databases",
            Self::WrongSignIns => "wrong_sign_ins",
            Self::SecurityUpdates => "security_updates",
            Self::Restart => "restart",
            Self::Versions => "versions",
            Self::SiteFiles => "site_files",
            Self::ErrorPages => "error_pages",
            Self::Certificates => "certificates",
            Self::Backups => "backups",
            Self::RestoreTests => "restore_tests",
        }
    }

    /// The part of the server.
    pub fn group(self) -> Group {
        match self {
            Self::KeysOnly | Self::Keys | Self::FullRights => Group::SignIn,
            Self::Ports | Self::Databases | Self::WrongSignIns => Group::Network,
            Self::SecurityUpdates | Self::Restart | Self::Versions => Group::Updates,
            Self::SiteFiles | Self::ErrorPages | Self::Certificates => Group::Sites,
            Self::Backups | Self::RestoreTests => Group::Data,
        }
    }

    /// What is true while it is fine.
    pub fn title(self) -> &'static str {
        match self {
            Self::KeysOnly => "Only keys open the server",
            Self::Keys => "Every key has a name, and is used",
            Self::FullRights => "Only known people have full rights",
            Self::Ports => "Only the ports that are needed are open",
            Self::Databases => "No database answers the internet",
            Self::WrongSignIns => "Repeated wrong sign-ins are blocked",
            Self::SecurityUpdates => "Security updates install by themselves",
            Self::Restart => "No restart waits",
            Self::Versions => "Everything still gets fixes",
            Self::SiteFiles => "Each site keeps its files to itself",
            Self::ErrorPages => "Error pages show no secrets",
            Self::Certificates => "Every site has HTTPS with a good certificate",
            Self::Backups => "A backup is somewhere else, and locked",
            Self::RestoreTests => "A backup was put back as a test",
        }
    }

    /// Why it matters.
    pub fn why(self) -> &'static str {
        match self {
            Self::KeysOnly => "Passwords can be guessed. Keys cannot.",
            Self::Keys => "A key keeps working after a person or a laptop has left.",
            Self::FullRights => "Whoever has full rights can read and change everything on the server.",
            Self::Ports => "Each open port is one more program that strangers can try.",
            Self::Databases => "A database that answers the internet can be attacked directly.",
            Self::WrongSignIns => "Without a limit, a stranger can try again and again.",
            Self::SecurityUpdates => "Known holes are used within days. The fix has to be faster.",
            Self::Restart => "A new kernel protects the server only after a restart.",
            Self::Versions => "Nobody repairs holes in a version that is too old.",
            Self::SiteFiles => "One broken site must not read the files and passwords of another.",
            Self::ErrorPages => "In debug mode, an error page can show passwords to every visitor.",
            Self::Certificates => "Without HTTPS, others on the way can read along.",
            Self::Backups => "When the server is lost, a backup on the same server is lost with it.",
            Self::RestoreTests => "A backup that nobody has tried is only a hope.",
        }
    }

    /// Who says so.
    pub fn sources(self) -> &'static [Source] {
        const KEYS_ONLY: &[Source] = &[
            source("OpenSSH, sshd_config", "https://man.openbsd.org/sshd_config"),
            CIS,
        ];
        const PORTS: &[Source] = &[
            source(
                "Ubuntu, firewall",
                "https://ubuntu.com/server/docs/how-to/security/firewalls/",
            ),
            CIS,
        ];
        const DATABASES: &[Source] = &[
            source(
                "OWASP, database security",
                "https://cheatsheetseries.owasp.org/cheatsheets/Database_Security_Cheat_Sheet.html",
            ),
            source(
                "PostgreSQL, connections",
                "https://www.postgresql.org/docs/18/runtime-config-connection.html",
            ),
            source(
                "MySQL, security guidelines",
                "https://dev.mysql.com/doc/refman/8.4/en/security-guidelines.html",
            ),
            source(
                "MariaDB, remote access",
                "https://mariadb.com/kb/en/configuring-mariadb-for-remote-client-access/",
            ),
        ];
        const WRONG_SIGN_INS: &[Source] = &[
            source(
                "OWASP, authentication",
                "https://cheatsheetseries.owasp.org/cheatsheets/Authentication_Cheat_Sheet.html",
            ),
            source("OpenSSH 9.8", "https://www.openssh.org/txt/release-9.8"),
        ];
        const VERSIONS: &[Source] = &[
            source("Ubuntu, release cycle", "https://ubuntu.com/about/release-cycle"),
            source("PHP, supported versions", "https://www.php.net/supported-versions.php"),
            source("PostgreSQL, versions", "https://www.postgresql.org/support/versioning/"),
            source(
                "MySQL, releases",
                "https://dev.mysql.com/doc/refman/8.4/en/mysql-releases.html",
            ),
            source("MariaDB, releases", "https://mariadb.org/about/#maintenance-policy"),
        ];
        const SITE_FILES: &[Source] = &[
            UBUNTU_USERS,
            source(
                "OWASP, secrets",
                "https://cheatsheetseries.owasp.org/cheatsheets/Secrets_Management_Cheat_Sheet.html",
            ),
        ];
        const ERROR_PAGES: &[Source] = &[
            source(
                "Laravel, debug mode",
                "https://laravel.com/docs/13.x/deployment#debug-mode",
            ),
            source(
                "OWASP, Laravel",
                "https://cheatsheetseries.owasp.org/cheatsheets/Laravel_Cheat_Sheet.html",
            ),
        ];
        const CERTIFICATES: &[Source] = &[
            source(
                "OWASP, transport layer security",
                "https://cheatsheetseries.owasp.org/cheatsheets/Transport_Layer_Security_Cheat_Sheet.html",
            ),
            source("Let’s Encrypt", "https://letsencrypt.org/docs/integration-guide/"),
        ];
        match self {
            Self::KeysOnly => KEYS_ONLY,
            Self::Keys | Self::FullRights => &[UBUNTU_USERS, CIS],
            Self::Ports => PORTS,
            Self::Databases => DATABASES,
            Self::WrongSignIns => WRONG_SIGN_INS,
            Self::SecurityUpdates => &[UBUNTU_UPDATES, CIS],
            Self::Restart => &[UBUNTU_UPDATES],
            Self::Versions => VERSIONS,
            Self::SiteFiles => SITE_FILES,
            Self::ErrorPages => ERROR_PAGES,
            Self::Certificates => CERTIFICATES,
            Self::Backups | Self::RestoreTests => &[CISA],
        }
    }
}
