//! Why a job failed, and what to tell a person about it.

use serde::{Deserialize, Serialize};

use crate::database::DatabaseKind;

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
    /// See [`super::JobStatus::missing`]. Nothing was changed.
    MissingExtensions,
    /// See [`super::JobStatus::missing`]: the PHP version has no package for these extensions. Nothing was changed.
    ExtensionsUnavailable,
    /// See [`super::JobStatus::missing`]: in the trial, PHP started without these extensions. The live site was not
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
    /// Storage refused a part above the limit some services set for one upload.
    UploadPartLimit,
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
    /// See [`super::JobStatus::missing`]: the server does not have these PostgreSQL extensions.
    MissingDatabaseExtensions,
    /// See [`super::JobStatus::missing`]: only a superuser may add these PostgreSQL extensions, and the site's
    /// database does not have them.
    ExtensionsNotAllowed,
    /// See [`super::JobStatus::space`].
    DiskSpace,
    /// The disk has room, and cannot take so many more files.
    DiskFiles,
    /// The site's database program did not answer.
    DatabaseUnavailable,
    /// The server no longer has the database of this site.
    DatabaseMissing,
    /// The database has a different owner or the site's mark is missing or wrong.
    DatabaseNotOwned,
    /// The restore could not read the live database.
    DatabaseUnreadable,
    /// The backup has no usable database definition.
    BackupLocaleUnknown,
    /// PostgreSQL cannot create a database with the requested locale and encoding.
    DatabaseLocaleUnavailable,
    /// The database program could not prepare the temporary database or its login.
    DatabaseSetupFailed,
    /// `pg_restore`, `mysql` or `mariadb` ended with an error.
    RestoreFailed,
    /// The new database does not have what the backup lists.
    RestoreIncomplete,
    /// The databases could not change names. Nothing was changed.
    SwitchFailed,
    /// A switch into a missing name found a database there.
    DatabaseAppeared,
    /// This switch had no old database to keep.
    NoPreviousDatabase,
    /// The copy is not on the server, or not Sokmo's.
    CopyMissing,
    /// PostgreSQL did not remove the copy.
    RemoveFailed,
    /// A restored copy of this MySQL or MariaDB database is there already, or its name is taken. Nothing was changed.
    CopyExists,
    /// As text, a row of the backup is larger than `max_allowed_packet` of MySQL or MariaDB.
    RowTooLarge,
    /// A view or a foreign key in the backup uses another MySQL or MariaDB database.
    UsesOtherDatabase,
    /// A column in the backup takes its default from a sequence, which MariaDB writes with the old database.
    UsesSequence,
    /// An event of the backup was still on in the new MySQL or MariaDB database.
    EventsOn,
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
    /// `package.json` has a build script, and the panel sent nothing about a frontend.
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
    /// nodejs.org has no such version of Node.js.
    NodeVersion,
    /// The server could not get Node.js, or got another file than the published one.
    NodeSource,
    /// It got Node.js and could not keep it, as with a full disk.
    NodeNotSaved,
    /// Node.js does not start, because the server has no libatomic.
    NodeLibrary,
    /// npm could not install the package manager of the app.
    PackageManagerFailed,
    /// The lock file of the JavaScript packages does not fit `package.json`.
    FrontendLockMismatch,
    /// A source of JavaScript packages wants a sign-in.
    FrontendSignIn,
    /// The JavaScript packages could not be installed for another reason.
    FrontendPackagesFailed,
    /// The build script of the frontend ended with an error.
    FrontendFailed,
    /// Something that every release has is not in the result.
    ReleaseIncomplete,
    /// The server has too little free memory for the build. See [`super::JobStatus::build`].
    ServerMemory,
    /// The server has a Redis or Valkey that Sokmo did not install. Nothing was changed.
    ForeignRedis,
    /// See [`super::JobStatus::redis_jobs`]. Nothing was changed.
    RedisInUse,
    /// The Redis of the site holds more than the new limit, and it may not throw that away. The old limit stays.
    RedisTooFull,
    /// The site has no live release.
    NoLiveRelease,
    /// The live release, or a file in it, changed or went away while it was read.
    ReleaseChanged,
    /// The user of the site cannot read a part of the release. See [`super::JobStatus::in_the_way`].
    ReleaseUnreadable,
    /// The release has a link that leads out of it, or something else that a copy may not have. See
    /// [`super::JobStatus::in_the_way`].
    ReleaseUnsafe,
    /// It reached [`super::JobLimits::seconds`].
    TimeLimit,
    /// It reached [`super::JobLimits::memory_mib`].
    MemoryLimit,
    /// It ended without a result, as when the server restarts.
    Interrupted,
    /// The previous restore still needs its database program to clean up.
    RestoreCleanup,
    /// PostgreSQL has not confirmed the result of a previous switch.
    SwitchPending,
    /// A word from a newer agent.
    #[serde(other)]
    Unknown,
}

