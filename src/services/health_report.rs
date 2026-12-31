//! The health scripts in `ops/provision/health` and a strict reader for what they print.
//!
//! The contract is in `ops/README.md` ("Health scripts"): stdout is only `key=value` lines, the
//! first is `schema=1`, every documented key is printed, and keys this version does not know are
//! ignored. Anything else (a line without `=`, a key with other characters, a repeated key, a
//! number that does not parse or a percent above 100) rejects the whole report, so a confused or
//! hostile server cannot slip a wrong value into the panel.

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::Path;
use std::time::Duration;

use sokmo_engine::{OutputStream, RemoteCommand, Runner};

use crate::services::public_http::is_own_public;
use crate::support::connection_problem::ConnectionProblem;

/// The only schema this reader understands.
pub const SCHEMA: &str = "1";

/// The most lines a report may have. The scripts print under 30.
const MAX_LINES: usize = 200;

/// The most addresses of one family that count. The script prints no more.
const MAX_ADDRESSES: usize = 8;

/// The three scripts, as `(key, file name, timeout)`. `reboot-required.sh` may wait up to 60
/// seconds each for `apt-check` and `needrestart`.
pub const SCRIPTS: [(&str, &str, Duration); 3] = [
    ("health.disk", "disk.sh", Duration::from_secs(30)),
    ("health.memory", "memory.sh", Duration::from_secs(30)),
    ("health.reboot_required", "reboot-required.sh", Duration::from_secs(150)),
];

/// Why a report was not used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReportError {
    #[error("{0}")]
    Connection(String),
    #[error("no exit status: {0}")]
    NoExit(String),
    #[error("{exit}: {reason}")]
    Failed { exit: String, reason: String },
    #[error("printed nothing")]
    Empty,
    #[error("printed more than {MAX_LINES} lines")]
    TooLong,
    #[error("the first line is not schema=1")]
    Schema,
    #[error("line {0} is not key=value")]
    Malformed(usize),
    #[error("the key {0} appears twice")]
    Repeated(String),
    #[error("the key {0} is missing")]
    Missing(&'static str),
    #[error("the value of {0} is not valid")]
    Invalid(&'static str),
}

/// The checked lines of one report.
#[derive(Debug)]
pub struct Report {
    values: HashMap<String, String>,
}

impl Report {
    /// Reads a report from the script's standard output.
    pub fn parse(stdout: &str) -> Result<Self, ReportError> {
        let text = stdout.strip_suffix('\n').unwrap_or(stdout);
        if text.is_empty() {
            return Err(ReportError::Empty);
        }

        let mut values = HashMap::new();
        for (index, line) in text.split('\n').enumerate() {
            if index >= MAX_LINES {
                return Err(ReportError::TooLong);
            }
            let Some((key, value)) = line.split_once('=') else {
                return Err(ReportError::Malformed(index + 1));
            };
            if key.is_empty()
                || !key
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            {
                return Err(ReportError::Malformed(index + 1));
            }
            if index == 0 && (key, value) != ("schema", SCHEMA) {
                return Err(ReportError::Schema);
            }
            if values.insert(key.to_owned(), value.to_owned()).is_some() {
                return Err(ReportError::Repeated(key.to_owned()));
            }
        }

        Ok(Self { values })
    }

    fn raw(&self, key: &'static str) -> Result<&str, ReportError> {
        self.values
            .get(key)
            .map(String::as_str)
            .ok_or(ReportError::Missing(key))
    }

    /// Free text, such as a mount point. Control characters are refused.
    pub fn text(&self, key: &'static str) -> Result<String, ReportError> {
        let value = self.raw(key)?;
        if value.chars().any(char::is_control) || value.len() > 1000 {
            return Err(ReportError::Invalid(key));
        }

        Ok(value.to_owned())
    }

    /// A whole number of bytes or seconds: digits only, no sign.
    pub fn count(&self, key: &'static str) -> Result<i64, ReportError> {
        let value = self.raw(key)?;
        if value.is_empty() || value.len() > 19 || !value.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ReportError::Invalid(key));
        }

        value.parse().map_err(|_| ReportError::Invalid(key))
    }

    /// A whole percent, 0 to 100.
    pub fn percent(&self, key: &'static str) -> Result<i16, ReportError> {
        let value = self.count(key)?;
        if value > 100 {
            return Err(ReportError::Invalid(key));
        }

        Ok(value as i16)
    }

    /// `0` or `1`.
    pub fn flag(&self, key: &'static str) -> Result<bool, ReportError> {
        match self.raw(key)? {
            "0" => Ok(false),
            "1" => Ok(true),
            _ => Err(ReportError::Invalid(key)),
        }
    }

    /// A count that is `-1` when the server could not tell.
    pub fn maybe_count(&self, key: &'static str) -> Result<Option<i32>, ReportError> {
        if self.raw(key)? == "-1" {
            return Ok(None);
        }

        i32::try_from(self.count(key)?)
            .map(Some)
            .map_err(|_| ReportError::Invalid(key))
    }

    /// A load average as the kernel prints it, such as `0.52`.
    pub fn load(&self, key: &'static str) -> Result<f64, ReportError> {
        let value = self.raw(key)?;
        let (whole, fraction) = value.split_once('.').unwrap_or((value, "0"));
        let digits = |part: &str| !part.is_empty() && part.len() <= 6 && part.bytes().all(|b| b.is_ascii_digit());
        if !digits(whole) || !digits(fraction) {
            return Err(ReportError::Invalid(key));
        }

        value.parse().map_err(|_| ReportError::Invalid(key))
    }
}

