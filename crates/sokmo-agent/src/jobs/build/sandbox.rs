//! Where the code of other people runs during a build: a user of its own, folders on a list, no way to this
//! server, and limits. A step sees only what [`Step::args`] names, so what is not named here is not there.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read;
use std::net::IpAddr;

use anyhow::{Context, Result, ensure};
use sokmo_engine::php::PhpVersion;

use super::{SLICE, SYSTEMCTL, SYSTEMD_RUN};
use crate::host::Host;
use crate::registry::Record;

pub const USER: &str = "sokmo-build";
pub const UNIT: &str = "sokmo-build-step.service";
const NFT: &str = "/usr/sbin/nft";

/// Folders at the top that a build may see. Every other one, also of a disk that somebody added, is closed.
const TOP: [&str; 13] = [
    "bin",
    "bin.usr-is-merged",
    "dev",
    "etc",
    "home",
    "lib",
    "lib64",
    "proc",
    "root",
    "run",
    "sbin",
    "tmp",
    "usr",
];
/// The rest of them, which get an empty folder in their place or are the kernel's.
const ALSO: [&str; 4] = ["lib.usr-is-merged", "sbin.usr-is-merged", "sys", "var"];

/// What programs read in `/etc`. None of it holds a secret.
const SETTINGS: [&str; 15] = [
    "/etc/alternatives",
    "/etc/ca-certificates.conf",
    "/etc/gai.conf",
    "/etc/group",
    "/etc/host.conf",
    "/etc/hosts",
    "/etc/ld.so.cache",
    "/etc/ld.so.conf",
    "/etc/ld.so.conf.d",
    "/etc/localtime",
    "/etc/nsswitch.conf",
    "/etc/passwd",
    "/etc/resolv.conf",
    "/etc/ssl/certs",
    "/etc/ssl/openssl.cnf",
];

/// This server, private networks, and the addresses where clouds give out what a server may do.
const CLOSED_4: [&str; 11] = [
    "0.0.0.0/8",
    "10.0.0.0/8",
    "100.64.0.0/10",
    "127.0.0.0/8",
    "169.254.0.0/16",
    "172.16.0.0/12",
    "192.0.0.0/24",
    "192.168.0.0/16",
    "198.18.0.0/15",
    "224.0.0.0/4",
    "240.0.0.0/4",
];
const CLOSED_6: [&str; 4] = ["::/127", "fc00::/7", "fe80::/10", "ff00::/8"];

/// Who made the user of builds. First only an identity that is also the comment of the user, then its number
/// before that. It stands outside the marks of the sites' users, because an old site can have this name.
pub const MARK: &str = "/var/lib/sokmo/build-user";

/// Makes the user that every build runs as. One that somebody else made is never used and never removed.
/// The caller holds the lock of the configuration, so no site comes meanwhile.
pub fn make_user(host: &impl Host) -> Result<()> {
    // From before the name was reserved. A change of such a site is refused once somebody else has it.
    let taken = |record: &Record| record.user == USER || record.site.database_name() == USER;
    ensure!(!crate::registry::reservations(host, None)?.iter().any(taken), TAKEN);
    let mut found = entry(host)?;
    let identity = match host.config(MARK)? {
        // The agent was cut off before it knew the number.
        Some(mark) if mark.starts_with(USER) => mark,
        _ if found.is_empty() => {
            let mut random = [0; 8];
            File::open("/dev/urandom")?.read_exact(&mut random)?;
            let identity = format!("{USER}-{:016x}", u64::from_ne_bytes(random));
            host.save(MARK, identity.as_bytes())?;
            identity
        }
        _ => return user(host).map(drop),
    };
    if found.is_empty() {
        host.exec(
            "/usr/sbin/useradd",
            &[
                "--system",
                "--user-group",
                "--no-create-home",
                "--home-dir",
                "/nonexistent",
                "--shell",
                "/usr/sbin/nologin",
                "--comment",
                &identity,
                USER,
            ],
        )?;
        found = entry(host)?;
    }
    let uid = number(&found, &identity)?;
    host.save(MARK, format!("{uid}:{identity}").as_bytes())
}

/// Its number. It owns nothing outside a build.
pub fn user(host: &impl Host) -> Result<u32> {
    let mark = host.config(MARK)?.unwrap_or_default();
    let (known, identity) = mark.split_once(':').unwrap_or_default();
    let uid = number(&entry(host)?, identity)?;
    ensure!(uid.to_string() == known, FOREIGN);
    Ok(uid)
}

const TAKEN: &str =
    "A site on this server has the name sokmo-build for its user or its database, so nothing can be built here.";
const FOREIGN: &str =
    "This server has a user sokmo-build that Sokmo did not make. Rename or remove it, then build again.";

fn entry(host: &impl Host) -> Result<String> {
    host.run("/usr/bin/getent", &["passwd", USER], &[], &[0, 2])
}

