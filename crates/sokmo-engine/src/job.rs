//! Work that keeps running on a server when the panel or the SSH connection goes away.
//!
//! The panel sends one [`JobRequest`]. The agent runs it as a temporary systemd unit and keeps a
//! small [`JobStatus`] file, which the panel reads whenever it is back. The same ID never runs twice.
//!
//! A status holds only numbers, times and fixed words. Nothing from the request's secrets, the
//! work's data or another program's error text fits in it. There are three exceptions: the names of
//! missing PHP or PostgreSQL extensions, which are few, short and checked, the names of tables that a
//! dump of MySQL or MariaDB cannot hold still, with the same limits, and what apt says while a PHP job works, of
//! which the agent passes on only the lines it knows (see [`JobOutput`]).

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::agent::{DatabaseIdentity, HELPER};
use crate::build::{BuildReport, BuildWork, ComposerVersions, newest_composer};
use crate::database::DatabaseKind;
use crate::known::{self, Unread};
use crate::php::PhpVersion;
use crate::php::extensions::ExtensionChoice;
use crate::php::settings::PhpSettings;
use crate::restore::{Download, Restored, Space, is_copy_name, plain_url};
use crate::target::validate_health_path;
use crate::{RemoteCommand, ValidationError};

/// The first sokmo-agent that runs jobs. An older one answers "Unknown operation".
pub const JOB_AGENT: (u64, u64, u64) = (0, 11, 0);

/// How the agent ends a question about a switch of databases while only PostgreSQL knows the answer. An older
/// agent gives other reasons.
pub const SWITCH_NOT_KNOWN: &str = "PostgreSQL has not said yet whether the switch happened";

/// The first sokmo-agent that knows [`JobWork::BackUp`].
pub const BACKUP_AGENT: (u64, u64, u64) = (0, 12, 0);

/// The first sokmo-agent that knows [`JobWork::ChangePhp`]. An older one answers "Invalid job request".
pub const CHANGE_PHP_AGENT: (u64, u64, u64) = (0, 14, 0);

/// The first sokmo-agent whose [`JobWork::ChangePhp`] takes settings.
pub const PHP_SETTINGS_AGENT: (u64, u64, u64) = (0, 15, 0);

/// The most parts one upload can have, by the rules of S3.
pub const MAX_PARTS: usize = 10_000;

/// How long the request of `job start` may be. A signature takes 67 bytes.
pub const START_LIMIT: usize = 1024 * 1024;

/// How old an ID may be when its job starts. It is far shorter than the time a status file is
/// kept, so an ID whose file is gone can never run again.
pub const JOB_ID_VALID: Duration = Duration::from_secs(24 * 60 * 60);

/// The most lines of [`JobOutput`]. PHP with its extensions takes about 50.
pub const MAX_OUTPUT_LINES: usize = 100;

/// The longest line of [`JobOutput`], in characters. All of them are ASCII.
pub const MAX_OUTPUT_LINE: usize = 160;

/// One piece of work for a server.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobRequest {
    /// A version 7 UUID the panel makes once per job.
    pub id: String,
    /// What to do.
    pub work: JobWork,
    /// When systemd stops it.
    pub limits: JobLimits,
}

/// What a job does, with its settings.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum JobWork {
    /// Dump a site's database, keep nothing, and report how long it took and how big it was.
    MeasureDump {
        /// The site's database on this server.
        database: DatabaseIdentity,
    },
    /// Dump a site's database, encrypt it and send it to storage in parts. The panel finishes the
    /// upload, so a job that is cut off never leaves a file that looks like a backup.
    BackUp {
        /// The site's database on this server.
        database: DatabaseIdentity,
        /// Where the backup goes, and who can open it.
        upload: Upload,
    },
    /// Install a PHP version, or repair it. Does nothing when it is complete.
    InstallPhp {
        /// The version to have afterwards.
        version: PhpVersion,
    },
    /// Install MySQL or MariaDB, or repair it. Does nothing when it is complete. Another version than the
    /// one that is there is refused: that is a move of all data, not an installation.
    InstallDatabase {
        /// Not PostgreSQL, which comes with the server's setup.
        program: DatabaseKind,
        /// One of [`DatabaseKind::versions`].
        version: String,
    },
    /// Remove a PHP version that nothing uses.
    RemovePhp {
        /// The version to remove.
        version: PhpVersion,
    },
    /// Move a live PHP site to another version or give it other settings or extensions, after a trial
    /// beside it. Installs what is missing. If anything fails or the job is cut off, the site is put
    /// back as it was.
    ChangePhp {
        /// The registered site.
        site: u64,
        /// The site's ownership mark, as in [`crate::agent::SiteSpec::owner`].
        owner: String,
        /// The version to have afterwards.
        version: PhpVersion,
        /// The settings to have afterwards. Absent, they stay. Agents before 0.15 refuse this field.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settings: Option<PhpSettings>,
        /// The extensions to have afterwards. Absent, they stay, also with another version. Without another
        /// version or settings, the site needs no live release. Agents that cannot add extensions refuse
        /// this field.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        extensions: Option<ExtensionChoice>,
        /// The page that must answer `200`, as in [`crate::SiteTarget::health_path`].
        health_path: String,
    },
    /// Restore a backup into a new database beside the site's, and check it. The site's own database
    /// is only read. A job that does not succeed leaves no new database.
    RestoreDatabase {
        /// The site's database on this server.
        database: DatabaseIdentity,
        /// The backup.
        download: Download,
        /// The name the new database gets, from [`crate::restore::copy_name`]. `None` removes it after
        /// the check: a test of the backup.
        keep_as: Option<String>,
    },
    /// Give a copy the name of the site's database, and that one another name, both or neither.
    /// The app's connections are closed.
    SwitchDatabase {
        /// The site's database on this server.
        database: DatabaseIdentity,
        /// The copy the site will use.
        copy: String,
        /// The name the database it uses now gets.
        keep_as: String,
    },
    /// Remove a copy of a site's database. Does nothing when it is already gone.
    RemoveCopy {
        /// The site's database on this server, which stays.
        database: DatabaseIdentity,
        /// The copy.
        copy: String,
        /// The job that made it. A database with this name that another job made stays then. Needs
        /// [`crate::copies::COPIES_AGENT`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        job: Option<String>,
    },
    /// Build a release of a PHP site from its code. See [`crate::build`]. Agents before 0.17 refuse it.
    Build(BuildWork),
    /// Choose the Composer that builds.
    SetComposer {
        /// The one to have afterwards, so asking twice changes nothing more. The server stays with it. Absent, it
        /// is the newest one of getcomposer.org, and builds keep it up to date from then on.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<String>,
        /// Without `version`: the newest one as the person saw it, which is taken instead of a look at
        /// getcomposer.org. It never replaces a higher one. An agent that does not know this field refuses it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        newest: Option<String>,
    },
}

/// An upload the panel opened. It lets the server write parts of this one object and nothing else.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Upload {
    /// The age public key to encrypt for.
    pub recipient: String,
    /// The signed URL that all parts share, without the part number and the signature.
    pub url: String,
    /// The size of every part but the last.
    pub part_mib: u32,
    /// One signature per part, in order.
    pub signatures: Vec<String>,
}

impl Upload {
    /// Where to `PUT` a part, counted from 1. `None` when the panel signed fewer.
    pub fn part_url(&self, number: usize) -> Option<String> {
        let signature = self.signatures.get(number.checked_sub(1)?)?;
        Some(format!("{}&partNumber={number}&X-Amz-Signature={signature}", self.url))
    }

    /// The URL and signatures end up in curl's settings, where a quote or a line break would add one.
    fn valid(&self) -> bool {
        let recipient = self
            .recipient
            .strip_prefix("age1")
            .is_some_and(|key| key.len() == 58 && key.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()));
        recipient
            && plain_url(&self.url)
            && (5..=128).contains(&self.part_mib)
            && (1..=MAX_PARTS).contains(&self.signatures.len())
            && self.signatures.iter().all(|signature| {
                signature.len() == 64 && signature.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            })
    }
}