/// One file system from `disk.sh`.
#[derive(Debug, Clone, PartialEq)]
pub struct FileSystem {
    pub total_bytes: i64,
    pub used_bytes: i64,
    pub free_bytes: i64,
    pub used_percent: i16,
    pub inodes_used_percent: i16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Disk {
    pub root: FileSystem,
    pub home: FileSystem,
    pub home_same_fs: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Memory {
    pub mem_total_bytes: i64,
    pub mem_used_bytes: i64,
    pub mem_available_bytes: i64,
    pub mem_used_percent: i16,
    pub swap_total_bytes: i64,
    pub swap_used_bytes: i64,
    pub swap_used_percent: i16,
    pub load_1m: f64,
    pub load_5m: f64,
    pub load_15m: f64,
    pub cpus: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reboot {
    pub reboot_required: bool,
    pub reboot_required_packages: String,
    pub kernel_running: String,
    pub updates_pending: Option<i32>,
    pub security_updates_pending: Option<i32>,
    pub services_need_restart: Option<i32>,
    pub uptime_seconds: i64,
    /// Missing from agents that do not say it yet.
    pub os_version: Option<String>,
    /// Also missing where the provider does not tell it to the server.
    pub region: Option<String>,
    /// The public addresses the server has, the best one first. `None` when it did not say.
    pub public_ipv4: Option<Vec<IpAddr>>,
    pub public_ipv6: Option<Vec<IpAddr>>,
}

/// The keys of one file system: total, used, free, used percent, inodes used percent.
const ROOT_KEYS: [&str; 5] = [
    "root_total_bytes",
    "root_used_bytes",
    "root_free_bytes",
    "root_used_percent",
    "root_inodes_used_percent",
];
const HOME_KEYS: [&str; 5] = [
    "home_total_bytes",
    "home_used_bytes",
    "home_free_bytes",
    "home_used_percent",
    "home_inodes_used_percent",
];

impl FileSystem {
    fn read(report: &Report, [total, used, free, percent, inodes]: [&'static str; 5]) -> Result<Self, ReportError> {
        Ok(Self {
            total_bytes: report.count(total)?,
            used_bytes: report.count(used)?,
            free_bytes: report.count(free)?,
            used_percent: report.percent(percent)?,
            inodes_used_percent: report.percent(inodes)?,
        })
    }
}

impl Disk {
    pub fn parse(stdout: &str) -> Result<Self, ReportError> {
        let report = Report::parse(stdout)?;

        Ok(Self {
            root: FileSystem::read(&report, ROOT_KEYS)?,
            home: FileSystem::read(&report, HOME_KEYS)?,
            home_same_fs: report.flag("home_same_fs")?,
        })
    }
}

impl Memory {
    pub fn parse(stdout: &str) -> Result<Self, ReportError> {
        let report = Report::parse(stdout)?;
        let cpus = report.count("cpus")?;
        if !(1..=4096).contains(&cpus) {
            return Err(ReportError::Invalid("cpus"));
        }

        Ok(Self {
            mem_total_bytes: report.count("mem_total_bytes")?,
            mem_used_bytes: report.count("mem_used_bytes")?,
            mem_available_bytes: report.count("mem_available_bytes")?,
            mem_used_percent: report.percent("mem_used_percent")?,
            swap_total_bytes: report.count("swap_total_bytes")?,
            swap_used_bytes: report.count("swap_used_bytes")?,
            swap_used_percent: report.percent("swap_used_percent")?,
            load_1m: report.load("load_1m")?,
            load_5m: report.load("load_5m")?,
            load_15m: report.load("load_15m")?,
            cpus: cpus as i32,
        })
    }
}

/// `26.04` of `26.04` or `Ubuntu 26.04.1 LTS`.
pub fn ubuntu_release(text: &str) -> Option<String> {
    text.split_whitespace().find_map(|word| {
        let mut parts = word.split('.');
        let (year, month) = (parts.next()?, parts.next()?);
        let two = |part: &str| part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit());
        (two(year) && two(month)).then(|| format!("{year}.{month}"))
    })
}

/// A provider's code of a place. `nova` is what a cloud says that never named its zones.
fn region(code: &str) -> Option<String> {
    let plain = code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    (plain && (2..=40).contains(&code.len()) && code != "nova").then(|| code.to_ascii_lowercase())
}

/// The usable addresses of a comma-separated list. A list with only others says nothing.
fn addresses(list: &str, family: fn(&IpAddr) -> bool) -> Option<Vec<IpAddr>> {
    if list.is_empty() {
        return Some(Vec::new());
    }
    let usable: Vec<IpAddr> = list
        .split(',')
        .take(MAX_ADDRESSES)
        .filter_map(|address| address.parse().ok())
        .filter(|address| family(address) && is_own_public(*address))
        .collect();
    (!usable.is_empty()).then_some(usable)
}

impl Reboot {
    pub fn parse(stdout: &str) -> Result<Self, ReportError> {
        let report = Report::parse(stdout)?;

        Ok(Self {
            reboot_required: report.flag("reboot_required")?,
            reboot_required_packages: report.text("reboot_required_packages")?,
            kernel_running: report.text("kernel_running")?.chars().take(100).collect(),
            updates_pending: report.maybe_count("updates_pending")?,
            security_updates_pending: report.maybe_count("security_updates_pending")?,
            services_need_restart: report.maybe_count("services_need_restart")?,
            uptime_seconds: report.count("uptime_seconds")?,
            os_version: report
                .values
                .get("os_version")
                .and_then(|version| ubuntu_release(version)),
            region: report.values.get("region").and_then(|code| region(code)),
            public_ipv4: report
                .values
                .get("public_ipv4")
                .and_then(|list| addresses(list, IpAddr::is_ipv4)),
            public_ipv6: report
                .values
                .get("public_ipv6")
                .and_then(|list| addresses(list, IpAddr::is_ipv6)),
        })
    }
}

/// Reads one health script from `dir` (`ops/provision/health`).
pub async fn read_script(dir: &Path, file: &str) -> laravel::Result<String> {
    Ok(tokio::fs::read_to_string(dir.join(file)).await?)
}

/// The command that runs `script` with `bash -s`, the script on standard input, as the README
/// shows.
pub fn command(key: &str, file: &str, script: String, timeout: Duration) -> RemoteCommand {
    RemoteCommand {
        key: key.to_owned(),
        script: "exec bash -s\n".to_owned(),
        display: format!("bash -s < ops/provision/health/{file}"),
        stdin: Some(script.into_bytes()),
        timeout,
    }
}

/// Runs a health script and returns its standard output, or why it failed: the exit status and
/// the last error, keeping a sign-in failure when SSH just adds a disconnect.
pub async fn run(runner: &dyn Runner, command: &RemoteCommand) -> Result<String, ReportError> {
    let failed = |error: sokmo_engine::RunnerError| match error {
        sokmo_engine::RunnerError::HostKeyMismatch { .. } => ReportError::Connection(error.to_string()),
        _ => ReportError::NoExit(error.to_string()),
    };
    let mut running = runner.run(command).await.map_err(failed)?;

    let mut stdout = String::new();
    let mut lines = 0usize;
    let mut last_error = String::new();
    let mut sign_in_error = None;
    while let Some(line) = running.next_line().await {
        match line.stream {
            OutputStream::Stdout => {
                lines += 1;
                // Keep reading so the command can finish, but stop storing a flood.
                if lines <= MAX_LINES + 1 {
                    stdout.push_str(&line.text);
                    stdout.push('\n');
                }
            }
            OutputStream::Stderr if !line.text.trim().is_empty() => {
                let text = line.text.trim_start();
                if !text.starts_with("Disconnected from ") && !text.starts_with("Connection closed ") {
                    sign_in_error = None;
                } else if ConnectionProblem::of(&last_error) == ConnectionProblem::KeyRefused {
                    sign_in_error = Some(last_error);
                }
                last_error = line.text;
            }
            OutputStream::Stderr => {}
        }
    }
    let exit = running.wait().await.map_err(failed)?;

    if !exit.success() {
        if exit.code == Some(255)
            && let Some(error) = sign_in_error
        {
            last_error = error;
        }
        let reason = if last_error.is_empty() {
            "no error was printed".to_owned()
        } else {
            last_error.chars().take(300).collect()
        };
        if exit.code.is_none() {
            return Err(ReportError::NoExit(exit.describe()));
        }
        if exit.code == Some(255) {
            return Err(ReportError::Connection(if last_error.is_empty() {
                "SSH could not connect".into()
            } else {
                reason
            }));
        }
        return Err(ReportError::Failed {
            exit: exit.describe(),
            reason,
        });
    }

    Ok(stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ssh_keeps_the_sign_in_error_before_a_plain_disconnect() {
        use sokmo_engine::{FakeResponse, FakeRunner};

        let cmd = command("health.disk", "disk.sh", String::new(), Duration::from_secs(30));
        let denied = "sokmo@203.0.113.10: Permission denied (publickey).";
        let failures = "Received disconnect from 203.0.113.10 port 22:2: Too many authentication failures";
        let disconnected = "Disconnected from 203.0.113.10 port 22";
        let closed = "Connection closed by 203.0.113.10 port 22";
        for (first, last, reason) in [
            (denied, closed, denied),
            (failures, disconnected, failures),
            ("Warning: host added", closed, closed),
            (denied, "Host key verification failed.", "Host key verification failed."),
        ] {
            let runner = FakeRunner::new();
            runner.on_key("health.disk", FakeResponse::exit(255).stderr(first).stderr(last));
            assert_eq!(run(&runner, &cmd).await, Err(ReportError::Connection(reason.into())));
        }
        let runner = FakeRunner::new();
        runner.on_key("health.disk", FakeResponse::exit(1).stderr(denied).stderr(closed));
        assert!(matches!(run(&runner, &cmd).await, Err(ReportError::Failed { reason, .. }) if reason == closed));
    }

    #[tokio::test]
    async fn ssh_disconnects_are_distinct_from_script_failures() {
        use sokmo_engine::{FakeResponse, FakeRunner};

        let runner = FakeRunner::new();
        let cmd = command("health.disk", "disk.sh", String::new(), Duration::from_secs(30));
        runner.on_key("health.disk", FakeResponse::exit(255).stderr("Connection timed out"));
        assert_eq!(
            run(&runner, &cmd).await,
            Err(ReportError::Connection("Connection timed out".into()))
        );
        let runner = FakeRunner::new();
        runner.on_key("health.disk", FakeResponse::exit(1).stderr("disk report failed"));
        assert!(matches!(run(&runner, &cmd).await, Err(ReportError::Failed { .. })));
    }

    #[test]
    fn unknown_keys_are_ignored_and_minus_one_is_unknown() {
        let report = Report::parse("schema=1\nupdates_pending=-1\nnew_key_from_v1_1=whatever\n").unwrap();
        assert_eq!(report.maybe_count("updates_pending").unwrap(), None);
    }

    #[test]
    fn values_keep_spaces_and_equals_signs() {
        let report = Report::parse("schema=1\nroot_mount=/mnt/my disk=x").unwrap();
        assert_eq!(report.text("root_mount").unwrap(), "/mnt/my disk=x");
    }

    /// What the script says with this `ip` and this cloud-init file, on a machine with `eth0` as the way out.
    fn addresses_from(shown: &str, cloud_init: &str) -> (Option<Vec<IpAddr>>, Option<Vec<IpAddr>>) {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, contents: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, contents).unwrap();
            path.display().to_string()
        };
        let script = include_str!("../../ops/provision/health/reboot-required.sh")
            .replace("/proc/uptime", &file("uptime", "3600.00 7200.00\n"))
            .replace(
                "/run/cloud-init/instance-data.json",
                &file("instance-data.json", cloud_init),
            );
        let shown = file("shown", shown);
        let ip = format!(
            r#"ip() {{
                case $3 in
                route) echo 'default via 192.0.2.1 dev eth0 proto static metric 100' ;;
                *) if [[ $2 == -4 ]]; then grep ' inet ' '{shown}'; else grep ' inet6 ' '{shown}'; fi || [[ $? == 1 ]] ;;
                esac
            }}"#
        );
        let output = std::process::Command::new("bash")
            .args(["-c", &format!("{ip}\n{script}")])
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let reboot = Reboot::parse(&String::from_utf8(output.stdout).unwrap()).unwrap();
        (reboot.public_ipv4, reboot.public_ipv6)
    }

    #[test]
    fn the_script_names_the_public_addresses_that_stay() {
        let ips = |list: &[&str]| Some(list.iter().map(|ip| ip.parse().unwrap()).collect::<Vec<IpAddr>>());
        let shown = "\
3: eth1    inet 203.0.113.77/32 scope global eth1\\       valid_lft forever preferred_lft forever
2: eth0    inet 203.0.113.10/24 metric 100 brd 203.0.113.255 scope global dynamic eth0\\       valid_lft 80000sec
2: eth0    inet 10.0.0.5/16 brd 10.0.255.255 scope global eth0\\       valid_lft forever preferred_lft forever
4: docker0    inet 172.17.0.1/16 brd 172.17.255.255 scope global docker0\\       valid_lft forever
5: wg0    inet 100.64.0.9/32 scope global wg0\\       valid_lft forever preferred_lft forever
3: eth1    inet6 2001:db8:1::7/64 scope global \\       valid_lft forever preferred_lft forever
2: eth0    inet6 2001:db8::aaaa/64 scope global temporary dynamic \\       valid_lft 80000sec preferred_lft 1000sec
2: eth0    inet6 2001:db8::bbbb/64 scope global deprecated dynamic mngtmpaddr \\       valid_lft 80000sec
2: eth0    inet6 2001:db8::cccc/64 scope global tentative \\       valid_lft forever preferred_lft forever
2: eth0    inet6 fd00::5/64 scope global \\       valid_lft forever preferred_lft forever
2: eth0    inet6 2001:db8::10/64 scope global dynamic mngtmpaddr noprefixroute \\       valid_lft 80000sec
";
        assert_eq!(
            addresses_from(shown, "{}"),
            (
                ips(&["203.0.113.10", "203.0.113.77"]),
                ips(&["2001:db8::10", "2001:db8:1::7"])
            )
        );

        // Behind NAT only the provider knows the address, and without it there is none to show.
        let private =
            "2: eth0    inet 172.31.5.9/20 brd 172.31.15.255 scope global dynamic eth0\\       valid_lft 3000sec\n";
        let cloud = "{\n \"ds\": {\n  \"meta_data\": {\n   \"local-ipv4\": \"172.31.5.9\",\n   \"public-ipv4\": \"203.0.113.44\",\n   \"x\": 1\n  }\n }\n}\n";
        assert_eq!(addresses_from(private, cloud), (ips(&["203.0.113.44"]), ips(&[])));
        assert_eq!(addresses_from(private, "{}"), (ips(&[]), ips(&[])));
    }

    #[test]
    fn odd_addresses_in_a_report_are_not_known() {
        let list = |v4: &str, v6: &str| {
            let text = format!(
                "schema=1\nreboot_required=0\nreboot_required_packages=\nreboot_required_since=0\nkernel_running=6.8\n\
                 updates_pending=0\nsecurity_updates_pending=0\nservices_need_restart=0\nuptime_seconds=1\n\
                 public_ipv4={v4}\npublic_ipv6={v6}\n"
            );
            let reboot = Reboot::parse(&text).unwrap();
            (reboot.public_ipv4, reboot.public_ipv6)
        };
        assert_eq!(list("-1", "-1"), (None, None));
        assert_eq!(list("10.0.0.4", "fd00::1"), (None, None));
        assert_eq!(list("2001:db8::1", "203.0.113.1"), (None, None));
        assert_eq!(list("$(reboot)", "::ffff:203.0.113.1,64:ff9b::1"), (None, None));
        assert_eq!(list("", ""), (Some(vec![]), Some(vec![])));
        assert_eq!(
            list("10.0.0.4,203.0.113.1", "fe80::1,2001:db8::1"),
            (
                Some(vec!["203.0.113.1".parse().unwrap()]),
                Some(vec!["2001:db8::1".parse().unwrap()])
            )
        );
        let old = Reboot::parse(
            "schema=1\nreboot_required=0\nreboot_required_packages=\nreboot_required_since=0\nkernel_running=6.8\n\
             updates_pending=0\nsecurity_updates_pending=0\nservices_need_restart=0\nuptime_seconds=1",
        )
        .unwrap();
        assert_eq!(old.public_ipv6, None);
    }

    #[test]
    fn loads_are_plain_decimals() {
        let report = Report::parse("schema=1\na=0.52\nb=12\nc=-1.0\nd=1e3\ne=.5\nf=NaN").unwrap();
        assert_eq!(report.load("a"), Ok(0.52));
        assert_eq!(report.load("b"), Ok(12.0));
        for key in ["c", "d", "e", "f"] {
            assert!(report.load(key).is_err(), "{key}");
        }
    }
}