impl JobProblem {
    /// What to tell a person about a job with a database in this program.
    pub fn message_for(self, program: DatabaseKind) -> &'static str {
        match (self, program) {
            (Self::RestoreCleanup, DatabaseKind::Mysql) => {
                "Sokmo could not clean up the last restore. Check that MySQL is running, then try again."
            }
            (Self::RestoreCleanup, DatabaseKind::Mariadb) => {
                "Sokmo could not clean up the last restore. Check that MariaDB is running, then try again."
            }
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
            (Self::ForeignDatabase, DatabaseKind::Mysql) => {
                "MySQL already has a database with the name of this test. Sokmo did not change it. Run the test again."
            }
            (Self::ForeignDatabase, DatabaseKind::Mariadb) => {
                "MariaDB already has a database with the name of this test. Sokmo did not change it. Run the test again."
            }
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

    /// What to tell a person about the code of a build.
    fn message_for_code(self) -> &'static str {
        match self {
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
            _ => self.message(),
        }
    }

    /// What to tell a person about the packages of a build and the command after them.
    fn message_for_composer(self) -> &'static str {
        match self {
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
            _ => self.message(),
        }
    }

    /// What to tell a person about the frontend. See also [`crate::build::PackageManager::message`].
    fn message_for_frontend(self) -> &'static str {
        match self {
            Self::NeedsNode => {
                "This app builds its frontend with Node.js, and Sokmo could not read that from GitHub before the \
                 build. Deploy again."
            }
            Self::NodeVersion => "This version of Node.js does not exist. Choose another one for this site.",
            Self::NodeSource => "The server could not get Node.js from nodejs.org. Check its network, then try again.",
            Self::NodeNotSaved => "The server could not save Node.js. Check its disk, then try again.",
            Self::NodeLibrary => {
                "This version of Node.js needs a small package that the server does not have. Run \
                 \"apt install libatomic1\" on the server, then deploy again."
            }
            Self::PackageManagerFailed => {
                "The server could not install the package manager of the app. Check its version in package.json. The \
                 log says more."
            }
            Self::FrontendLockMismatch => {
                "The lock file does not fit package.json. Install the packages on your computer once more and push \
                 the lock file."
            }
            Self::FrontendSignIn => {
                "A JavaScript package needs a sign-in, which a server cannot give yet. Build with GitHub Actions \
                 instead."
            }
            Self::FrontendPackagesFailed => "The JavaScript packages could not be installed. The log says why.",
            Self::FrontendFailed => "The frontend could not be built. The log says why.",
            _ => self.message(),
        }
    }

    /// What to tell a person about the Redis of a site.
    pub fn message_for_redis(self) -> &'static str {
        match self {
            Self::ForeignRedis => "The server has a Redis that Sokmo did not install. Nothing was changed.",
            Self::RedisInUse => "Redis still holds jobs of this site. Let the workers finish them, then try again.",
            Self::RedisTooFull => "Redis holds more than this limit now. Choose a larger one.",
            Self::ServerTooSmall => "The server has too little memory for this limit. Nothing was changed.",
            Self::DiskSpace => "The server does not have enough free disk space for this limit.",
            Self::NotStarted => "Redis did not start. Its log on the server says why.",
            _ => self.message(),
        }
    }

    /// What to tell a person about the copy of a release for another server.
    pub fn message_for_release(self) -> &'static str {
        match self {
            Self::NoLiveRelease => "This site has no live release to copy. Deploy it first.",
            Self::ReleaseChanged => {
                "The live release changed while it was copied. Try again when no deploy of this site is running."
            }
            Self::ReleaseUnreadable => {
                "The user of this site cannot read a part of the live release. Give that part back to this user, then \
                 try again."
            }
            Self::ReleaseUnsafe => {
                "The release has a link or a file that can lead out of its folder, so it was not copied. Remove it, \
                 then deploy again."
            }
            Self::UploadFailed => "The server could not send the release to storage, also after several tries.",
            Self::DownloadRefused => "The storage service did not give the copy of the release. Send it again.",
            Self::DownloadFailed => "The server could not read the release from storage, also after several tries.",
            Self::TooLarge => {
                "The release is too large to copy. The limits are 1 GiB packed, 4 GiB unpacked and 500,000 files."
            }
            Self::BackupDamaged => "The copy of the release is damaged or cut off. Send it again.",
            Self::BackupKey => "The key does not open this copy of the release. Send it again.",
            Self::DiskSpace => {
                "The server does not have enough free disk space for the release. Free some, then try again."
            }
            _ => self.message(),
        }
    }

    /// What to tell a person about the way to storage or back.
    fn message_for_storage(self) -> &'static str {
        match self {
            Self::UploadRefused => "The storage service refused the upload. Test the storage connection.",
            Self::UploadPartLimit => {
                "Storage refused a part. This storage may allow only 1,000 parts per upload. Choose storage that \
                 allows 10,000 parts."
            }
            Self::UploadFailed => "The server could not send the backup to storage, also after several tries.",
            Self::DownloadRefused => {
                "The storage service did not give the backup. Check that the file is still in the bucket, and test \
                 the storage connection."
            }
            Self::DownloadFailed => "The server could not read the backup from storage, also after several tries.",
            _ => self.message(),
        }
    }

    fn message_for_packages(self) -> &'static str {
        match self {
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
            _ => self.message(),
        }
    }

    fn message_for_backup(self) -> &'static str {
        match self {
            Self::DatabaseUnavailable => "The database program did not answer. Check the server and try again.",
            Self::DatabaseMissing => {
                "The database of this site is not on the server any more. Put the backup back by hand."
            }
            Self::DatabaseNotOwned => {
                "The database owner or the mark on the login does not match this site. Check both on the server."
            }
            Self::DatabaseUnreadable => {
                "Sokmo could not read the database of this site. Check the database log on the server, then try again."
            }
            Self::BackupLocaleUnknown => {
                "Sokmo could not read the encoding and locale of the backup. Restore it by hand."
            }
            Self::DatabaseLocaleUnavailable => {
                "PostgreSQL could not use the encoding and locale of the backup. Check the locales on the server."
            }
            Self::DatabaseSetupFailed => {
                "The database program could not prepare a temporary database. Check its log on the server, then try again."
            }
            Self::RestoreCleanup => {
                "Sokmo could not clean up the last restore. Check that PostgreSQL is running, then try again."
            }
            Self::SwitchPending => {
                "PostgreSQL has not confirmed which database is live. Check that PostgreSQL is running, then try again."
            }
            Self::DumpFailed => "pg_dump stopped with an error. Check that PostgreSQL is running.",
            Self::TableLocked => "A table stayed locked by another session, such as a migration.",
            Self::TableChanged => {
                "A table was changed while the backup ran, such as by a migration. Try again when that is done."
            }
            Self::UploadRefused
            | Self::UploadPartLimit
            | Self::UploadFailed
            | Self::DownloadRefused
            | Self::DownloadFailed => self.message_for_storage(),
            Self::TooLarge => "The database grew too much during the backup. Try again.",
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
            Self::DatabaseAppeared => {
                "A database now has the site's name. Check which database the site uses before switching."
            }
            Self::NoPreviousDatabase => {
                "There was no previous database to keep. To use another backup, restore it first."
            }
            Self::CopyMissing => "This copy of the database is no longer on the server.",
            Self::RemoveFailed => "PostgreSQL could not remove the copy. Try again.",
            _ => self.message(),
        }
    }

    /// What to tell a person about a restore of MySQL or MariaDB that stays beside the live database.
    fn message_for_copy(self) -> &'static str {
        match self {
            Self::CopyExists => "The server already has a restored copy of this database. Remove it, then try again.",
            Self::RowTooLarge => {
                "A row of the backup is larger than the database program accepts. Raise max_allowed_packet on the \
                 server, then try again."
            }
            Self::UsesOtherDatabase => {
                "A view or a foreign key in the backup uses another database, and a restore reaches only its own. \
                 Restore this backup by hand."
            }
            Self::UsesSequence => {
                "A column in the backup takes its default from a sequence, and Sokmo cannot restore that. Restore the \
                 backup by hand without this default, then add it again."
            }
            Self::EventsOn => {
                "An event of the backup could not be turned off, so the new database was removed. Restore this backup \
                 by hand."
            }
            _ => self.message(),
        }
    }

    /// What to tell a person. Where a program of databases has a name in it, that is PostgreSQL.
    pub fn message(self) -> &'static str {
        match self {
            Self::NotStarted => "The server could not start the job.",
            Self::WrongKey
            | Self::PackageSource
            | Self::PackagesBusy
            | Self::PackagesFailed
            | Self::OtherDatabaseProgram
            | Self::OtherDatabaseVersion
            | Self::ForeignDatabase
            | Self::NoPackagesForProcessor
            | Self::ServerTooSmall
            | Self::PostgresRefused
            | Self::PhpInUse
            | Self::PhpInTerminal
            | Self::OtherPackages
            | Self::SiteBusy
            | Self::SiteChanged
            | Self::SiteUnhealthy
            | Self::NeedsNewerPhp
            | Self::MissingExtensions
            | Self::ExtensionsUnavailable
            | Self::ExtensionsNotLoaded
            | Self::CheckFailed
            | Self::TrialNotStarted
            | Self::TrialFailed
            | Self::PhpUndone
            | Self::PhpNotRestored => self.message_for_packages(),
            Self::RestoreCleanup
            | Self::SwitchPending
            | Self::DumpFailed
            | Self::TableLocked
            | Self::TableChanged
            | Self::UploadRefused
            | Self::UploadPartLimit
            | Self::UploadFailed
            | Self::DownloadRefused
            | Self::DownloadFailed
            | Self::TooLarge
            | Self::BackupDamaged
            | Self::BackupKey
            | Self::OlderPostgres
            | Self::MissingDatabaseExtensions
            | Self::ExtensionsNotAllowed
            | Self::DiskSpace
            | Self::DiskFiles
            | Self::DatabaseUnavailable
            | Self::DatabaseMissing
            | Self::DatabaseNotOwned
            | Self::DatabaseUnreadable
            | Self::BackupLocaleUnknown
            | Self::DatabaseLocaleUnavailable
            | Self::DatabaseSetupFailed
            | Self::RestoreFailed
            | Self::RestoreIncomplete
            | Self::SwitchFailed
            | Self::DatabaseAppeared
            | Self::NoPreviousDatabase
            | Self::CopyMissing
            | Self::RemoveFailed => self.message_for_backup(),
            Self::CopyExists | Self::RowTooLarge | Self::UsesOtherDatabase | Self::UsesSequence | Self::EventsOn => {
                self.message_for_copy()
            }
            Self::CodeRefused
            | Self::CodeFailed
            | Self::CodeTooLarge
            | Self::CodeUnsafe
            | Self::CodeUsesLfs
            | Self::CodeUsesSubmodules
            | Self::NotLaravel => self.message_for_code(),
            Self::ComposerSource
            | Self::ComposerNotSaved
            | Self::LockMismatch
            | Self::PackagesNeedOtherPhp
            | Self::PackageSignIn
            | Self::PackagesUnreachable
            | Self::ComposerFailed
            | Self::BuildCommandFailed => self.message_for_composer(),
            Self::NeedsNode
            | Self::NodeVersion
            | Self::NodeSource
            | Self::NodeNotSaved
            | Self::NodeLibrary
            | Self::PackageManagerFailed
            | Self::FrontendLockMismatch
            | Self::FrontendSignIn
            | Self::FrontendPackagesFailed
            | Self::FrontendFailed => self.message_for_frontend(),
            Self::ReleaseIncomplete => "The build ended, but a part of the release is missing. The log says which.",
            Self::ServerMemory => "The server has too little free memory for this build.",
            Self::ForeignRedis | Self::RedisInUse | Self::RedisTooFull => self.message_for_redis(),
            Self::NoLiveRelease | Self::ReleaseChanged | Self::ReleaseUnreadable | Self::ReleaseUnsafe => {
                self.message_for_release()
            }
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