/// The kind of a job, without its settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    /// See [`JobWork::MeasureDump`].
    MeasureDump,
    /// See [`JobWork::BackUp`].
    BackUp,
    /// See [`JobWork::InstallPhp`].
    InstallPhp,
    /// See [`JobWork::InstallDatabase`].
    InstallDatabase,
    /// See [`JobWork::RemovePhp`].
    RemovePhp,
    /// See [`JobWork::ChangePhp`].
    ChangePhp,
    /// See [`JobWork::RestoreDatabase`].
    RestoreDatabase,
    /// See [`JobWork::SwitchDatabase`].
    SwitchDatabase,
    /// See [`JobWork::RemoveCopy`].
    RemoveCopy,
    /// See [`JobWork::Build`].
    Build,
    /// See [`JobWork::SetComposer`].
    SetComposer,
    /// A word from a newer agent.
    #[serde(other)]
    Unknown,
}

impl JobKind {
    /// Whether it can run apt. Such a job needs the whole system, and a stop waits until dpkg is done.
    pub fn changes_packages(self) -> bool {
        matches!(
            self,
            Self::InstallPhp | Self::InstallDatabase | Self::RemovePhp | Self::ChangePhp
        )
    }

    /// Whether it goes through the commands of [`crate::build`], beside the other jobs.
    pub fn builds(self) -> bool {
        matches!(self, Self::Build | Self::SetComposer)
    }
}

impl JobWork {
    /// The site's database that it is about.
    pub fn database(&self) -> Option<&DatabaseIdentity> {
        match self {
            Self::MeasureDump { database }
            | Self::BackUp { database, .. }
            | Self::RestoreDatabase { database, .. }
            | Self::SwitchDatabase { database, .. }
            | Self::RemoveCopy { database, .. } => Some(database),
            Self::InstallPhp { .. }
            | Self::InstallDatabase { .. }
            | Self::RemovePhp { .. }
            | Self::ChangePhp { .. }
            | Self::Build(_)
            | Self::SetComposer { .. } => None,
        }
    }

    /// The kind to show and store.
    pub fn kind(&self) -> JobKind {
        match self {
            Self::MeasureDump { .. } => JobKind::MeasureDump,
            Self::BackUp { .. } => JobKind::BackUp,
            Self::InstallPhp { .. } => JobKind::InstallPhp,
            Self::InstallDatabase { .. } => JobKind::InstallDatabase,
            Self::RemovePhp { .. } => JobKind::RemovePhp,
            Self::ChangePhp { .. } => JobKind::ChangePhp,
            Self::RestoreDatabase { .. } => JobKind::RestoreDatabase,
            Self::SwitchDatabase { .. } => JobKind::SwitchDatabase,
            Self::RemoveCopy { .. } => JobKind::RemoveCopy,
            Self::Build(_) => JobKind::Build,
            Self::SetComposer { .. } => JobKind::SetComposer,
        }
    }
}

/// Hard limits for the whole job, enforced by systemd and the kernel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobLimits {
    /// How long it may run.
    pub seconds: u32,
    /// Memory for all its processes together. PostgreSQL's own processes are not part of the job.
    pub memory_mib: u32,
    /// The largest file it may write. Only a job that changes packages can write outside the
    /// agent's job folder.
    pub file_mib: u32,
}

impl JobLimits {
    /// For a dump that is streamed: it needs time, but no disk.
    pub const STREAMED_DUMP: Self = Self {
        seconds: 6 * 60 * 60,
        memory_mib: 512,
        file_mib: 1,
    };

    /// For a restore, which is streamed too. The file holds the list of what to restore.
    pub const RESTORE: Self = Self {
        seconds: 12 * 60 * 60,
        memory_mib: 768,
        file_mib: 32,
    };

    /// For a switch or a removal of a database.
    pub const DATABASE: Self = Self {
        seconds: 10 * 60,
        memory_mib: 256,
        file_mib: 1,
    };

    /// For a build. The memory is what the build itself may use, and the file its largest one.
    pub const BUILD: Self = Self {
        seconds: 15 * 60,
        memory_mib: crate::build::MEMORY,
        file_mib: 1024,
    };

    /// For the download of Composer.
    pub const COMPOSER: Self = Self {
        seconds: 5 * 60,
        memory_mib: 128,
        file_mib: 32,
    };

    /// For apt, which can first wait 10 minutes for another program that uses it.
    pub const PACKAGES: Self = Self {
        seconds: 30 * 60,
        memory_mib: 1024,
        file_mib: 1024,
    };
}

impl JobRequest {
    /// Checks everything that becomes part of a path, a unit or a command.
    pub fn validate(&self) -> Result<(), ValidationError> {
        let JobLimits {
            seconds,
            memory_mib,
            file_mib,
        } = self.limits;
        let identity = DatabaseIdentity::valid;
        // For MySQL and MariaDB there are backups and tests of them, and no copies that stay.
        let postgresql = |database: &DatabaseIdentity| database.kind == DatabaseKind::Postgresql;
        let work = match &self.work {
            JobWork::MeasureDump { database } => identity(database),
            JobWork::BackUp { database, upload } => identity(database) && upload.valid(),
            JobWork::InstallPhp { .. } | JobWork::RemovePhp { .. } => true,
            JobWork::InstallDatabase { program, version } => {
                *program != DatabaseKind::Postgresql && program.versions().contains(&version.as_str())
            }
            JobWork::ChangePhp {
                site,
                owner,
                health_path,
                settings,
                extensions,
                version: _,
            } => {
                extensions.map_or(Ok(()), ExtensionChoice::validate)?;
                *site > 0
                    && crate::database::valid_owner(owner)
                    && validate_health_path(health_path).is_ok()
                    && settings.is_none_or(|settings| settings.validate().is_ok())
            }
            JobWork::RestoreDatabase {
                database,
                download,
                keep_as,
            } => {
                (postgresql(database) || keep_as.is_none())
                    && identity(database)
                    && download.valid()
                    && keep_as.as_ref().is_none_or(|name| is_copy_name(name, &database.name))
            }
            JobWork::SwitchDatabase {
                database,
                copy,
                keep_as,
            } => {
                postgresql(database)
                    && identity(database)
                    && copy != keep_as
                    && [copy, keep_as].iter().all(|name| is_copy_name(name, &database.name))
            }
            JobWork::RemoveCopy { database, copy, job } => {
                postgresql(database)
                    && identity(database)
                    && is_copy_name(copy, &database.name)
                    && job.as_ref().is_none_or(|job| job_id_time(job).is_some())
            }
            JobWork::Build(build) => build.valid() && memory_mib >= crate::build::LEAST_MEMORY,
            JobWork::SetComposer { version, newest } => {
                let named = [version, newest].into_iter().flatten();
                (version.is_none() || newest.is_none())
                    && named.into_iter().all(|one| newest_composer([&**one]).is_some())
            }
        };
        // A limit that is reached while dpkg works leaves apt broken.
        let work = work
            && (!self.work.kind().changes_packages()
                || (seconds >= JobLimits::PACKAGES.seconds
                    && memory_mib >= JobLimits::PACKAGES.memory_mib
                    && file_mib >= JobLimits::PACKAGES.file_mib));
        let valid = job_id_time(&self.id).is_some()
            && (60..=24 * 60 * 60).contains(&seconds)
            && (64..=4096).contains(&memory_mib)
            && (1..=1024).contains(&file_mib)
            && work;
        if valid { Ok(()) } else { Err(ValidationError::Job) }
    }
}

