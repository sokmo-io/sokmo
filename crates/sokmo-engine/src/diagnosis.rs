//! Read-only deployment diagnosis shared by the agent and root connections.

use crate::database::DatabaseKind;
use crate::deploy::DomainProblem;
use crate::{SiteTarget, shell::quote};
use serde::{Deserialize, Serialize};

/// The journal is used only to classify a failure. Only findings leave the engine.
#[derive(Serialize, Deserialize)]
pub struct Diagnosis {
    web: Unit,
    workers: Vec<Unit>,
    oom_kills: OomKills,
    memory: Memory,
    disks: Vec<Disk>,
    /// The program that keeps the site's data, which `postgres` is about.
    #[serde(default, skip_serializing_if = "DatabaseKind::is_default")]
    database: DatabaseKind,
    postgres: Postgres,
    /// The site does not keep its data in PostgreSQL on this server, so nothing about it is the cause.
    #[serde(skip)]
    postgres_unused: bool,
    app_log: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Unit {
    id: String,
    active_state: String,
    sub_state: String,
    result: String,
    n_restarts: u64,
    exec_main_status: i32,
}

impl Unit {
    fn is_crashing(&self) -> bool {
        // Result and NRestarts can survive a successful rollback restart.
        match self.active_state.as_str() {
            "failed" => true,
            "activating" | "deactivating" => self.sub_state == "auto-restart",
            "inactive" => !matches!(self.result.as_str(), "" | "success"),
            _ => false,
        }
    }