/// The number of the user, when all the rest is as the agent made it.
fn number(entry: &str, identity: &str) -> Result<u32> {
    let fields: Vec<_> = entry.trim_end().split(':').collect();
    let uid = match fields[..] {
        [USER, _, uid, _, comment, "/nonexistent", "/usr/sbin/nologin"] if comment == identity => uid.parse()?,
        _ => 0,
    };
    ensure!(uid != 0 && !identity.is_empty(), FOREIGN);
    Ok(uid)
}

/// The servers for names that this server asks. On Ubuntu that is one address of its own.
fn resolvers(host: &impl Host) -> Result<BTreeSet<IpAddr>> {
    let text = host.exec("/usr/bin/cat", &["/etc/resolv.conf"])?;
    Ok(text
        .lines()
        .filter_map(|line| line.trim().strip_prefix("nameserver"))
        .filter_map(|rest| rest.trim().parse().ok())
        .collect())
}

/// Closes the way to this server for the user of builds. `IPAddressAllow=` knows only addresses, and every
/// program that listens on all of them answers on the one of the resolver too. So this lets through the
/// port for names and nothing else.
pub fn rules(uid: u32, resolvers: &BTreeSet<IpAddr>) -> String {
    let mut names = String::new();
    for address in resolvers {
        let family = if address.is_ipv4() { "ip" } else { "ip6" };
        for protocol in ["udp", "tcp"] {
            names.push_str(&format!(
                "        {family} daddr {address} {protocol} dport 53 accept\n"
            ));
        }
    }
    format!(
        "destroy table inet sokmo_builds
table inet sokmo_builds {{
    chain builds {{
{names}        oifname \"lo\" reject
        ip daddr {{ {} }} reject
        ip6 daddr {{ {} }} reject
    }}
    chain output {{
        type filter hook output priority -1; policy accept;
        meta skuid {uid} jump builds
    }}
}}
",
        CLOSED_4.join(", "),
        CLOSED_6.join(", "),
    )
}

/// What every step of one build has in common.
pub struct Sandbox {
    /// The unit of the job. A step never outlives it.
    pub job: String,
    pub memory_mib: u32,
    pub swap_mib: u32,
    pub file_mib: u32,
    resolvers: BTreeSet<IpAddr>,
    closed: Vec<String>,
}

impl Sandbox {
    /// Closes the network, and makes the group whose memory is counted. Without both, no step begins.
    pub fn open(host: &impl Host, uid: u32, job: String, memory: (u32, u32), file_mib: u32) -> Result<Self> {
        let resolvers = resolvers(host)?;
        host.run(NFT, &["-f", "-"], rules(uid, &resolvers).as_bytes(), &[0])
            .context("Could not close the network for the build")?;
        new_group(host)?;
        let closed = host
            .names("/")?
            .into_iter()
            .filter(|name| !TOP.contains(&name.as_str()) && !ALSO.contains(&name.as_str()))
            .filter(|name| !name.contains(|char: char| char.is_whitespace() || matches!(char, ':' | '\\' | '"' | '\'')))
            .collect();
        let (memory_mib, swap_mib) = memory;
        Ok(Self {
            job,
            memory_mib,
            swap_mib,
            file_mib,
            resolvers,
            closed,
        })
    }
}

/// Makes the group of all steps anew. Nothing of a step before runs on, and what the kernel counted for it is gone.
pub fn new_group(host: &impl Host) -> Result<()> {
    stop(host)?;
    // First, because a setting makes the group too, and `stop` leaves the group of a slice that never ran.
    host.exec(SYSTEMCTL, &["start", SLICE])?;
    // Among all sites together. Alone on the server, a build may use what nobody needs.
    host.exec(
        SYSTEMCTL,
        &["set-property", "--runtime", SLICE, "CPUWeight=20", "IOWeight=20"],
    )?;
    Ok(())
}

/// Ends everything that a build started, however it was started.
pub fn stop(host: &impl Host) -> Result<()> {
    // 5: it was never there.
    host.run(SYSTEMCTL, &["stop", SLICE], &[], &[0, 5])?;
    Ok(())
}

/// Ends the step that runs now, at once.
pub fn end_step(host: &impl Host) -> Result<()> {
    host.run(SYSTEMCTL, &["kill", "--signal=SIGKILL", UNIT], &[], &[0, 1, 5])?;
    Ok(())
}

/// One program of a build.
#[derive(Default)]
pub struct Step {
    /// Folders to write: outside and inside.
    pub write: Vec<(String, &'static str)>,
    /// Folders and files to read. A `-` in front lets one be missing, as in systemd.
    pub read: Vec<(String, String)>,
    pub environment: Vec<String>,
    /// Where it starts.
    pub folder: &'static str,
    pub command: Vec<String>,
}

impl Step {
    /// Lets the step use PHP as the site does, with the site's own extensions.
    pub fn php(&mut self, version: PhpVersion, extensions: Option<&str>) {
        for folder in ["cli", "mods-available"] {
            let folder = format!("/etc/php/{version}/{folder}");
            self.read.push((folder.clone(), folder));
        }
        if let Some(folder) = extensions {
            // Not there when PHP has all of them from its own files, or when they are held back.
            self.read.push((format!("-{folder}"), folder.to_owned()));
            self.environment.push(sokmo_engine::php::extensions::variable(folder));
        }
    }