/// When the version 7 UUID `id` was made, in milliseconds since 1970. `None` for anything else,
/// including other ways to write the same UUID: an ID is also a file and unit name.
pub fn job_id_time(id: &str) -> Option<u64> {
    let shape = id.len() == 36
        && id.bytes().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => byte == b'-',
            14 => byte == b'7',
            19 => matches!(byte, b'8' | b'9' | b'a' | b'b'),
            _ => byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte),
        });
    let time = format!("{}{}", id.get(..8)?, id.get(9..13)?);
    shape.then(|| u64::from_str_radix(&time, 16).ok()).flatten()
}

/// Where a job is. Only [`JobState::Running`] can still change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// It is starting or working.
    Running,
    /// It did everything it had to.
    Succeeded,
    /// See [`JobStatus::problem`].
    Failed,
    /// Someone asked it to stop.
    Stopped,
    /// A word from a newer agent. [`JobStatus::finished_at`] still tells whether it ended.
    #[serde(other)]
    Unknown,
}

/// The part of the work a job reached last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStep {
    /// Accepted; its unit is not working yet.
    Starting,
    /// Reading from `pg_dump`, `mysqldump` or `mariadb-dump`.
    Dumping,
    /// Adding packages, or waiting for another program that uses apt.
    Installing,
    /// Removing packages, or waiting for another program that uses apt.
    Removing,
    /// Checking the live release against another PHP version.
    Checking,
    /// Asking a second PHP-FPM, with the new version, for the health page.
    Trying,
    /// Moving the live site to the new version and checking its health.
    Changing,
    /// The site answers on the new version. Its workers finish their jobs and follow.
    RestartingWorkers,
    /// Putting the site back on its old version.
    Restoring,
    /// Reading the start of the backup, which says what is in it, and looking for room.
    ReadingBackup,
    /// Reading the backup from storage into the new database.
    RestoringData,
    /// All data is in. The database program builds the indexes and checks the keys.
    BuildingIndexes,
    /// Counting tables and rows in the new database.
    CountingRows,
    /// Closing the app's connections and changing the names.
    SwitchingDatabase,
    /// Removing a copy.
    RemovingDatabase,
    /// Getting the code of a build.
    GettingCode,
    /// Getting Composer when it is missing, and the packages of the app. Nothing of the app runs.
    InstallingPackages,
    /// Running the app's own scripts.
    PreparingApp,
    /// Checking the result and packing it.
    PackingRelease,
    /// Getting another Composer.
    GettingComposer,
    /// A word from a newer agent.
    #[serde(other)]
    Unknown,
}

/// Why a job failed. A fixed list: error text from other programs can hold names and data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobProblem {
    /// systemd did not start the unit.
    NotStarted,
    /// `pg_dump`, `mysqldump` or `mariadb-dump` ended with an error, or before the end of the database.
    DumpFailed,
    /// Another session held a lock on a table for too long.
    TableLocked,
    /// A table got other columns while MySQL or MariaDB was read, so the dump would not be whole.
    TableChanged,
    /// The built-in key of the packages is not the expected one. Nothing was changed.
    WrongKey,
    /// apt cannot read the source of the packages.
    PackageSource,
    /// Another program used apt for too long.
    PackagesBusy,
    /// apt or dpkg ended with an error, or what they installed does not start.
    PackagesFailed,
    /// The server has MySQL and was asked for MariaDB, or the other way round. Nothing was changed.
    OtherDatabaseProgram,
    /// The server has another version of the program already. Nothing was changed.
    OtherDatabaseVersion,
    /// A program of this kind is there that Sokmo did not install. Nothing was changed.
    ForeignDatabase,
    /// The program has no packages for this server's processor. Nothing was changed.
    NoPackagesForProcessor,
    /// The server has too little memory for one more database program. Nothing was changed.
    ServerTooSmall,
    /// PostgreSQL refused the settings that leave memory for the program beside it.
    PostgresRefused,
    /// Something uses the PHP version, so it stays as it is.
    PhpInUse,
    /// `php` in the server's terminal is this version, and there is another one to choose instead.
    PhpInTerminal,
    /// apt would remove other packages too, so nothing was removed.
    OtherPackages,
    /// A deploy or another command of the site is at work. Nothing was changed.
    SiteBusy,
    /// The site is not as it was when the job started. Nothing was changed.
    SiteChanged,
    /// The live site does not answer `200` on its health page, before any change.
    SiteUnhealthy,
    /// Composer's own check wants a newer PHP. Nothing was changed.
    NeedsNewerPhp,
    /// See [`JobStatus::missing`]. Nothing was changed.
    MissingExtensions,
    /// See [`JobStatus::missing`]: the PHP version has no package for these extensions. Nothing was changed.
    ExtensionsUnavailable,
    /// See [`JobStatus::missing`]: in the trial, PHP started without these extensions. The live site was not
    /// touched.
    ExtensionsNotLoaded,
    /// The check of the live release did not give an answer. Nothing was changed.
    CheckFailed,
    /// systemd did not start the trial. That says nothing about PHP. The live site was not touched.
    TrialNotStarted,
    /// The new version did not start or answer `200` in the trial. The live site was not touched.
    TrialFailed,
    /// The live site did not work on the new version, and is back on the old one.
    PhpUndone,
    /// The live site did not work on the new version, and does not work on the old one now either.
    PhpNotRestored,
    /// Storage said no to a part, and will say it again.
    UploadRefused,
    /// Storage could not be reached or had an error, also after several tries.
    UploadFailed,
    /// The backup needs more parts than the panel signed.
    TooLarge,
    /// Storage does not give the backup, and will say so again.
    DownloadRefused,
    /// Storage could not be reached or broke off, also after several tries.
    DownloadFailed,
    /// The file is cut off or was changed.
    BackupDamaged,
    /// The key does not open the file.
    BackupKey,
    /// The backup comes from a newer version of the program than the server has.
    OlderPostgres,
    /// See [`JobStatus::missing`]: the server does not have these PostgreSQL extensions.
    MissingDatabaseExtensions,
    /// See [`JobStatus::missing`]: only a superuser may add these PostgreSQL extensions, and the site's
    /// database does not have them.
    ExtensionsNotAllowed,
    /// See [`JobStatus::space`].
    DiskSpace,
    /// The disk has room, and cannot take so many more files.
    DiskFiles,
    /// `pg_restore`, `mysql` or `mariadb` ended with an error.
    RestoreFailed,
    /// The new database does not have what the backup lists.
    RestoreIncomplete,
    /// The databases could not change names. Nothing was changed.
    SwitchFailed,
    /// The copy is not on the server, or not Sokmo's.
    CopyMissing,
    /// PostgreSQL did not remove the copy.
    RemoveFailed,
    /// GitHub did not give the code: its address was too old, or the commit is gone.
    CodeRefused,
    /// The code did not arrive whole, or could not be unpacked.
    CodeFailed,
    /// The code is larger, or has more files, than a build takes.
    CodeTooLarge,
    /// A path or a link in the code leads out of its folder.
    CodeUnsafe,
    /// Files of the code are in Git LFS, and the copy that GitHub gives has only their pointers.
    CodeUsesLfs,
    /// The code uses Git submodules, which the copy that GitHub gives leaves out.
    CodeUsesSubmodules,
    /// The code is not a Laravel app with its files at the top.
    NotLaravel,
    /// `package.json` has a build script, and the server has no Node.js.
    NeedsNode,
    /// The server could not get Composer, or got another file than the published one.
    ComposerSource,
    /// It got Composer and could not keep it, as with a full disk.
    ComposerNotSaved,
    /// `composer.lock` does not fit `composer.json`.
    LockMismatch,
    /// A package, or the app itself, does not work with the PHP version of the site.
    PackagesNeedOtherPhp,
    /// A package source wants a sign-in, or another one.
    PackageSignIn,
    /// A package source could not be reached.
    PackagesUnreachable,
    /// Composer ended with another error.
    ComposerFailed,
    /// The command after the packages ended with an error.
    BuildCommandFailed,
    /// Something that every release has is not in the result.
    ReleaseIncomplete,
    /// The server has too little free memory for the build. See [`JobStatus::build`].
    ServerMemory,
    /// It reached [`JobLimits::seconds`].
    TimeLimit,
    /// It reached [`JobLimits::memory_mib`].
    MemoryLimit,
    /// It ended without a result, as when the server restarts.
    Interrupted,
    /// A word from a newer agent.
    #[serde(other)]
    Unknown,
}