    fn crash_message(&self) -> String {
        match (self.result.as_str(), self.exec_main_status) {
            (_, 0) => "The new release crashed on start".into(),
            ("signal" | "core-dump", signal) => format!("The new release was killed by signal {signal}"),
            (_, status) => format!("The new release crashed on start (exit status {status})"),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct OomKills {
    slice: u64,
    web: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Memory {
    mem_available: u64,
    mem_total: u64,
    swap_total: u64,
    swap_free: u64,
}

#[derive(Serialize, Deserialize)]
struct Disk {
    mount: String,
    available_bytes: u64,
    used_percent: u64,
    /// How many more files it can hold. `None` without such a limit, and from an agent that does not say it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    free_files: Option<u64>,
}

impl Disk {
    fn is_full(&self) -> bool {
        self.used_percent > 98 || self.available_bytes < 500 * 1024 * 1024
    }
}

/// What the fullest of some disks still holds. Only for the time before the switch: afterwards [`classify`] decides
/// about going back, and too few places for files are no reason to keep a broken release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Room {
    Enough,
    /// Something can still be written, but not much.
    Little,
    NoSpace,
    /// There is space, and no place for one more file.
    NoFiles,
}

/// The name is from before there were other programs.
#[derive(Serialize, Deserialize)]
struct Postgres {
    /// Also true for MySQL and MariaDB on another server, which this server knows nothing about.
    active: bool,
    max_connections: Option<u64>,
    /// The clients. For PostgreSQL an agent before 0.15.0 adds up to 9 more: its own question and the
    /// processes of PostgreSQL itself.
    backends: Option<u64>,
    site_connections: Option<u64>,
    /// How many connections PostgreSQL keeps for its administrators. An agent before 0.15.0 does not say it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reserved: Option<u64>,
}

/// Where a site has its data, seen from its own server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DatabasePlace {
    /// In PostgreSQL on the same server.
    Postgresql,
    /// In PostgreSQL on another server, in a file, or in nothing.
    Elsewhere,
    /// In MySQL on the same server.
    Mysql,
    /// In MySQL on another server.
    MysqlElsewhere,
    /// In MariaDB on the same server.
    Mariadb,
    /// In MariaDB on another server.
    MariadbElsewhere,
}

/// The same fixed probes run on both paths. The agent supplies the verified UID. With `trial` they are
/// about the release that was tried beside the live one, so nothing of the live one counts.
pub fn script(site: &SiteTarget, database: DatabasePlace, uid: Option<u32>, since: Option<u64>, trial: bool) -> String {
    let units = if trial {
        vec![site.trial_unit()]
    } else {
        site.app_units()
    };
    let units = units.iter().map(|unit| quote(unit)).collect::<Vec<_>>().join(" ");
    format!(
        "set -- {} {} '{}' '{}' {} {units}\n{}",
        quote(&site.user),
        quote(&site.database),
        uid.map(|id| id.to_string()).unwrap_or_default(),
        since.map(|time| time.to_string()).unwrap_or_default(),
        match database {
            DatabasePlace::Postgresql => "postgresql",
            DatabasePlace::Mysql => "mysql",
            DatabasePlace::Elsewhere => "no-postgresql",
            DatabasePlace::MysqlElsewhere => "elsewhere",
            DatabasePlace::Mariadb => "mariadb",
            DatabasePlace::MariadbElsewhere => "mariadb-elsewhere",
        },
        include_str!("diagnose.sh")
    )
}

impl Diagnosis {
    /// Decode the agent's single JSON object.
    pub fn parse(output: &str) -> serde_json::Result<Self> {
        serde_json::from_str(output)
    }

    /// Decode the fixed probe output before presenting it as JSON.
    pub fn from_report(report: &str) -> Option<Self> {
        // First of all: what the app wrote can have lines like the titles of the other parts.
        let (report, journal) = report.split_once("\n[journal]\n")?;
        let (units, rest) = report.split_once("\n[memory]\n")?;
        let (database, (memory, rest)) = [
            ("\n[postgres]\n", DatabaseKind::Postgresql),
            ("\n[mysql]\n", DatabaseKind::Mysql),
            ("\n[mariadb]\n", DatabaseKind::Mariadb),
        ]
        .into_iter()
        .find_map(|(title, kind)| Some((kind, rest.split_once(title)?)))?;
        let (postgres, disks) = rest.split_once("\n[disks]\n")?;

        let mut units = units.trim().split("\n\n").map(|block| {
            let field = |key: &str| block.lines().find_map(|line| line.strip_prefix(key));
            Some(Unit {
                id: field("Id=")?.into(),
                active_state: field("ActiveState=")?.into(),
                sub_state: field("SubState=")?.into(),
                result: field("Result=")?.into(),
                n_restarts: field("NRestarts=")?.parse().ok()?,
                exec_main_status: field("ExecMainStatus=")?.parse().ok()?,
            })
        });
        let web = units.next()??;
        let workers = units.collect::<Option<Vec<_>>>()?;
        let kb = |name: &str| {
            memory
                .lines()
                .find_map(|line| line.strip_prefix(name))?
                .trim()
                .parse()
                .ok()
        };
        let mut kills = memory.lines().filter_map(|line| line.strip_prefix("oom_kill: "));
        let oom_kills = OomKills {
            slice: kills.next()?.parse().ok()?,
            web: kills.next()?.parse().ok()?,
        };
        let memory = Memory {
            mem_available: kb("MemAvailable:")?,
            mem_total: kb("MemTotal:")?,
            swap_total: kb("SwapTotal:")?,
            swap_free: kb("SwapFree:")?,
        };

        let mut lines = postgres.lines();
        let active = match lines.next()? {
            "active" | "elsewhere" => true,
            "inactive" | "failed" | "deactivating" | "activating" => false,
            _ => return None,
        };
        let mut counts = lines
            .next()
            .unwrap_or_default()
            .split('|')
            .map(|value| value.parse().ok());
        let postgres = Postgres {
            active,
            max_connections: counts.next().flatten(),
            backends: counts.next().flatten(),
            site_connections: counts.next().flatten(),
            reserved: counts.next().flatten(),
        };

        let mut app_log: Vec<String> = journal
            .lines()
            .rev()
            .take(40)
            .map(|line| line.chars().filter(|c| !c.is_control()).take(2048).collect())
            .collect();
        app_log.reverse();
        Some(Self {
            web,
            workers,
            oom_kills,
            memory,
            disks: disks_of(disks)?,
            database,
            postgres,
            postgres_unused: false,
            app_log,
        })
    }

    /// Any disk but `/` and `/home` belongs to the `database`. With `site_only` only the one with the site counts.
    pub(crate) fn room(&self, database: bool, site_only: bool) -> Room {
        let home = self.disks.iter().any(|disk| disk.mount == "/home");
        let counts = |mount: &str| database || mount == "/home" || mount == "/" && !(site_only && home);
        let any = |test: fn(&Disk) -> bool| self.disks.iter().any(|disk| counts(&disk.mount) && test(disk));
        if any(|disk| disk.available_bytes < 1024 * 1024) {
            Room::NoSpace
        } else if any(|disk| disk.free_files == Some(0)) {
            Room::NoFiles
        } else if any(|disk| disk.is_full() || disk.free_files.is_some_and(|free| free < 100)) {
            Room::Little
        } else {
            Room::Enough
        }
    }
}

/// Each disk once, from what `df` said about space and, in its own part, about places for files.
fn disks_of(report: &str) -> Option<Vec<Disk>> {
    // The line of the title is the last one when `df` had no answer about files.
    let (report, files) = report.split_once("\n[files]").unwrap_or((report, ""));
    let mut mounts = Vec::new();
    for line in report.lines().skip(1) {
        let mut fields = line.split_whitespace();
        let available = fields.next()?.parse::<i64>().ok()?;
        let used_percent = fields.next()?.strip_suffix('%')?.parse().ok()?;
        let mount = fields.collect::<Vec<_>>().join(" ");
        if !mounts.iter().any(|disk: &Disk| disk.mount == mount) {
            mounts.push(Disk {
                free_files: free_files(files, &mount),
                mount,
                available_bytes: available.max(0) as u64,
                used_percent,
            });
        }
    }
    Some(mounts)
}

fn free_files(report: &str, mount: &str) -> Option<u64> {
    report.lines().skip(2).find_map(|line| {
        let mut fields = line.split_whitespace();
        let total: u64 = fields.next()?.parse().ok()?;
        let free = fields.next()?.parse().ok()?;
        (total > 0 && fields.collect::<Vec<_>>().join(" ") == mount).then_some(free)
    })
}

/// A safe, actionable summary with no raw journal or command output.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// What the check found.
    pub message: String,
    /// What the owner can do about it.
    pub action: String,
}

impl Finding {
    fn new(message: impl Into<String>, action: &str) -> Self {
        Self {
            message: message.into(),
            action: action.into(),
        }
    }
}

/// The likely source of a failure after switching releases.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cause {
    /// The previous release would face the same problem.
    Server(Vec<Finding>),
    /// The release failed without evidence of a server problem.
    App(Vec<Finding>),
    /// A failed public check alone cannot say whose fault it was. A refusal needs only its step reason.
    Public(Option<Finding>),
    /// The app answers on its server, and visitors do not reach it there. Handled like `Unknown`, unless going back
    /// to the release before cannot help.
    Domain(DomainProblem),
    /// Insufficient evidence to change the rollback policy.
    Unknown,
}

#[derive(Clone, Copy)]
pub(crate) enum HealthTarget {
    App,
    PublicAfterApp,
    PublicOnly,
}

impl Cause {
    /// Findings in display order.
    pub fn findings(&self) -> &[Finding] {
        match self {
            Self::Server(items) | Self::App(items) => items,
            Self::Public(finding) => finding.as_slice(),
            Self::Domain(problem) => std::slice::from_ref(&problem.finding),
            Self::Unknown => &[],
        }
    }

