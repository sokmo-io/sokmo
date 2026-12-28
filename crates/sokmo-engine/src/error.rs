//! The errors the engine returns.

use std::path::PathBuf;
use std::time::Duration;

use crate::arrival::NetworkError;
use crate::protection::ProtectionError;
use crate::target::Runtime;
use crate::web_server::WebServer;

/// A value that cannot be used in a command on a server.
///
/// Every value that ends up in a remote command is checked before any plan is built, so a domain,
/// a sha or a path can never change what a command does. Values that hold secrets, such as the
/// artifact URL, are not repeated in the message.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ValidationError {
    /// Site identity is invalid or reserved by the panel.
    #[error("Invalid site identity or reserved panel name")]
    Registration,
    /// A job's ID, limits or database is not valid.
    #[error("Invalid job")]
    Job,
    /// An SSH public key is not one line of `type base64 [comment]` with a supported type.
    #[error("not a supported SSH public key: use one line such as ssh-ed25519 AAAA... name@laptop")]
    SshKey,
    /// More SSH keys than one site accepts.
    #[error("a site accepts at most {0} SSH keys")]
    TooManySshKeys(usize),
    /// Provisioning must never run through the agent.
    #[error("The Sokmo agent cannot provision a host")]
    AgentProvision,
    /// The domain is not a lowercase DNS name with at least one dot.
    #[error("{0:?} is not a valid domain: use lowercase letters, digits, dots and hyphens, such as example.com")]
    Domain(String),
    /// The server host is not an IP address or a host name.
    #[error("{0:?} is not a valid server address: use an IP address or a host name")]
    Host(String),
    /// The SSH user is not a valid Unix user name.
    #[error("{0:?} is not a valid SSH user name")]
    User(String),
    /// The SSH key path is empty, relative, or looks like an option.
    #[error("the SSH key path must be an absolute path")]
    KeyPath,
    /// A PHP site without a version, or a version for another kind of site.
    #[error("a PHP site needs a PHP version, and no other site has one")]
    PhpVersion,
    /// A PHP value outside its range, or for another kind of site.
    #[error("a PHP value is outside its range")]
    PhpSettings,
    /// A name that is not in the list, or one that nobody can add.
    #[error("this PHP extension cannot be added to a site")]
    PhpExtension,
    /// The first one needs the second.
    #[error("the PHP extension {0} needs {1}")]
    PhpExtensionNeeds(&'static str, &'static str),
    /// A time that is too short or too long, or for extensions that do not end by themselves.
    #[error("Xdebug and PCOV can be on for 5 minutes to 24 hours, and other PHP extensions have no such time")]
    PhpExtensionTime,
    /// The binary name has characters a file name should not have.
    #[error("{0:?} is not a valid binary name: use letters, digits, dots, hyphens and underscores")]
    BinaryName(String),
    /// The site account name is invalid or reserved.
    #[error("{0:?} is not a site user")]
    SiteUser(String),
    /// The base directory is not a clean absolute path.
    #[error("{0:?} is not a valid base directory: use an absolute path such as /home/site_12/example-com")]
    BaseDir(String),
    /// The last part of the base directory is not a site slug.
    #[error(
        "{0:?} must end in the site's slug, such as /home/site_12/app-example-com: lowercase letters, digits and hyphens"
    )]
    Slug(String),
    /// The port is outside the range an app may listen on.
    #[error("port {0} is not allowed: use a port from 1024 to 65535")]
    Port(u16),
    /// An infrastructure service owns this port.
    #[error("Port {0} is reserved by the server")]
    ReservedPort(u16),
    /// The SSH port is zero.
    #[error("SSH port 0 is not valid")]
    SshPort,
    /// The health path is not a plain absolute URL path.
    #[error("{0:?} is not a valid health check path: use a path such as /up")]
    HealthPath(String),
    /// The release sha is not a lowercase hex commit sha.
    #[error("{0:?} is not a valid commit sha: use 7 to 64 lowercase hex characters")]
    Sha(String),
    /// The artifact digest is not 64 lowercase hex characters.
    #[error("{0:?} is not a SHA-256 digest: use 64 lowercase hex characters")]
    ArtifactSha256(String),
    /// The artifact URL is not an https URL.
    #[error("the artifact URL is not valid: {0}")]
    ArtifactUrl(&'static str),
    /// An environment variable name for a provision script is not valid.
    #[error("{0:?} is not a valid variable name: use uppercase letters, digits and underscores")]
    EnvName(String),
    /// An environment variable value holds a NUL byte, which no command can carry.
    #[error("the value of {0} holds a NUL byte")]
    EnvValue(String),
    /// The same host name appears twice among a site's domain, aliases and `www` redirect.
    #[error("{0} is listed twice: a site's domain, aliases and www redirect must all differ")]
    DuplicateDomain(String),
    /// A site has more aliases than allowed.
    #[error("a site may have at most 20 other domains")]
    TooManyAliases,
    /// The worker count is outside 1 to 8.
    #[error("{0} workers is not allowed: run 1 to 8")]
    Workers(u8),
    /// Horizon is a package for Laravel on PHP.
    #[error("only a PHP site can run Horizon")]
    Horizon,
    /// A queue name is not valid, or is listed twice.
    #[error("{0:?} is not a valid queue name, or is listed twice: use letters, digits, dots, hyphens and underscores")]
    Queue(String),
    /// The workers list more queues than allowed.
    #[error("the workers may list at most 10 queues")]
    TooManyQueues,
    /// A proxy that nobody should believe.
    #[error(transparent)]
    Proxy(#[from] NetworkError),
    /// A limit, a page or a path of the protection that cannot be used.
    #[error(transparent)]
    Protection(#[from] ProtectionError),
    /// The number of releases to keep is too small to roll back.
    #[error("keep at least 2 releases, so a rollback always has a release to go back to")]
    KeepReleases,
}

/// A plan that cannot be built.
#[derive(Debug, thiserror::Error)]
pub enum PlanError {
    /// One of the inputs is not valid.
    #[error(transparent)]
    Invalid(#[from] ValidationError),
    /// Only the agent sets up and deploys this kind of site.
    #[error("{0} sites need the Sokmo agent on their server")]
    NeedsAgent(Runtime),
    /// Only the agent sets up sites for this web server.
    #[error("Sites on {} need the Sokmo agent on their server", .0.name())]
    WebServerNeedsAgent(WebServer),
    /// The provision scripts could not be loaded.
    #[error(transparent)]
    Scripts(#[from] ScriptsError),
}

/// The provision scripts could not be loaded.
#[derive(Debug, thiserror::Error)]
pub enum ScriptsError {
    /// The scripts directory could not be read.
    #[error("could not read the provision scripts in {path}: {source}")]
    Read {
        /// The directory or file that could not be read.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// No script starts with this step's number.
    #[error("no provision script starts with {prefix} in {dir}")]
    Missing {
        /// The directory that was searched.
        dir: PathBuf,
        /// The missing prefix, such as `03-`.
        prefix: String,
    },
    /// Two scripts start with the same step number.
    #[error("two provision scripts start with {prefix} in {dir}")]
    Duplicate {
        /// The directory that was searched.
        dir: PathBuf,
        /// The repeated prefix, such as `03-`.
        prefix: String,
    },
    /// The wrong number of scripts was given.
    #[error("provisioning needs exactly 8 scripts, one for each step; got {0}")]
    Count(usize),
    /// A script name is not a plain `NN-name.sh` file name.
    #[error("{0:?} is not a valid provision script name: use NN-name.sh")]
    Name(String),
    /// A script is empty or holds a NUL byte.
    #[error("the provision script {0} is empty or holds a NUL byte")]
    Content(String),
}

/// A command could not be run, or did not finish.
#[derive(Debug, thiserror::Error)]
pub enum RunnerError {
    /// The command was held back before it went to the server, and this says why.
    #[error("{0}")]
    Refused(String),
    /// The local process (such as `ssh`) could not be started.
    #[error("could not start {program}: {source}")]
    Spawn {
        /// The program that failed to start.
        program: String,
        /// The underlying error.
        source: std::io::Error,
    },
    /// Waiting for the process failed.
    #[error("lost track of the command: {0}")]
    Wait(#[source] std::io::Error),
    /// The command ran longer than its timeout and was stopped.
    #[error("the command did not finish within {} seconds and was stopped", .0.as_secs())]
    Timeout(Duration),
    /// The task that watched the command stopped before it reported an exit status.
    #[error("the command stopped without an exit status")]
    Lost,
    /// The server target is not valid.
    #[error(transparent)]
    Invalid(#[from] ValidationError),
    /// The server's SSH host key is not the one Sokmo pinned for it, so nothing was run.
    #[error(
        "SECURITY: the SSH host key of {host} does not match the key Sokmo trusted for it, so Sokmo did not connect. \
         The server may have been rebuilt, or someone may be intercepting the connection. Check the server's \
         fingerprint (ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub on its console), then re-trust its host key \
         on the server page."
    )]
    HostKeyMismatch {
        /// The server's address.
        host: String,
    },
}

/// A health check request could not be made.
#[derive(Debug, thiserror::Error)]
pub enum HealthError {
    /// The request failed before a response arrived.
    #[error("{0}")]
    Request(String),
    /// No response arrived in time.
    #[error("no response within {} seconds", .0.as_secs())]
    Timeout(Duration),
}