impl JobProblem {
    /// What to tell a person about a job with a database in this program.
    pub fn message_for(self, program: DatabaseKind) -> &'static str {
        match (self, program) {
            (Self::DumpFailed, DatabaseKind::Mysql) => "mysqldump stopped with an error. Check that MySQL is running.",
            (Self::OlderPostgres, DatabaseKind::Mysql) => {
                "The backup comes from a newer MySQL than this server has. Restore it on a newer server."
            }
            (Self::RestoreFailed, DatabaseKind::Mysql) => "MySQL refused a part of the backup.",
            (Self::DumpFailed, DatabaseKind::Mariadb) => {
                "mariadb-dump stopped with an error. Check that MariaDB is running."
            }
            (Self::OlderPostgres, DatabaseKind::Mariadb) => {
                "The backup comes from a newer MariaDB than this server has. Restore it on a newer server."
            }
            (Self::RestoreFailed, DatabaseKind::Mariadb) => "MariaDB refused a part of the backup.",
            _ => self.message(),
        }
    }

    /// What to tell a person about a build.
    pub fn message_for_build(self) -> &'static str {
        match self {
            Self::DiskSpace => "The server has too little free disk space for a build. Free some, then deploy again.",
            Self::MissingExtensions => {
                "The new release needs PHP extensions that this site does not have. The log says which."
            }
            _ => self.message(),
        }
    }

    /// What to tell a person. Where a program of databases has a name in it, that is PostgreSQL.
    pub fn message(self) -> &'static str {
        match self {
            Self::NotStarted => "The server could not start the job.",
            Self::DumpFailed => "pg_dump stopped with an error. Check that PostgreSQL is running.",
            Self::TableLocked => "A table stayed locked by another session, such as a migration.",
            Self::TableChanged => {
                "A table was changed while the backup ran, such as by a migration. Try again when that is done."
            }
            Self::WrongKey => "The signing key for the packages is not the expected one. Nothing was changed.",
            Self::PackageSource => {
                "The server could not read the source of the packages. Check its internet connection, and that no \
                 other source for the same program is set up."
            }
            Self::PackagesBusy => "Another program is installing packages on the server. Try again when it is done.",
            Self::PackagesFailed => {
                "apt stopped with an error. See /var/log/apt/term.log on the server, then try again."
            }
            Self::OtherDatabaseProgram => {
                "MySQL and MariaDB cannot run on one server. Use the one that is there, or another server."
            }
            Self::OtherDatabaseVersion => "The server has another version already, and all its sites share it.",
            Self::ForeignDatabase => "The server has a database that Sokmo did not install. Nothing was changed.",
            Self::NoPackagesForProcessor => {
                "MySQL has no packages for this server's processor. MariaDB and PostgreSQL work here."
            }
            Self::ServerTooSmall => "The server has too little memory for one more database. Nothing was changed.",
            Self::PostgresRefused => {
                "PostgreSQL did not take its new settings, which leave memory for the new program. Look at its log, then \
                 try again."
            }
            Self::PhpInUse => "A service or a running process on the server uses this PHP version.",
            Self::PhpInTerminal => {
                "This PHP version is the one chosen for the terminal. Choose another one there first."
            }
            Self::OtherPackages => "Other packages on the server need this PHP version. Nothing was removed.",
            Self::SiteBusy => "A deploy or another command of this site is running. Try again when it is done.",
            Self::SiteChanged => "The site changed since this was asked. Nothing was done. Try again.",
            Self::SiteUnhealthy => {
                "The site does not answer on its health page now. Repair it first, then change its PHP version."
            }
            Self::NeedsNewerPhp => "The live release needs a newer PHP version than this one. Nothing was changed.",
            Self::MissingExtensions => {
                "The live release needs PHP extensions that this PHP version does not have on the server. Nothing \
                 was changed."
            }
            Self::ExtensionsUnavailable => {
                "The server cannot install a PHP extension of this site for this PHP version. Nothing was changed."
            }
            Self::ExtensionsNotLoaded => {
                "In a trial, PHP started without an extension of this site. The live site was not touched."
            }
            Self::CheckFailed => {
                "The server could not check the live release with this PHP version. Nothing was changed."
            }
            Self::TrialNotStarted => "The server could not start the trial. The live site was not touched. Try again.",
            Self::TrialFailed => {
                "In a trial with the new PHP version, the health page did not answer 200. The live site was not \
                 touched."
            }
            Self::PhpUndone => "The site did not work on the new PHP version, so it is back on the old one.",
            Self::PhpNotRestored => {
                "The site did not work on the new PHP version, and going back to the old one did not work either. \
                 Check the site now."
            }
            Self::UploadRefused => "The storage service refused the upload. Test the storage connection.",
            Self::UploadFailed => "The server could not send the backup to storage, also after several tries.",
            Self::TooLarge => "The database grew too much during the backup. Try again.",
            Self::DownloadRefused => {
                "The storage service did not give the backup. Check that the file is still in the bucket, and test \
                 the storage connection."
            }
            Self::DownloadFailed => "The server could not read the backup from storage, also after several tries.",
            Self::BackupDamaged => {
                "The backup file is damaged or cut off, so it cannot be restored. Choose another one."
            }
            Self::BackupKey => "The backup was made with another key, so this one does not open it.",
            Self::OlderPostgres => {
                "The backup comes from a newer PostgreSQL than this server has. Restore it on a newer server."
            }
            Self::MissingDatabaseExtensions => {
                "The backup needs PostgreSQL extensions that this server does not have. Install them, then try again."
            }
            Self::ExtensionsNotAllowed => {
                "The backup needs PostgreSQL extensions that only a superuser may add. Add them to the site's \
                 database first, then try again."
            }
            Self::DiskSpace => "The server does not have enough free disk space for one more database.",
            Self::DiskFiles => {
                "The disk of the server cannot take enough new files: it has too few free inodes. Remove files that \
                 nobody needs, then try again."
            }
            Self::RestoreFailed => {
                "PostgreSQL refused a part of the backup. Its log, in /var/log/postgresql on the server, says which."
            }
            Self::RestoreIncomplete => "The new database does not have every table of the backup, so it was removed.",
            Self::SwitchFailed => {
                "The database was busy the whole time, so nothing was changed. Try again in a quieter moment."
            }
            Self::CopyMissing => "This copy of the database is no longer on the server.",
            Self::RemoveFailed => "PostgreSQL could not remove the copy. Try again.",
            Self::CodeRefused => "GitHub did not give the code. Deploy again.",
            Self::CodeFailed => "The code could not be downloaded or unpacked. Deploy again.",
            Self::CodeTooLarge => "The code is too large to build on a server.",
            Self::CodeUnsafe => "A path or a link in the code leads out of its folder, so it was not unpacked.",
            Self::CodeUsesLfs => {
                "The repository keeps files in Git LFS, and GitHub leaves them out of the copy for the server. Build \
                 with GitHub Actions instead."
            }
            Self::CodeUsesSubmodules => {
                "The repository has Git submodules, and GitHub leaves them out of the copy for the server. Build \
                 with GitHub Actions instead."
            }
            Self::NotLaravel => "The code is not a Laravel app with its files at the top of the repository.",
            Self::NeedsNode => {
                "This app builds its frontend with Node.js. A server cannot do that yet, so build with GitHub Actions."
            }
            Self::ComposerSource => {
                "The server could not get Composer from getcomposer.org. Check its network, then try again."
            }
            Self::ComposerNotSaved => "The server could not save Composer. Check its disk, then try again.",
            Self::LockMismatch => {
                "composer.lock does not fit composer.json. Run composer update on your computer and push both files."
            }
            Self::PackagesNeedOtherPhp => {
                "The app or one of its packages does not work with the PHP version of this site. The log says which."
            }
            Self::PackageSignIn => "A package needs a sign-in that this site does not have.",
            Self::PackagesUnreachable => "The server could not reach a source of packages. Deploy again.",
            Self::ComposerFailed => "Composer could not install the packages. The log says why.",
            Self::BuildCommandFailed => "A command of the build failed. The log says why.",
            Self::ReleaseIncomplete => "The build ended, but a part of the release is missing. The log says which.",
            Self::ServerMemory => "The server has too little free memory for this build.",
            Self::TimeLimit => "It took longer than its time limit.",
            Self::MemoryLimit => "It needed more memory than its limit.",
            Self::Interrupted => "It was cut off, for example by a server restart.",
            Self::Unknown => "It failed for a reason this version of Sokmo does not know. Update Sokmo to see it.",
        }
    }
}