    pub(crate) fn add_health_response(&mut self, target: HealthTarget, path: &str, status: Option<u16>) {
        let finding = match (target, status) {
            (HealthTarget::App, None | Some(200)) => return,
            (HealthTarget::App, Some(500..=599)) => Finding::new(
                "The new release answered 5xx",
                "Check the app log for the failing request.",
            ),
            _ if !matches!(self, Self::Unknown) => return,
            _ => health_failure(target, path, status),
        };
        match self {
            Self::Server(_) | Self::Domain(_) | Self::Public(_) => {}
            Self::App(items) => items.push(finding),
            Self::Unknown => {
                *self = match target {
                    HealthTarget::App => Self::App(vec![finding]),
                    HealthTarget::PublicOnly | HealthTarget::PublicAfterApp => Self::Public(Some(finding)),
                }
            }
        }
    }
}

fn health_failure(target: HealthTarget, path: &str, status: Option<u16>) -> Finding {
    let subject = match target {
        HealthTarget::App => path,
        HealthTarget::PublicOnly | HealthTarget::PublicAfterApp => "The public address",
    };
    let message = match status {
        Some(200) => format!("{subject} answered 200, but not often enough in a row"),
        Some(status) => format!("{subject} answered {status}"),
        None => format!("{subject} did not answer"),
    };
    let mut action = match status {
        Some(201..=299) => format!("A deploy needs a 200. Check that {path} returns that status."),
        _ if matches!(target, HealthTarget::App) => {
            "Check the site's health path and that the app serves it.".to_owned()
        }
        None => "Check the DNS record, the certificate and any proxy in front of the site.".to_owned(),
        Some(300..=499) => format!("Check that the public address serves {path} without a redirect or sign-in."),
        _ => "Check the DNS record, the web server and any proxy in front of it.".to_owned(),
    };
    if matches!(target, HealthTarget::PublicAfterApp) {
        action.insert_str(0, "The app itself answered on its server. ");
    }
    Finding { message, action }
}

const FIRST_FILE: &str = "PHP cannot load the file that the app names in public/.user.ini";

/// Prefer server evidence, except that a site's own OOM kill can explain low memory.
pub fn classify(d: &Diagnosis) -> Cause {
    let mut findings = Vec::new();
    let lines: Vec<_> = d.app_log.iter().map(|line| line.to_ascii_lowercase()).collect();
    let mentions = |pattern: &str| lines.iter().any(|line| line.contains(pattern));
    if d.disks.iter().any(Disk::is_full) || mentions("no space left on device") {
        findings.push(Finding::new(
            "The disk is full",
            "Free disk space or expand the volume.",
        ));
    }
    if d.database != DatabaseKind::Postgresql {
        mysql_findings(d, &lines, &mut findings);
    } else if !d.postgres_unused {
        postgres_findings(d, &lines, &mut findings);
    }
    let units = std::iter::once(&d.web).chain(&d.workers);
    let own_oom = d.oom_kills.web > 0 || units.clone().any(|unit| unit.result == "oom-kill");
    let m = &d.memory;
    if !own_oom
        && m.mem_available.saturating_mul(20) < m.mem_total
        && (m.swap_total == 0 || m.swap_free.saturating_mul(10) < m.swap_total)
    {
        findings.push(Finding::new(
            "The server is out of memory",
            "Reduce queue workers or resize the server.",
        ));
    }
    if !findings.is_empty() {
        return Cause::Server(findings);
    }
    if own_oom {
        findings.push(Finding::new(
            "The new release used more memory than allowed",
            "Check for a memory leak and review worker memory use.",
        ));
    }
    // PHP has no file and no line of the app for one that it loads before each request.
    if lines.iter().any(|line| {
        line.contains("failed opening required '")
            && line.contains("in unknown on line 0")
            && !line.contains("'/etc/systemd/system/")
    }) {
        findings.push(Finding::new(
            FIRST_FILE,
            "Write its name from public/ on, such as ../first.php. With current/ in it, a new release looks into the live one.",
        ));
    }
    for unit in units.filter(|unit| unit.is_crashing()) {
        let finding = Finding::new(
            unit.crash_message(),
            "Check the app and worker logs for startup errors.",
        );
        if !findings.contains(&finding) {
            findings.push(finding);
        }
    }
    if findings.is_empty() {
        Cause::Unknown
    } else {
        Cause::App(findings)
    }
}

/// Whether a line, in small letters, names exactly the socket of the server's own PostgreSQL.
fn names_own_socket(line: &str) -> bool {
    line.split(|c: char| !(c.is_ascii_alphanumeric() || "/._-".contains(c)))
        .any(|word| {
            matches!(
                word.trim_end_matches('.'),
                "/var/run/postgresql/.s.pgsql.5432" | "/run/postgresql/.s.pgsql.5432"
            )
        })
}

/// Other services fail with the same words, so a line counts only with a sign of PostgreSQL.
fn postgres_findings(d: &Diagnosis, lines: &[String], findings: &mut Vec<Finding>) {
    let missing = |line: &String| line.contains("no such file or directory");
    let refused = |line: &String| {
        !missing(line)
            && !line.contains(".s.pgsql.")
            && (line.contains("connection refused") || line.contains("could not connect to server"))
            && (line.split(|c: char| !c.is_ascii_digit()).any(|number| number == "5432")
                || line.contains("sqlstate[08006]"))
    };
    // A broken release can look for a socket at a wrong place. So only the one of the server's own PostgreSQL
    // counts, and only while PostgreSQL gave this server no answer.
    let answers = d.postgres.max_connections.is_some();
    let no_socket =
        |line: &String| !answers && names_own_socket(line) && (missing(line) || line.contains("connection refused"));
    let full = |line: &String| {
        line.contains("too many clients already")
            || line.contains("remaining connection slots")
            || (line.contains("too many connections") && (line.contains("fatal:") || line.contains("sqlstate[")))
    };
    if !d.postgres.active || lines.iter().any(|line| refused(line) || no_socket(line)) {
        findings.push(Finding::new(
            "PostgreSQL is not running",
            "Start PostgreSQL or restart it from the server page.",
        ));
    }
    let used_up = |(used, max): (u64, u64)| match d.postgres.reserved {
        Some(reserved) => used + reserved >= max,
        // Of the usual 3 reserved ones and up to 9 that are no clients, 6 stay above the limit.
        None => used >= max + 6,
    };
    if d.postgres.backends.zip(d.postgres.max_connections).is_some_and(used_up) || lines.iter().any(full) {
        findings.push(Finding::new(
            "PostgreSQL has no free connection slots",
            "Reduce queue workers or lower the database connection pool size.",
        ));
    }
}

/// Whether a text names 3306 as a port, as in `127.0.0.1:3306`, `[::1]:3306` and `port 3306`. In a line of
/// an app the number can be anything, also a part of an IPv6 address.
fn names_mysql_port(text: &str) -> bool {
    let ends_host = |c: char| c.is_whitespace() || "'\"`()<>{},;=@/".contains(c);
    text.match_indices("3306").any(|(at, number)| {
        let (before, after) = (&text[..at], &text[at + number.len()..]);
        let after_colon = after.strip_prefix(':');
        if after.starts_with(|c: char| c.is_alphanumeric() || c == ']')
            || after_colon.is_some_and(|rest| rest.starts_with(|c: char| !c.is_whitespace()))
        {
            return false;
        }
        if before.trim_end_matches([' ', ':', '=', '"']).ends_with("port") {
            return true;
        }
        let host = before.strip_suffix(':').and_then(|host| host.rsplit(ends_host).next());
        host.is_some_and(|host| match host.strip_prefix('[') {
            Some(address) => address.ends_with(']'),
            None => !host.contains([':', ']']),
        })
    })
}

/// The words are those of MySQL and MariaDB, which PHP, Rust and Go all repeat.
fn mysql_findings(d: &Diagnosis, lines: &[String], findings: &mut Vec<Finding>) {
    let mentions = |pattern: &str| lines.iter().any(|line| line.contains(pattern));
    // The clients of MariaDB leave its name out, and other programs say the same about their own server.
    let unreachable = |line: &String| {
        let Some((_, place)) = line.split_once("can't connect to server on") else {
            return line.contains("connection refused") && names_mysql_port(line);
        };
        // What follows the address can be about another program.
        let mut words = place.split_whitespace();
        let address = words.next().unwrap_or_default();
        let port = words.next().filter(|word| *word == "port").and(words.next());
        names_mysql_port(address)
            || port.is_some_and(|port| port.trim_end_matches(|c: char| !c.is_alphanumeric()) == "3306")
            || ["2002", "2003"]
                .iter()
                .any(|code| line.contains(&format!("{code} (hy000)")) || line.contains(&format!("({code},")))
    };
    let name = d.database.name();
    if !d.postgres.active
        || mentions("sqlstate[hy000] [2002]")
        || mentions("can't connect to mysql server")
        || lines.iter().any(unreachable)
    {
        findings.push(Finding::new(
            format!("{name} is not running"),
            &format!("Start {name} or restart it from the server page."),
        ));
    }
    if d.postgres
        .backends
        .zip(d.postgres.max_connections)
        .is_some_and(|(used, max)| used >= max)
        || mentions("too many connections")
        || mentions("max_user_connections")
    {
        findings.push(Finding::new(
            format!("{name} has no free connection for the app"),
            "Reduce queue workers or lower the database connection pool size.",
        ));
    }
    if mentions("access denied for user") {
        findings.push(Finding::new(
            format!("{name} refuses the login of the app"),
            "Check the user and the password in DATABASE_URL.",
        ));
    }
    if mentions("unknown database") {
        findings.push(Finding::new(
            format!("{name} does not have the database of the app"),
            "Check the name of the database in DATABASE_URL.",
        ));
    }
}

/// The last lines of a few logs, also when each of them is very long.
const REPORT_ROOM: crate::OutputRoom = crate::OutputRoom::new(20_000, 4 * 1024 * 1024);

/// What the server says about itself, or `None` when nobody can ask it or it gives no whole answer.
pub(crate) async fn look(
    runner: &(impl crate::Runner + ?Sized),
    site: &SiteTarget,
    agent: bool,
    root: bool,
    postgres_here: bool,
    since: u64,
    trial: bool,
) -> Option<Diagnosis> {
    let mut command = crate::agent::site_diagnose(site.id, since, trial);
    if root {
        // Only the agent puts a site into MySQL or MariaDB.
        let place = if postgres_here {
            DatabasePlace::Postgresql
        } else {
            DatabasePlace::Elsewhere
        };
        command.script = script(site, place, None, Some(since), trial);
    } else if !agent {
        return None;
    }
    // Never stream the journal into the deployment log.
    let mut running = runner.run(&command).await.ok()?;
    let mut output = String::new();
    let mut room = REPORT_ROOM;
    while let Some(line) = running.next_line().await {
        if !room.take(&line) {
            return None;
        }
        if line.stream == crate::OutputStream::Stdout {
            output.push_str(&line.text);
            output.push('\n');
        }
    }
    if !running.wait().await.ok()?.success() {
        return None;
    }
    let mut diagnosis = if root {
        Diagnosis::from_report(&output)?
    } else {
        Diagnosis::parse(&output).ok()?
    };
    diagnosis.postgres_unused = !postgres_here;
    Some(diagnosis)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn healthy() -> Diagnosis {
        Diagnosis::parse(include_str!("diagnosis/healthy.json")).unwrap()
    }

    /// A new release can name it with `current/`, and that is still the live one during its trial.
    #[test]
    fn a_file_that_the_app_loads_first_and_that_is_not_there_is_named() {
        let line = |file: &str| {
            format!(
                "PHP Fatal error:  PHP Request Startup: Failed opening required '{file}' \
                 (include_path='.:/usr/share/php') in Unknown on line 0"
            )
        };
        let mut d = healthy();
        d.app_log = vec![line("/home/site_1/shop-example-com/current/first.php")];
        app(&d, FIRST_FILE);
        // Not the one of Sokmo, and not a file that the app loads later.
        for other in [
            line("/etc/systemd/system/shop-example-com-web.php"),
            line("/home/site_1/a.php").replace("Unknown on line 0", "/home/site_1/index.php on line 3"),
        ] {
            d.app_log = vec![other];
            assert_eq!(classify(&d), Cause::Unknown);
        }
    }

    fn server(d: &Diagnosis, message: &str) {
        assert!(matches!(classify(d), Cause::Server(items) if items.len() == 1 && items[0].message == message));
    }

    fn app(d: &Diagnosis, message: &str) {
        assert!(matches!(classify(d), Cause::App(items) if items.len() == 1 && items[0].message == message));
    }

    #[test]
    fn parses_the_agent_report_and_rejects_incomplete_json() {
        let d = healthy();
        assert_eq!(d.workers[0].id, "example-com-worker@1.service");
        assert_eq!(d.postgres.site_connections, Some(4));
        assert_eq!(classify(&d), Cause::Unknown);
        for bad in ["Unknown operation", "{}", "{", "null"] {
            assert!(Diagnosis::parse(bad).is_err());
        }
    }

    #[test]
    fn either_disk_threshold_is_enough() {
        let mut d = healthy();
        d.disks[0].available_bytes = 500 * 1024 * 1024;
        d.disks[0].used_percent = 98;
        assert_eq!(classify(&d), Cause::Unknown);
        d.disks[0].used_percent = 99;
        server(&d, "The disk is full");
        d.disks[0].used_percent = 30;
        d.disks[0].available_bytes -= 1;
        server(&d, "The disk is full");
    }

    /// `df` says 0 of 0 for a file system without a limit.
    #[test]
    fn free_places_for_files_count_only_before_the_switch() {
        let read = |files: &str| {
            Diagnosis::from_report(&format!(
                "Id=a\nActiveState=active\nSubState=running\nResult=success\nNRestarts=0\nExecMainStatus=0\n\n\n\
                 [memory]\nMemTotal: 100\nMemAvailable: 90\nSwapTotal: 0\nSwapFree: 0\noom_kill: 0\noom_kill: 0\n\
                 [postgres]\nelsewhere\n\n[disks]\nAvail Use% Mounted on\n9000000000 10% /\n8000000000 10% /mnt/my disk\n\
                 {files}[journal]\n"
            ))
            .unwrap()
        };
        for (files, room) in [
            ("[files]\nInodes IFree Mounted on\n6000 9 /\n", Room::Little),
            (
                "[files]\nInodes IFree Mounted on\n6000 5000 /\n6000 0 /mnt/my disk\n",
                Room::NoFiles,
            ),
            ("", Room::Enough),
            ("[files]\n", Room::Enough),
            (
                "[files]\nInodes IFree Mounted on\n0 0 /\n- - /mnt/my disk\n",
                Room::Enough,
            ),
            (
                "[files]\nInodes IFree Mounted on\n6000 5000 /\n0 0 /mnt/my disk\n",
                Room::Enough,
            ),
        ] {
            let diagnosis = read(files);
            assert_eq!(diagnosis.room(true, false), room, "{files}");
            assert_eq!(classify(&diagnosis), Cause::Unknown, "{files}");
        }
    }

    #[test]
    fn postgres_down_or_using_reserved_slots() {
        let mut d = healthy();
        for (reserved, most) in [(Some(3), 97), (Some(13), 87), (None, 106)] {
            d.postgres.reserved = reserved;
            d.postgres.backends = Some(most - 1);
            assert_eq!(classify(&d), Cause::Unknown);
            d.postgres.backends = Some(most);
            server(&d, "PostgreSQL has no free connection slots");
        }
        d.postgres.backends = None;
        d.postgres.active = false;
        server(&d, "PostgreSQL is not running");
    }

    /// The words of curl are the same for every address, and nearly those of PostgreSQL's own client.
    #[test]
    fn another_service_that_is_down_is_not_postgresql() {
        let mut d = healthy();
        for line in [
            "cURL error 7: Failed to connect to localhost port 7700 after 0 ms: Could not connect to server",
            "Failed to connect to localhost port 7700: Connection refused",
            "421 Too many connections from your address",
            "dial tcp 127.0.0.1:15432: connect: connection refused",
            "dial tcp 127.0.0.1:54321: connect: connection refused",
            "open /var/run/postgresql/notes.txt: no such file or directory",
            "couldn't acquire a connection to database `postgres`: permission denied for database \"shop\"",
        ] {
            d.app_log = vec![line.into()];
            assert_eq!(classify(&d), Cause::Unknown, "{line}");
        }
        for line in [
            "SQLSTATE[08006] [7] could not connect to server: Connection refused",
            "SQLSTATE[08006] [7] connection to server at \"127.0.0.1\", port 5432 failed: Connection refused",
            "dial tcp 127.0.0.1:5432: connect: connection refused",
        ] {
            d.app_log = vec![line.into()];
            server(&d, "PostgreSQL is not running");
        }
        d.app_log = vec!["FATAL:  sorry, too many clients already".into()];
        server(&d, "PostgreSQL has no free connection slots");
        // The server runs: only the password is wrong.
        d.app_log = vec!["SQLSTATE[08006] [7] FATAL:  password authentication failed for user \"shop\"".into()];
        assert_eq!(classify(&d), Cause::Unknown);
    }

    /// A release that looks for the socket at a wrong place is broken itself, and has to go back.
    #[test]
    fn a_missing_socket_counts_only_while_postgresql_gives_no_answer() {
        let managed = [
            "SQLSTATE[08006] [7] connection to server on socket \"/var/run/postgresql/.s.PGSQL.5432\" failed: \
             No such file or directory",
            "dial error: dial unix /run/postgresql/.s.PGSQL.5432: connect: no such file or directory",
            "dial error: dial unix /var/run/postgresql/.s.PGSQL.5432: connect: connection refused",
        ];
        let others = [
            "dial error: dial unix /tmp/.s.PGSQL.5432: connect: no such file or directory",
            "dial error: dial unix /tmp/.s.PGSQL.5432: connect: connection refused",
            "dial error: dial unix /var/run/postgresql/.s.PGSQL.5433: connect: no such file or directory",
            "dial error: dial unix /var/run/postgresql/.s.PGSQL.54320: connect: no such file or directory",
            "dial error: dial unix /srv/run/postgresql/.s.PGSQL.5432: connect: no such file or directory",
            "SQLSTATE[08006] [7] could not connect to server: No such file or directory",
            "couldn't acquire a connection to database `postgres`: No such file or directory (os error 2)",
        ];
        let mut d = healthy();
        for line in managed.iter().chain(&others) {
            d.app_log = vec![(*line).into()];
            assert_eq!(classify(&d), Cause::Unknown, "{line}");
        }
        // systemd says that it runs, but the question got no answer.
        d.postgres.max_connections = None;
        d.postgres.backends = None;
        for line in managed {
            d.app_log = vec![line.into()];
            server(&d, "PostgreSQL is not running");
        }
        for line in others {
            d.app_log = vec![line.into()];
            assert_eq!(classify(&d), Cause::Unknown, "{line}");
        }
    }

    /// Agents before 0.15.0 count the processes of PostgreSQL and their own question too: up to 9.
    #[test]
    fn ninety_clients_of_a_hundred_are_no_full_database() {
        let mut d = healthy();
        d.postgres.backends = Some(99);
        assert_eq!(classify(&d), Cause::Unknown);
    }

    #[test]
    fn only_the_port_of_an_address_is_a_port() {
        for text in [
            "127.0.0.1:3306",
            "dial tcp [2001:db8::1]:3306: connect: connection refused",
            "dial tcp [fe80::1%eth0]:3306: i/o timeout",
            "mysql://shop:secret@db.internal:3306/shop",
            "tcp(db:3306)/shop",
            "'db.internal:3306' (111)",
            "db.internal, port 3306",
            "host=db port=3306 user=shop",
            r#"{"port":3306}"#,
        ] {
            assert!(names_mysql_port(text), "{text}");
        }
        for text in [
            "[2001:db8:3306::1]:6379",
            "[2001:db8::3306]:6379",
            "[fd00:3306::1]:6379",
            "2001:db8:3306::1",
            "fd00:3306::1",
            "2001:db8::3306",
            "127.0.0.1:33060",
            "127.0.0.1:6379 after 3306 ms",
            "request 3306",
        ] {
            assert!(!names_mysql_port(text), "{text}");
        }
    }

    #[test]
    fn a_site_in_mysql_is_never_told_about_postgresql() {
        let mut d = healthy();
        d.database = DatabaseKind::Mysql;
        assert_eq!(classify(&d), Cause::Unknown);
        for (line, expected) in [
            ("SQLSTATE[HY000] [2002] Connection refused", "MySQL is not running"),
            (
                "dial tcp 127.0.0.1:3306: connect: connection refused",
                "MySQL is not running",
            ),
            (
                "SQLSTATE[HY000] [1040] Too many connections",
                "MySQL has no free connection for the app",
            ),
            (
                "1226 (42000): User 'shop' has exceeded the 'max_user_connections' resource",
                "MySQL has no free connection for the app",
            ),
            (
                "SQLSTATE[HY000] [1045] Access denied for user 'shop'@'127.0.0.1' (using password: YES)",
                "MySQL refuses the login of the app",
            ),
            (
                "SQLSTATE[HY000] [1049] Unknown database 'shop'",
                "MySQL does not have the database of the app",
            ),
        ] {
            d.app_log = vec![line.into()];
            server(&d, expected);
        }
        for line in [
            "ERROR 2002 (HY000): Can't connect to server on '127.0.0.1' (111)",
            "OperationalError: (2003, \"Can't connect to server on 'db.internal' (115)\")",
            "Can't connect to server on 127.0.0.1:3306",
        ] {
            d.app_log = vec![line.into()];
            server(&d, "MySQL is not running");
        }
        for line in [
            "Connection refused at localhost:5432",
            // Another program that the release looks for at a wrong place.
            "Can't connect to server on 127.0.0.1:6379",
            "cache: can't connect to server on 'cache.internal' (111)",
        ] {
            d.app_log = vec![line.into()];
            assert_eq!(classify(&d), Cause::Unknown, "{line}");
        }
        // MySQL keeps one more for root, so all of them are for apps.
        d.postgres.backends = Some(99);
        assert_eq!(classify(&d), Cause::Unknown);
        d.postgres.backends = Some(100);
        server(&d, "MySQL has no free connection for the app");
        d.postgres.backends = None;
        d.postgres.active = false;
        server(&d, "MySQL is not running");
        d.database = DatabaseKind::Mariadb;
        server(&d, "MariaDB is not running");
    }

    #[test]
    fn the_report_says_which_program_it_is_about() {
        let report = |database: &str| {
            format!(
                "Id=a\nActiveState=active\nSubState=running\nResult=success\nNRestarts=0\nExecMainStatus=0\n\n\n\
                 [memory]\nMemTotal: 100\nMemAvailable: 90\nSwapTotal: 0\nSwapFree: 0\noom_kill: 0\noom_kill: 0\n\
                 {database}\n[disks]\nAvail Use% Mounted on\n9000000000 10% /\n[journal]\n"
            )
        };
        let read = |database: &str| Diagnosis::from_report(&report(database)).unwrap();
        let mysql = read("[mysql]\nactive\n100|7|3");
        assert_eq!(mysql.database, DatabaseKind::Mysql);
        assert_eq!(
            (mysql.postgres.backends, mysql.postgres.site_connections),
            (Some(7), Some(3))
        );
        assert!(serde_json::to_string(&mysql).unwrap().contains(r#""database":"mysql""#));
        assert!(!read("[mysql]\nfailed").postgres.active);
        // Nobody asked the other server, so this says nothing against it.
        assert_eq!(classify(&read("[mysql]\nelsewhere")), Cause::Unknown);
        let mariadb = read("[mariadb]\nactive\n100|7|3");
        assert_eq!(
            (mariadb.database, mariadb.postgres.backends),
            (DatabaseKind::Mariadb, Some(7))
        );
        assert_eq!(classify(&read("[mariadb]\nelsewhere")), Cause::Unknown);
        // The app printed a file with settings, or a report like this one.
        for printed in ["[mysql]", "[postgres]\nactive\n[disks]\n[journal]"] {
            let text = report("[mariadb]\nfailed") + "started\n" + printed + "\nuser=shop\n";
            let stopped = Diagnosis::from_report(&text).unwrap();
            assert_eq!(
                (stopped.database, stopped.postgres.active),
                (DatabaseKind::Mariadb, false)
            );
            assert_eq!(stopped.app_log.first().map(String::as_str), Some("started"));
        }
        let postgres = read("[postgres]\nactive\n100|7|3");
        assert!(!serde_json::to_string(&postgres).unwrap().contains(r#""database""#));
    }

    #[test]
    fn journal_patterns_are_case_insensitive_and_win_over_crashes() {
        let mut d = healthy();
        d.web.active_state = "failed".into();
        d.web.result = "signal".into();
        for (line, expected) in [
            ("FATAL: too many connections", "PostgreSQL has no free connection slots"),
            (
                "remaining connection slots are reserved",
                "PostgreSQL has no free connection slots",
            ),
            ("OS error: No space left on device", "The disk is full"),
            ("Connection refused at localhost:5432", "PostgreSQL is not running"),
        ] {
            d.app_log = vec![line.into(), line.into()];
            server(&d, expected);
        }
        d.app_log = vec!["Connection refused at localhost:8000".into()];
        assert!(matches!(classify(&d), Cause::App(_)));
    }

    #[test]
    fn memory_pressure_requires_low_available_memory_and_little_or_no_swap() {
        let mut d = healthy();
        d.memory.mem_available = 50;
        assert_eq!(classify(&d), Cause::Unknown);
        d.memory.mem_available = 49;
        d.memory.swap_total = 100;
        d.memory.swap_free = 10;
        assert_eq!(classify(&d), Cause::Unknown);
        d.memory.swap_free = 9;
        server(&d, "The server is out of memory");
        d.memory.swap_total = 0;
        d.oom_kills.slice = 5;
        server(&d, "The server is out of memory");
    }

    #[test]
    fn a_leaking_release_can_exhaust_the_server() {
        let mut d = healthy();
        d.memory.mem_available = 1;
        let message = "The new release used more memory than allowed";
        d.web.result = "oom-kill".into();
        app(&d, message);
        d.web.result = "success".into();
        d.oom_kills.web = 1;
        app(&d, message);
        d.oom_kills.web = 0;
        d.workers[0].result = "oom-kill".into();
        app(&d, message);
        d.postgres.active = false;
        server(&d, "PostgreSQL is not running");
    }

    #[test]
    fn only_current_failure_states_count_as_crashes() {
        let mut d = healthy();
        d.web.result = "exit-code".into();
        d.web.n_restarts = 5;
        d.web.exec_main_status = 3;
        assert_eq!(classify(&d), Cause::Unknown);
        for (state, sub_state) in [("activating", "start"), ("deactivating", "stop")] {
            d.web.active_state = state.into();
            d.web.sub_state = sub_state.into();
            assert_eq!(classify(&d), Cause::Unknown);
            d.web.sub_state = "auto-restart".into();
            app(&d, "The new release crashed on start (exit status 3)");
        }
        d.web.active_state = "inactive".into();
        d.web.sub_state = "dead".into();
        app(&d, "The new release crashed on start (exit status 3)");
        d.web.result = "success".into();
        assert_eq!(classify(&d), Cause::Unknown);
    }

    #[test]
    fn failed_workers_report_signals_and_omit_zero_statuses() {
        let mut d = healthy();
        d.workers[0].active_state = "failed".into();
        d.workers[0].sub_state = "failed".into();
        for result in ["exit-code", "signal", "core-dump"] {
            d.workers[0].result = result.into();
            app(&d, "The new release crashed on start");
        }
        d.workers[0].exec_main_status = 9;
        for result in ["signal", "core-dump"] {
            d.workers[0].result = result.into();
            app(&d, "The new release was killed by signal 9");
        }
    }

    #[test]
    fn health_path_advice_only_applies_when_no_other_finding_explains_the_failure() {
        for status in [301, 401, 404] {
            let mut cause = Cause::Unknown;
            cause.add_health_response(HealthTarget::App, "/ready", Some(status));
            assert_eq!(cause.findings()[0].message, format!("/ready answered {status}"));
        }
        let mut cause = Cause::Unknown;
        cause.add_health_response(HealthTarget::App, "/ready", Some(200));
        assert_eq!(cause, Cause::Unknown);
        cause.add_health_response(HealthTarget::App, "/ready", Some(503));
        cause.add_health_response(HealthTarget::App, "/ready", Some(404));
        assert_eq!(cause.findings().len(), 1);
        assert_eq!(cause.findings()[0].message, "The new release answered 5xx");
    }

    #[test]
    fn a_non_200_success_from_the_app_names_the_health_path() {
        for status in [201, 204, 299] {
            let mut cause = Cause::Unknown;
            cause.add_health_response(HealthTarget::App, "/ready", Some(status));
            let [finding] = cause.findings() else {
                panic!("expected one finding for {status}: {cause:?}");
            };
            assert_eq!(finding.message, format!("/ready answered {status}"));
            assert!(finding.action.contains("200"), "{finding:?}");
        }
    }

    /// The app answered at first and crashed then. That explains the public address, and the proxy does not.
    #[test]
    fn a_crash_says_more_than_the_public_address() {
        let mut d = healthy();
        d.web.active_state = "failed".into();
        d.web.sub_state = "failed".into();
        d.web.result = "signal".into();
        d.web.exec_main_status = 11;
        let crashed = classify(&d);
        let mut cause = crashed.clone();
        cause.add_health_response(HealthTarget::PublicAfterApp, "/up", Some(502));
        assert_eq!(cause, crashed);
        assert!(matches!(crashed, Cause::App(_)), "{crashed:?}");
    }
}