    pub fn args(&self, sandbox: &Sandbox) -> Vec<String> {
        let mut args: Vec<String> = [
            "--quiet",
            "--pipe",
            "--wait",
            "--collect",
            "--service-type=exec",
            "--expand-environment=no",
            "--description=Step of a Sokmo build",
        ]
        .map(String::from)
        .to_vec();
        args.extend([
            format!("--unit={UNIT}"),
            format!("--slice={SLICE}"),
            format!("--uid={USER}"),
            format!("--gid={USER}"),
            format!("--working-directory={}", self.folder),
        ]);
        args.extend(self.environment.iter().map(|value| format!("--setenv={value}")));

        let mut properties = vec![
            // It ends before the job does, and never goes on without it.
            format!("BindsTo={}", sandbox.job),
            format!("After={}", sandbox.job),
            "TimeoutStopSec=5".into(),
            format!("MemoryMax={}M", sandbox.memory_mib),
            format!("MemorySwapMax={}M", sandbox.swap_mib),
            // A part of a build is no result.
            "OOMPolicy=kill".into(),
            // When the whole server runs out of memory, the build goes and no site.
            "OOMScoreAdjust=1000".into(),
            "TasksMax=256".into(),
            format!("LimitFSIZE={}M", sandbox.file_mib),
            "LimitCORE=0".into(),
            "Nice=10".into(),
            // Folders. Later lines open what an earlier one closed.
            "ProtectSystem=strict".into(),
            "ProtectHome=tmpfs".into(),
            "TemporaryFileSystem=/var:ro /run:ro /etc:ro".into(),
            "PrivateTmp=yes".into(),
            "PrivateDevices=yes".into(),
            "InaccessiblePaths=-/dev/shm".into(),
        ];
        properties.extend(sandbox.closed.iter().map(|name| format!("InaccessiblePaths=-/{name}")));
        properties.extend(SETTINGS.iter().map(|file| format!("BindReadOnlyPaths=-{file}")));
        properties.extend(
            self.read
                .iter()
                .map(|(outside, inside)| format!("BindReadOnlyPaths={outside}:{inside}")),
        );
        properties.extend(
            self.write
                .iter()
                .map(|(outside, inside)| format!("BindPaths={outside}:{inside}")),
        );
        // Rights. The same as those of a site, and no local sockets.
        properties.extend(
            [
                "NoNewPrivileges=yes",
                "CapabilityBoundingSet=",
                "AmbientCapabilities=",
                "UMask=0022",
                "ProtectProc=invisible",
                "ProtectKernelTunables=yes",
                "ProtectKernelModules=yes",
                "ProtectKernelLogs=yes",
                "ProtectControlGroups=yes",
                "ProtectClock=yes",
                "ProtectHostname=yes",
                "PrivateIPC=yes",
                "RestrictSUIDSGID=yes",
                "RestrictRealtime=yes",
                "RestrictNamespaces=yes",
                "LockPersonality=yes",
                "RestrictAddressFamilies=AF_INET AF_INET6 AF_NETLINK",
                "SystemCallArchitectures=native",
                "SystemCallFilter=@system-service",
                "SystemCallFilter=~@privileged @resources",
                // It takes a whole disk in a moment, faster than anybody looks. Programs then write zeros.
                "SystemCallFilter=~fallocate:EOPNOTSUPP",
                // A build must not take the port of a site that restarts. `SocketBindDeny=` does nothing on
                // Ubuntu 24.04. The third one can do both, and open a local socket, without a call that is seen.
                "SystemCallFilter=~bind listen io_uring_setup",
                "SystemCallErrorNumber=EPERM",
            ]
            .map(String::from),
        );
        properties.push(format!("IPAddressDeny={} {}", CLOSED_4.join(" "), CLOSED_6.join(" ")));
        if !sandbox.resolvers.is_empty() {
            let resolvers: Vec<_> = sandbox.resolvers.iter().map(IpAddr::to_string).collect();
            properties.push(format!("IPAddressAllow={}", resolvers.join(" ")));
        }
        args.extend(properties.into_iter().map(|property| format!("--property={property}")));
        args.push("--".into());
        args.extend(self.command.iter().cloned());
        args
    }

    /// Runs it, and gives its exit code.
    pub fn run(
        &self,
        host: &impl Host,
        sandbox: &Sandbox,
        input: &[u8],
        hear: crate::listen::Hear,
    ) -> Result<Option<i32>> {
        let args = self.args(sandbox);
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        host.work(SYSTEMD_RUN, &args, input, hear)
    }
}