impl std::fmt::Display for JobProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for JobProblem {}

/// What the agent keeps and reports about a job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobStatus {
    /// The ID from the request.
    pub id: String,
    /// What it does.
    pub kind: JobKind,
    /// Where it is.
    pub state: JobState,
    /// The part of the work it reached last.
    pub step: JobStep,
    /// Seconds since 1970, by the server's clock.
    pub started_at: u64,
    /// When this status was written.
    pub updated_at: u64,
    /// Set once the state is final.
    pub finished_at: Option<u64>,
    /// The size of the compressed dump so far. For a backup, what storage has accepted so far. For a
    /// restore, what was read from storage so far.
    pub bytes: u64,
    /// The major version of the PostgreSQL that made the dump. It restores into this one or newer.
    #[serde(default)]
    pub postgres: Option<u16>,
    /// The program whose database this job is about.
    #[serde(default, skip_serializing_if = "DatabaseKind::is_default")]
    pub database: DatabaseKind,
    /// The version of the MySQL or MariaDB that made the dump, such as `9.7.4`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
    /// Tables that MySQL or MariaDB cannot hold still for a dump, because they are not InnoDB. What the app writes
    /// into them meanwhile may be in the dump in part. The app chooses these names, so there are at most
    /// [`crate::laravel_php::MAX_MISSING`], each a [`plain_line`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unsteady: Vec<String>,
    /// Set when the job failed.
    pub problem: Option<JobProblem>,
    /// The PHP extensions the release needs and the server does not have, such as `gmp`. The app can
    /// choose these words, so there are at most [`crate::laravel_php::MAX_MISSING`] short names. For a
    /// restore, PostgreSQL extensions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<String>,
    /// What the health page answered last when it was not `200`. `None` when there was no answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<u16>,
    /// After a change of PHP version: what still ran on the old one when the job ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_php: Option<OldPhp>,
    /// What a restore made. The panel shows it before a person switches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored: Option<Restored>,
    /// Set with [`JobProblem::DiskSpace`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<Space>,
    /// With [`JobProblem::ForeignDatabase`], the first file that Sokmo did not make in the folder of an
    /// installation that was cut off. Anybody can have chosen the name, so it is a [`plain_line`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_the_way: Option<String>,
    /// What apt says, for a person who watches a job with packages. Empty from agents before 0.15.0.
    #[serde(default, skip_serializing_if = "JobOutput::is_empty")]
    pub output: JobOutput,
    /// What a build did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<BuildReport>,
    /// After [`JobWork::SetComposer`], also when it failed, and every build that came to Composer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composer: Option<ComposerVersions>,
}

/// The last lines a program printed. It never grows beyond [`MAX_OUTPUT_LINES`] short lines, so a
/// status stays small whatever the program prints.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct JobOutput {
    /// How many lines came before these and are gone.
    pub before: u32,
    /// The lines, the newest last.
    pub lines: Vec<String>,
}

impl JobOutput {
    /// Whether nothing was printed.
    pub fn is_empty(&self) -> bool {
        self.before == 0 && self.lines.is_empty()
    }

    /// Adds a line, without colours and control characters. Returns `false` for an empty line and one
    /// that is there already: apt says some things once for the download and again for the work.
    pub fn push(&mut self, line: &str) -> bool {
        let line = plain_line(line);
        if line.is_empty() || self.lines.contains(&line) {
            return false;
        }
        if self.lines.len() >= MAX_OUTPUT_LINES {
            self.lines.remove(0);
            self.before = self.before.saturating_add(1);
        }
        self.lines.push(line);
        true
    }

    /// The lines after the first `seen`, and how many there were by now, to ask with the next time.
    /// The limits hold here too, whatever the server sent.
    pub fn after(&self, seen: u32) -> (Vec<String>, u32) {
        let count = u32::try_from(self.lines.len()).unwrap_or(u32::MAX);
        let skip = usize::try_from(seen.saturating_sub(self.before)).unwrap_or(usize::MAX);
        let skip = skip.max(self.lines.len().saturating_sub(MAX_OUTPUT_LINES));
        let lines = self.lines.iter().skip(skip).map(|line| plain_line(line)).collect();
        (lines, self.before.saturating_add(count).max(seen))
    }
}

/// A line as a person reads it: without escape sequences and control characters, in ASCII, so nothing
/// in it can hide or turn text around, and at most [`MAX_OUTPUT_LINE`] long.
pub fn plain_line(line: &str) -> String {
    let mut plain = without_escapes(line, |char| if matches!(char, ' '..='~') { char } else { '?' });
    // Every character is one byte now.
    if plain.len() > MAX_OUTPUT_LINE {
        plain.truncate(MAX_OUTPUT_LINE - 3);
        plain.push_str("...");
    }
    plain
}

/// The same for the log of a build, which can be in any language: only what hides or turns text around is
/// replaced, and nothing is cut.
pub fn readable_line(line: &str) -> String {
    without_escapes(line, |char| match char {
        '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' => '?',
        char => char,
    })
}

fn without_escapes(line: &str, keep: impl Fn(char) -> char) -> String {
    let mut plain = String::new();
    let mut rest = line.chars();
    while let Some(char) = rest.next() {
        match char {
            '\u{1b}' => match rest.next() {
                // Colours and moves of the cursor end with a letter or one of a few signs.
                Some('[') => {
                    rest.by_ref().find(|char| ('@'..='~').contains(char));
                }
                // A title or a link ends with a bell or with `ESC \`.
                Some(']') => {
                    let mut before = ' ';
                    for char in rest.by_ref() {
                        if char == '\u{7}' || (before == '\u{1b}' && char == '\\') {
                            break;
                        }
                        before = char;
                    }
                }
                _ => {}
            },
            '\t' => plain.push(' '),
            char if char.is_control() => {}
            char => plain.push(keep(char)),
        }
    }
    plain.truncate(plain.trim_end().len());
    plain
}

/// How many processes of a site run on the PHP version it had before. None of them is wrong: they
/// finish what they do, and whatever starts next uses the new version.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OldPhp {
    /// Of the web server.
    pub web: u32,
    /// Queue workers.
    pub workers: u32,
    /// A run of the scheduler, and its tasks in the background.
    pub scheduler: u32,
    /// Others of the same Linux user, such as a command in an SSH session.
    pub other: u32,
}

impl OldPhp {
    /// All of them.
    pub fn total(self) -> u32 {
        self.web + self.workers + self.scheduler + self.other
    }
}

