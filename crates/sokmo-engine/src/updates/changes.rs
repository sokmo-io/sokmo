//! What changed on a server that nobody in Sokmo started: packages it installed, and restarts. With
//! each change comes which sites answered before it and no longer do.

use serde::{Deserialize, Serialize};

use crate::known::Known;

/// The first sokmo-agent that adds `changes` to `updates status`.
pub const CHANGES_AGENT: (u64, u64, u64) = (0, 15, 0);

/// Packages that arrive this soon after others belong to the same change, in seconds:
/// unattended-upgrades installs them in many small steps. The first step after which something stopped
/// begins a change of its own.
pub const SAME_CHANGE: u64 = 10 * 60;

/// The part of `updates status` about changes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerChanges {
    /// Something changed, or is changing, and the sites were not asked yet.
    #[serde(default)]
    pub checking: bool,
    /// Oldest first.
    pub records: Known<ServerChange>,
}

/// One change of a server. All times are by the server's clock, in seconds since 1970.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerChange {
    /// Each later record of a server has a higher one.
    pub id: u64,
    /// When the first package was unpacked, or when the server started.
    pub at: u64,
    /// When the sites were asked last.
    pub checked_at: u64,
    /// The server was started again.
    #[serde(default)]
    pub restarted: bool,
    /// The daily updates of the server did it, not a person.
    #[serde(default)]
    pub automatic: bool,
    /// What got another version, with what sites need most first.
    #[serde(default)]
    pub programs: Vec<ProgramChange>,
    /// Programs that are not in the list.
    #[serde(default)]
    pub more_programs: u32,
    /// Sites that answered before the change and were checked afterwards.
    #[serde(default)]
    pub sites: u32,
    /// How many more the agent could not check: it ran out of time, or their record is damaged.
    #[serde(default, skip_serializing_if = "zero")]
    pub unchecked: u32,
    /// The ones of them that do not answer any more.
    #[serde(default)]
    pub stopped: Vec<u64>,
    /// Sites that are not in the list.
    #[serde(default)]
    pub more_stopped: u32,
    /// Services that ran before and do not run any more.
    #[serde(default)]
    pub services: Vec<StoppedService>,
}

/// The packages that are built from one source, such as the 14 of PHP 8.4.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramChange {
    /// The name of the source package.
    pub source: String,
    /// The whole version from before, as dpkg has it.
    pub from: String,
    /// The whole new version.
    pub to: String,
    /// How many packages of it changed.
    pub packages: u32,
}

/// A systemd service that did not come back.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct StoppedService {
    /// Such as `nginx.service`.
    pub unit: String,
    /// The site it belongs to, such as for a queue worker.
    #[serde(default)]
    pub site: Option<u64>,
}

impl ProgramChange {
    /// "PHP 8.4" for `php8.4`. The name of the package where Sokmo knows no better one.
    pub fn name(&self) -> String {
        let source = self.source.as_str();
        let versioned = |start: &str| {
            source
                .strip_prefix(start)
                .filter(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        };
        for (start, name) in [
            ("php", "PHP"),
            ("postgresql-", "PostgreSQL"),
            ("mysql-", "MySQL"),
            ("mariadb-", "MariaDB"),
        ] {
            if let Some(version) = versioned(start) {
                return format!("{name} {version}");
            }
        }
        match source {
            "nginx" => "Nginx",
            "caddy" => "Caddy",
            "pitu" => "Pitu",
            "mariadb" => "MariaDB",
            "redis" => "Redis",
            "valkey" => "Valkey",
            "openssl" => "OpenSSL",
            "openssh" => "OpenSSH",
            "sokmo-agent" => "Sokmo agent",
            _ if source.starts_with("linux-meta") || source.starts_with("linux-signed") => "Linux kernel",
            other => other,
        }
        .to_owned()
    }

    /// How likely a site needs it. The lowest is named first.
    pub fn rank(&self) -> u8 {
        match self.name().split(' ').next().unwrap_or_default() {
            "Nginx" | "Caddy" | "Pitu" => 0,
            "PHP" => 1,
            "PostgreSQL" | "MySQL" | "MariaDB" | "Redis" | "Valkey" => 2,
            "OpenSSL" => 3,
            "Linux" => 5,
            _ => 4,
        }
    }

    /// Both versions as people know them: `1.30.1` for `1.30.1-1~noble`. When only the part behind it
    /// changed, that part stays.
    pub fn versions(&self) -> (&str, &str) {
        let (from, to) = (release(&self.from), release(&self.to));
        if from == to {
            (without_epoch(&self.from), without_epoch(&self.to))
        } else {
            (from, to)
        }
    }
}

impl ServerChange {
    /// The programs, with those that sites need most first.
    pub fn ranked(&self) -> Vec<&ProgramChange> {
        let mut programs: Vec<&ProgramChange> = self.programs.iter().collect();
        programs.sort_by_key(|program| (program.rank(), std::cmp::Reverse(program.packages), &program.source));
        programs
    }

    /// How many packages changed.
    pub fn packages(&self) -> u32 {
        self.programs.iter().map(|program| program.packages).sum()
    }