/// The agent's answer to every job command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "snake_case")]
#[expect(clippy::large_enum_variant, reason = "there is one for each command, never a list")]
pub enum JobAnswer {
    /// The job with the ID that was asked for.
    Job(JobStatus),
    /// Nothing was started: a server runs one job at a time. The ID can be used again.
    Busy {
        /// The job that is running.
        running: String,
    },
    /// The server has no job with this ID.
    Unknown,
}

impl JobAnswer {
    /// Reads the agent's output.
    pub fn parse(output: &str) -> Result<Self, Unread> {
        let mut answer = known::read(output)?;
        // It is over in a way that only a newer agent knows, which is no success. Every reader shows the problem.
        if let Self::Job(status) = &mut answer
            && status.state == JobState::Unknown
            && status.finished_at.is_some()
        {
            status.problem.get_or_insert(JobProblem::Unknown);
        }
        Ok(answer)
    }
}

/// Starts a job, or reports on it if this ID was started before. So after a lost connection it is
/// safe to send the same request again.
pub fn start(request: &JobRequest) -> Result<RemoteCommand, ValidationError> {
    request.validate()?;
    let verb = if request.work.kind().builds() { "build" } else { "job" };
    Ok(RemoteCommand {
        key: format!("{verb}.start"),
        script: format!("{HELPER} {verb} start"),
        display: "Start a job on the server".into(),
        stdin: Some(serde_json::to_vec(request).map_err(|_| ValidationError::Job)?),
        timeout: Duration::from_secs(60),
    })
}

/// Reads a job's status.
pub fn status(id: &str) -> Result<RemoteCommand, ValidationError> {
    about("status", id, 30)
}

/// Asks systemd whether the unit of a job still works, for a job whose record nobody can read.
pub fn unit(id: &str) -> Result<RemoteCommand, ValidationError> {
    job_id_time(id).ok_or(ValidationError::Job)?;
    Ok(RemoteCommand {
        key: "job.unit".into(),
        script: format!("systemctl show --property=ActiveState --value sokmo-job-{id}.service"),
        display: "Look whether the job still runs".into(),
        stdin: None,
        timeout: Duration::from_secs(15),
    })
}

/// Stops a job and waits until it ended. A job that already ended keeps its result, and one that
/// is changing packages finishes that first.
pub fn stop(id: &str) -> Result<RemoteCommand, ValidationError> {
    about("stop", id, 90)
}

fn about(verb: &str, id: &str, seconds: u64) -> Result<RemoteCommand, ValidationError> {
    job_id_time(id).ok_or(ValidationError::Job)?;
    Ok(RemoteCommand {
        key: format!("job.{verb}"),
        script: format!("{HELPER} job {verb} {id}"),
        display: format!("Job {verb}"),
        stdin: None,
        timeout: Duration::from_secs(seconds),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "019b4d3c-7a00-7c3e-9b1a-0123456789ab";

    fn database() -> DatabaseIdentity {
        DatabaseIdentity {
            name: "shop".into(),
            owner: "owner-1".into(),
            kind: DatabaseKind::Postgresql,
        }
    }

    fn request() -> JobRequest {
        JobRequest {
            id: ID.into(),
            work: JobWork::MeasureDump { database: database() },
            limits: JobLimits::STREAMED_DUMP,
        }
    }

    #[test]
    fn words_from_a_newer_agent_do_not_hide_the_rest() {
        let answer = format!(
            r#"{{"answer":"job","id":"{ID}","kind":"move_site","state":"paused","step":"packing","started_at":1,
            "updated_at":2,"finished_at":3,"bytes":4,"problem":"moon_phase","mood":"good"}}"#
        );
        let Ok(JobAnswer::Job(status)) = JobAnswer::parse(&answer) else {
            panic!("the answer was not readable");
        };
        assert_eq!(status.kind, JobKind::Unknown);
        assert_eq!(status.state, JobState::Unknown);
        assert_eq!(status.step, JobStep::Unknown);
        assert_eq!(status.problem, Some(JobProblem::Unknown));
        assert_eq!((status.finished_at, status.bytes), (Some(3), 4));
    }

    #[test]
    fn an_id_is_one_spelling_of_a_version_7_uuid() {
        assert_eq!(job_id_time(ID), Some(0x019b_4d3c_7a00));
        for bad in [
            "",
            "019b4d3c7a007c3e9b1a0123456789ab",
            "019B4D3C-7A00-7C3E-9B1A-0123456789AB",
            "019b4d3c-7a00-4c3e-9b1a-0123456789ab",
            "019b4d3c-7a00-7c3e-1b1a-0123456789ab",
            "../b4d3c-7a00-7c3e-9b1a-0123456789ab",
            "019b4d3c-7a00-7c3e-9b1a-0123456789a\n",
            "é19b4d3c-7a00-7c3e-9b1a-0123456789a",
        ] {
            assert_eq!(job_id_time(bad), None, "{bad:?}");
            assert!(status(bad).is_err() && stop(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn only_a_checked_request_becomes_a_command_and_it_travels_on_stdin() {
        let command = start(&request()).unwrap();
        assert_eq!(command.script, format!("{HELPER} job start"));
        assert!(!command.display.contains("shop"));
        let sent: JobRequest = serde_json::from_slice(&command.stdin.unwrap()).unwrap();
        assert!(sent == request());

        let change = |edit: fn(&mut JobRequest)| {
            let mut request = request();
            edit(&mut request);
            start(&request).is_err()
        };
        assert!(change(|r| r.id = "1".into()));
        assert!(change(|r| r.limits.seconds = 59));
        assert!(change(|r| r.limits.seconds = 86_401));
        assert!(change(|r| r.limits.memory_mib = 0));
        assert!(change(|r| r.limits.file_mib = 1025));
        assert!(change(|r| {
            r.work = JobWork::MeasureDump {
                database: DatabaseIdentity {
                    name: "shop host=203.0.113.9".into(),
                    owner: "owner-1".into(),
                    kind: DatabaseKind::Postgresql,
                },
            };
        }));
        assert!(change(|r| {
            r.work = JobWork::MeasureDump {
                database: DatabaseIdentity {
                    name: "shop".into(),
                    owner: "'".into(),
                    kind: DatabaseKind::Postgresql,
                },
            };
        }));
    }

    #[test]
    fn a_php_job_names_a_known_version_and_has_room_to_finish() {
        let install = JobRequest {
            work: JobWork::InstallPhp {
                version: PhpVersion::V8_4,
            },
            limits: JobLimits::PACKAGES,
            ..request()
        };
        let sent = String::from_utf8(start(&install).unwrap().stdin.unwrap()).unwrap();
        assert!(
            sent.contains(r#""work":{"kind":"install_php","version":"8.4"}"#),
            "{sent}"
        );
        for bad in ["8.2", "8.4-fpm", "../8.4"] {
            assert!(serde_json::from_str::<JobRequest>(&sent.replace("8.4", bad)).is_err());
        }
        let smaller: [fn(&mut JobLimits); 3] = [
            |limits| limits.seconds -= 1,
            |limits| limits.memory_mib -= 1,
            |limits| limits.file_mib -= 1,
        ];
        for edit in smaller {
            let mut request = install.clone();
            edit(&mut request.limits);
            assert!(start(&request).is_err());
        }
        assert!(install.work.kind().changes_packages() && !request().work.kind().changes_packages());
    }

    #[test]
    fn a_change_of_version_names_one_site_and_a_plain_health_page() {
        let change = |edit: fn(&mut u64, &mut String, &mut String)| {
            let (mut site, mut owner, mut health_path) = (7, "owner-1".to_owned(), "/up".to_owned());
            edit(&mut site, &mut owner, &mut health_path);
            JobRequest {
                work: JobWork::ChangePhp {
                    site,
                    owner,
                    version: PhpVersion::V8_5,
                    settings: None,
                    extensions: None,
                    health_path,
                },
                limits: JobLimits::PACKAGES,
                ..request()
            }
        };
        let good = change(|_, _, _| {});
        let sent = String::from_utf8(start(&good).unwrap().stdin.unwrap()).unwrap();
        assert!(
            sent.contains(
                r#""work":{"kind":"change_php","site":7,"owner":"owner-1","version":"8.5","health_path":"/up"}"#
            ),
            "{sent}"
        );
        // It can install packages, so it needs the same room.
        let mut short = good.clone();
        short.limits.seconds -= 1;
        assert!(start(&short).is_err() && good.work.kind().changes_packages());
        for bad in [
            change(|site, _, _| *site = 0),
            change(|_, owner, _| *owner = "'".into()),
            change(|_, _, path| *path = "up".into()),
            change(|_, _, path| *path = "/../up".into()),
            change(|_, _, path| *path = "/up?a=1\n".into()),
        ] {
            assert!(start(&bad).is_err());
        }

        let with = |memory| {
            let mut request = good.clone();
            if let JobWork::ChangePhp { settings, .. } = &mut request.work {
                *settings = Some(PhpSettings {
                    memory: Some(memory),
                    ..PhpSettings::default()
                });
            }
            start(&request)
        };
        let sent = String::from_utf8(with(256).unwrap().stdin.unwrap()).unwrap();
        assert!(
            sent.contains(r#""version":"8.5","settings":{"memory":256},"health_path""#),
            "{sent}"
        );
        assert!(with(9000).is_err());

        let with = |choice: &str| {
            let mut request = good.clone();
            if let JobWork::ChangePhp { extensions, .. } = &mut request.work {
                *extensions = Some(serde_json::from_str(choice).unwrap());
            }
            start(&request).map(|command| String::from_utf8(command.stdin.unwrap()).unwrap())
        };
        let choice = r#"{"on":["soap","xdebug"],"minutes":60}"#;
        assert!(
            with(choice)
                .unwrap()
                .contains(&format!(r#""extensions":{choice},"health_path""#))
        );
        // The words of the list, because a person can do something about it.
        assert_eq!(
            with(r#"{"on":["memcached"]}"#).unwrap_err().to_string(),
            "the PHP extension memcached needs msgpack"
        );
        for bad in ["redis", "acme", "imagick; reboot"] {
            let sent = sent.replace(
                "\"settings\":{\"memory\":256}",
                &format!(r#""extensions":{{"on":["{bad}"]}}"#),
            );
            assert!(sent.contains(bad) && serde_json::from_str::<JobRequest>(&sent).is_err());
        }
    }

    /// A panel or a status file from before a field was added.
    #[test]
    fn an_older_status_and_a_newer_one_are_both_readable() {
        let old = format!(
            r#"{{"id":"{ID}","kind":"install_php","state":"succeeded","step":"installing","started_at":1,
            "updated_at":2,"finished_at":2,"bytes":0,"problem":null}}"#
        );
        let mut status: JobStatus = serde_json::from_str(&old).unwrap();
        assert_eq!((status.missing.len(), status.health, status.old_php), (0, None, None));
        // Nothing new is said about work that an older panel started.
        let said = serde_json::to_string(&status).unwrap();
        assert!(
            [
                "missing",
                "health",
                "old_php",
                "restored",
                "space",
                "in_the_way",
                "output",
                "database",
                "release",
                "unsteady"
            ]
            .iter()
            .all(|field| !said.contains(field))
        );

        status.old_php = Some(OldPhp {
            workers: 2,
            other: 1,
            ..OldPhp::default()
        });
        let said = serde_json::to_string(&status)
            .unwrap()
            .replace("\"web\":0", "\"moon\":0");
        let read: JobStatus = serde_json::from_str(&said).unwrap();
        assert_eq!(read.old_php.map(OldPhp::total), Some(3));
    }

    #[test]
    fn output_is_read_once_and_a_gap_does_not_repeat_anything() {
        let mut output = JobOutput::default();
        assert!(output.push("one") && output.push("two"));
        assert!(!output.push("one") && !output.push(" \u{1b}[0m"));
        let (lines, seen) = output.after(0);
        assert_eq!((lines.len(), seen), (2, 2));
        assert_eq!(output.after(seen), (Vec::new(), 2));
        output.push("three");
        assert_eq!(output.after(seen), (vec!["three".to_owned()], 3));

        // Nobody looked while more came than is kept.
        for number in 0..500 {
            output.push(&format!("line {number}"));
        }
        assert_eq!((output.lines.len(), output.before), (MAX_OUTPUT_LINES, 403));
        let (lines, seen) = output.after(3);
        assert_eq!((lines.len(), lines[0].as_str(), seen), (100, "line 400", 503));
        assert!(output.after(seen).0.is_empty());
        // An answer from before the last one brings nothing back.
        assert_eq!(output.after(900), (Vec::new(), 900));
    }

    #[test]
    fn a_line_has_no_colours_no_control_characters_and_an_end() {
        for (raw, plain) in [
            ("\u{1b}[1;31mE:\u{1b}[0m no\r\u{8}", "E: no"),
            ("\u{1b}]0;title\u{7}a\u{1b}]8;;https://example.com\u{1b}\\b", "ab"),
            ("\u{1b}[31", ""),
            ("\u{1b}", ""),
            ("a\tb\0", "a b"),
            ("caf\u{e9} \u{202e}txt", "caf? ?txt"),
        ] {
            assert_eq!(plain_line(raw), plain, "{raw:?}");
        }
        let long = plain_line(&"\"".repeat(100_000));
        assert!(long.len() == MAX_OUTPUT_LINE && long.ends_with("..."));
    }

    #[test]
    fn the_panel_does_not_trust_the_size_of_what_a_server_sent() {
        let sent = JobOutput {
            before: u32::MAX,
            lines: vec!["\u{1b}[2Jx".repeat(1000); 5000],
        };
        let (lines, seen) = sent.after(0);
        assert_eq!((lines.len(), seen), (MAX_OUTPUT_LINES, u32::MAX));
        assert!(
            lines
                .iter()
                .all(|line| line.len() <= MAX_OUTPUT_LINE && !line.contains('\u{1b}'))
        );
    }

    #[test]
    fn an_upload_cannot_add_settings_and_fits_the_agents_limit() {
        let backup = |edit: fn(&mut Upload)| {
            let mut upload = Upload {
                recipient: format!("age1{}", "q".repeat(58)),
                url: "https://s3.example.com/acme/shop.dump.age?uploadId=u&X-Amz-Expires=86400".into(),
                part_mib: 16,
                signatures: vec!["0a".repeat(32); MAX_PARTS],
            };
            edit(&mut upload);
            start(&JobRequest {
                work: JobWork::BackUp {
                    database: database(),
                    upload,
                },
                ..request()
            })
        };
        let largest = backup(|u| u.url += &"a".repeat(4000)).unwrap().stdin.unwrap();
        assert!(largest.len() < START_LIMIT, "{}", largest.len());

        let bad: [fn(&mut Upload); 12] = [
            |u| u.url += "\"\nurl = \"file:///etc/shadow",
            |u| u.url += "\\",
            |u| u.url += " ",
            |u| u.url = u.url.replace("https", "file"),
            |u| u.url = "https://s3.example.com/acme".into(),
            |u| u.signatures[1] = "\"".repeat(64),
            |u| u.signatures[1].truncate(63),
            |u| u.signatures.push("0a".repeat(32)),
            |u| u.signatures.clear(),
            |u| u.recipient = "AGE-SECRET-KEY-1".into(),
            |u| u.part_mib = 4,
            |u| u.part_mib = 129,
        ];
        for (at, edit) in bad.into_iter().enumerate() {
            assert!(backup(edit).is_err(), "{at}");
        }

        let upload = Upload {
            recipient: String::new(),
            url: "https://s3.example.com/a?uploadId=u".into(),
            part_mib: 16,
            signatures: vec!["aa".into(), "bb".into()],
        };
        assert_eq!(
            upload.part_url(2).as_deref(),
            Some("https://s3.example.com/a?uploadId=u&partNumber=2&X-Amz-Signature=bb")
        );
        assert_eq!((upload.part_url(0), upload.part_url(3)), (None, None));
    }

    #[test]
    fn a_restore_names_only_copies_of_its_own_database() {
        let start = |work: JobWork| {
            start(&JobRequest {
                work,
                limits: JobLimits::RESTORE,
                ..request()
            })
        };
        let restore = |keep_as: Option<&str>, url: &str| {
            start(JobWork::RestoreDatabase {
                database: database(),
                download: Download {
                    url: url.into(),
                    bytes: 1,
                    file_key: "0a".repeat(16),
                },
                keep_as: keep_as.map(Into::into),
            })
        };
        let (url, name) = ("https://s3.example.com/a?b", "shop_restored_20261223_040506");
        let command = restore(Some(name), url).unwrap();
        assert!(!command.display.contains("shop") && !command.script.contains("0a0a"));
        assert!(restore(None, url).is_ok());
        assert!(restore(Some("shop"), url).is_err() && restore(Some("blog"), url).is_err());
        assert!(restore(Some(name), "https://s3.example.com/a?b\"").is_err());

        let switch = |copy: &str, keep_as: &str| {
            start(JobWork::SwitchDatabase {
                database: database(),
                copy: copy.into(),
                keep_as: keep_as.into(),
            })
        };
        let before = "shop_before_20261223_040507";
        assert!(switch(name, before).is_ok() && switch(before, name).is_ok());
        assert!(switch(name, name).is_err() && switch("shop", before).is_err() && switch(name, "postgres").is_err());

        let remove = |copy: &str| {
            start(JobWork::RemoveCopy {
                database: database(),
                copy: copy.into(),
                job: None,
            })
        };
        assert!(remove(before).is_ok() && remove("shop").is_err() && remove("blog_before_20261223_040507").is_err());
        // An agent from before 0.17.0 refuses the field, so it is there only when it says something.
        let sent = |job: Option<&str>| {
            let work = JobWork::RemoveCopy {
                database: database(),
                copy: before.into(),
                job: job.map(Into::into),
            };
            start(work).map(|command| String::from_utf8(command.stdin.unwrap()).unwrap())
        };
        assert!(!sent(None).unwrap().contains("job\""));
        assert!(sent(Some(ID)).unwrap().contains(&format!(r#""job":"{ID}""#)));
        assert!(sent(Some("x'")).is_err());
    }

    #[test]
    fn a_database_in_mysql_or_mariadb_is_backed_up_and_tested_and_nothing_else() {
        let start = |kind: DatabaseKind, work: &dyn Fn(DatabaseIdentity) -> JobWork| {
            let database = DatabaseIdentity { kind, ..database() };
            start(&JobRequest {
                work: work(database),
                ..request()
            })
        };
        let dump = |database| JobWork::MeasureDump { database };
        let upload = |database| JobWork::BackUp {
            database,
            upload: Upload {
                recipient: format!("age1{}", "q".repeat(58)),
                url: "https://s3.example.com/a?uploadId=u".into(),
                part_mib: 16,
                signatures: vec!["0a".repeat(32)],
            },
        };
        let restore = |keep_as: Option<&str>| {
            let keep_as = keep_as.map(str::to_owned);
            move |database| JobWork::RestoreDatabase {
                database,
                download: Download {
                    url: "https://s3.example.com/a?b".into(),
                    bytes: 1,
                    file_key: "0a".repeat(16),
                },
                keep_as: keep_as.clone(),
            }
        };
        let (copy, before) = ("shop_restored_20261223_040506", "shop_before_20261223_040507");
        let switch = |database| JobWork::SwitchDatabase {
            database,
            copy: copy.into(),
            keep_as: before.into(),
        };
        let remove = |database| JobWork::RemoveCopy {
            database,
            copy: copy.into(),
            job: None,
        };
        for (kind, word) in [
            (DatabaseKind::Mysql, r#""kind":"mysql""#),
            (DatabaseKind::Mariadb, r#""kind":"mariadb""#),
        ] {
            let sent = start(kind, &dump).unwrap().stdin.unwrap();
            assert!(String::from_utf8(sent).unwrap().contains(word));
            assert!(start(kind, &upload).is_ok());
            assert!(start(kind, &restore(None)).is_ok());
            assert!(start(kind, &restore(Some(copy))).is_err());
            assert!(start(kind, &switch).is_err() && start(kind, &remove).is_err());
        }
        assert!(start(DatabaseKind::Postgresql, &switch).is_ok() && start(DatabaseKind::Postgresql, &remove).is_ok());
    }

    #[test]
    fn a_reason_names_the_program_of_the_database() {
        for problem in [
            JobProblem::DumpFailed,
            JobProblem::OlderPostgres,
            JobProblem::RestoreFailed,
        ] {
            for (kind, others) in [
                (DatabaseKind::Mysql, ["Postgre", "MariaDB"]),
                (DatabaseKind::Mariadb, ["Postgre", "MySQL"]),
            ] {
                let message = problem.message_for(kind);
                assert!(message.contains(kind.name()) && !others.iter().any(|other| message.contains(other)));
            }
            assert_eq!(problem.message_for(DatabaseKind::Postgresql), problem.message());
        }
        let same = JobProblem::UploadFailed;
        assert_eq!(same.message_for(DatabaseKind::Mysql), same.message());
    }

    #[test]
    fn a_reason_of_a_build_is_about_the_build() {
        let says = JobProblem::message_for_build;
        assert_eq!(
            says(JobProblem::DiskSpace),
            "The server has too little free disk space for a build. Free some, then deploy again."
        );
        assert!(says(JobProblem::DiskFiles).contains("inodes"));
        assert!(says(JobProblem::MissingExtensions).starts_with("The new release needs PHP extensions"));
        let same = JobProblem::NeedsNode;
        assert_eq!(says(same), same.message());
    }

    #[test]
    fn answers_survive_the_trip_and_other_output_is_refused() {
        let status = JobStatus {
            id: ID.into(),
            kind: JobKind::MeasureDump,
            state: JobState::Failed,
            step: JobStep::Dumping,
            started_at: 1,
            updated_at: 2,
            finished_at: Some(2),
            bytes: 3,
            postgres: Some(18),
            database: DatabaseKind::Mysql,
            release: Some("9.7.4".into()),
            unsteady: vec!["searches".into()],
            problem: Some(JobProblem::TimeLimit),
            missing: vec!["gmp".into()],
            health: Some(500),
            old_php: None,
            restored: Some(Restored {
                tables: 1,
                rows: 2,
                bytes: 3,
            }),
            space: Some(Space { needed: 2, free: 1 }),
            in_the_way: Some("/var/lib/mysql/shop.sql".into()),
            output: JobOutput {
                before: 1,
                lines: vec!["Setting up php8.5-cli (8.5.14-1) ...".into()],
            },
            build: Some(BuildReport {
                steps: vec![crate::build::StepTime {
                    step: JobStep::GettingCode,
                    ms: 900,
                }],
                peak_mib: 120,
                ..BuildReport::default()
            }),
            composer: Some(ComposerVersions {
                now: "2.11.4".into(),
                before: None,
                chosen: true,
            }),
        };
        for answer in [
            JobAnswer::Job(status),
            JobAnswer::Busy { running: ID.into() },
            JobAnswer::Unknown,
        ] {
            let text = serde_json::to_string(&answer).unwrap();
            assert_eq!(JobAnswer::parse(&format!("{text}\n")), Ok(answer));
        }
        assert_eq!(JobAnswer::parse("Error: Unknown operation"), Err(Unread::Garbled));
        assert_eq!(JobAnswer::parse(r#"{"answer":"queued"}"#), Err(Unread::Newer));
    }
}