    /// How many sites do not answer any more.
    pub fn stopped_sites(&self) -> usize {
        self.stopped.len() + usize::try_from(self.more_stopped).unwrap_or(0)
    }

    /// Whether a site or a service stopped.
    pub fn lost_something(&self) -> bool {
        self.stopped_sites() > 0 || !self.services.is_empty()
    }

    /// After an hour a new failure may have nothing to do with this change.
    pub fn can_finish(&self, now: u64) -> bool {
        now.saturating_sub(self.at) < 60 * 60
    }

    /// When the panel can write the Diary line, by the server's clock.
    pub fn closed(&self, now: u64) -> bool {
        now.saturating_sub(self.checked_at) > SAME_CHANGE && (self.unchecked == 0 || !self.can_finish(now))
    }
}

fn zero(count: &u32) -> bool {
    *count == 0
}

fn without_epoch(version: &str) -> &str {
    version.split_once(':').map_or(version, |(_, rest)| rest)
}

/// `2:8.4.29-1+deb` is release 8.4.29.
fn release(version: &str) -> &str {
    let version = without_epoch(version);
    version.split(['-', '+', '~']).next().unwrap_or(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(source: &str, from: &str, to: &str) -> ProgramChange {
        ProgramChange {
            source: source.into(),
            from: from.into(),
            to: to.into(),
            packages: 1,
        }
    }

    #[test]
    fn names_and_versions_are_the_ones_people_know() {
        for (source, from, to, expected) in [
            ("nginx", "1.30.1-1~noble", "1.30.2-1~noble", "Nginx 1.30.1 1.30.2"),
            ("php8.4", "8.4.28-1+deb", "8.4.29-1+deb", "PHP 8.4 8.4.28 8.4.29"),
            (
                "postgresql-18",
                "18.1-1.pgdg24.04+1",
                "18.2-1.pgdg24.04+1",
                "PostgreSQL 18 18.1 18.2",
            ),
            (
                "openssl",
                "3.0.13-0ubuntu3.6",
                "3.0.13-0ubuntu3.7",
                "OpenSSL 3.0.13-0ubuntu3.6 3.0.13-0ubuntu3.7",
            ),
            (
                "linux-meta",
                "6.8.0.52.54",
                "6.8.0.53.55",
                "Linux kernel 6.8.0.52.54 6.8.0.53.55",
            ),
            ("bash", "2:5.2-1", "2:5.3-1", "bash 5.2 5.3"),
            ("php-imagick", "3.8.0-1", "3.8.1-1", "php-imagick 3.8.0 3.8.1"),
        ] {
            let program = program(source, from, to);
            let (from, to) = program.versions();
            assert_eq!(format!("{} {from} {to}", program.name()), expected);
        }
    }

    #[test]
    fn what_sites_need_is_named_first() {
        let change = ServerChange {
            programs: ["bash", "linux-meta", "openssl", "postgresql-18", "php8.4", "nginx"]
                .map(|source| program(source, "1", "2"))
                .into(),
            ..ServerChange::default()
        };
        let names: Vec<_> = change.ranked().iter().map(|program| program.source.as_str()).collect();
        assert_eq!(
            names,
            ["nginx", "php8.4", "postgresql-18", "openssl", "bash", "linux-meta"]
        );
    }

    #[test]
    fn only_an_incomplete_check_says_how_many_sites_were_not_asked() {
        let text = r#"{"records":[
            {"id":1,"at":5,"checked_at":9,"sites":3},
            {"id":2,"at":15,"checked_at":19,"sites":1,"unchecked":2}
        ]}"#;
        let changes: ServerChanges = serde_json::from_str(text).unwrap();
        assert_eq!(changes.records.len(), 2);
        let records = serde_json::to_value(&changes.records).unwrap();
        assert!(records[0].get("unchecked").is_none());
        assert_eq!(records[1]["unchecked"], 2);
        assert!(!changes.records[1].lost_something());
    }

    #[test]
    fn an_incomplete_record_waits_for_the_missing_sites_for_one_hour() {
        let mut change = ServerChange {
            at: 100,
            checked_at: 130,
            unchecked: 1,
            ..ServerChange::default()
        };
        assert!(!change.closed(3699));
        assert!(change.closed(3700));
        // A step can still join within ten minutes of the last check, however long the run takes.
        change.checked_at = 3690;
        assert!(!change.closed(3700));
        change.checked_at = 130;
        change.unchecked = 0;
        assert!(change.closed(800));
    }

    #[test]
    fn a_record_from_the_future_is_readable() {
        let text = r#"{"checking":false,"mood":"good","records":[
            {"id":1,"at":5,"checked_at":9,"programs":[{"source":"nginx","from":"1","to":"2","packages":1,"signed":true}],"weather":"fine"},
            {"id":"two"}]}"#;
        let changes: ServerChanges = serde_json::from_str(text).unwrap();
        assert_eq!(changes.records.len(), 1);
        assert_eq!(changes.records.skipped(), 1);
        assert!(!changes.records[0].closed(9 + SAME_CHANGE));
        assert!(changes.records[0].closed(10 + SAME_CHANGE));
    }
}
