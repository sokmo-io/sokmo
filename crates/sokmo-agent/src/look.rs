//! `site look <id> <health path> <since>`: which part of the way from a visitor to the database works,
//! for a site that is down. It only reads, and takes no lock: a deploy must not wait for it.
//!
//! Each part has a short limit of its own, and one that fails leaves the others alone.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::look::{
    DatabaseAddress, DatabaseLook, ErrorLook, LoginLook, PostgresLook, SiteLook, UnitLook, UnitState, error_in,
};
use sokmo_engine::target::validate_health_path;
use sokmo_engine::{Runtime, SiteTarget};

use crate::fastcgi::Page;
use crate::host::{Host, account};
use crate::registry::{self, Record, validate};
use crate::remote_db::safely;
use crate::{JOURNALCTL, SYSTEMCTL, database, journal_source, release, system};

pub(crate) const ANSWER: Duration = Duration::from_secs(2);
/// As long as the panel waits for the public address: a slow health page is not a broken one.
const HEALTH: Duration = Duration::from_secs(10);
const TIMEOUT: &str = "/usr/bin/timeout";
const RUNUSER: &str = "/usr/sbin/runuser";
/// Errors that are read. A site that fails on every visit can write thousands.
const ERRORS: usize = 2000;
/// Longer than any line that the panel shows. It hides the secrets first and cuts after that.
const LINE: usize = 8 * 1024;
/// For journalctl, to leave out the thousands of lines of a trace. [`error_in`] decides. Plain words only.
const MAYBE_ERROR: &str = "ERROR|CRITICAL|ALERT|EMERGENCY|FATAL|PANIC|Fatal error|fatal error|Parse error|panic|\
     \"error\"|\"critical\"|\"alert\"|\"emergency\"|\"fatal\"|\
     \"Error\"|\"Critical\"|\"Alert\"|\"Emergency\"|\"Fatal\"|\"Panic\"";

pub fn look(host: &impl Host, records: &[Record], id: u64, path: &str, since: i64) -> Result<SiteLook> {
    ensure!(since > 0, "Expected a time");
    let (record, site) = find(host, records, id, path)?;

    let (web_server, app) = units(host, &site).unwrap_or_default();
    let error = newest_error(host, &site, record.uid, since);
    Ok(SiteLook {
        web_server,
        app,
        answer: answer(host, &site, path, app),
        postgres: (record.site.database_kind == DatabaseKind::Postgresql)
            .then(|| postgres(host).ok().flatten())
            .flatten(),
        database: beside(host, record.site.database_kind),
        login: login(host, &site).ok().flatten(),
        log_read: error.is_ok(),
        log_cut: matches!(error, Ok((None, true))),
        error: error.ok().and_then(|(error, _)| error),
    })
}

fn find<'a>(host: &impl Host, records: &'a [Record], id: u64, path: &str) -> Result<(&'a Record, SiteTarget)> {
    validate_health_path(path)?;
    ensure!(!host.exists(&registry::removing(id))?, "Site removal in progress");
    let record = records.iter().find(|r| r.site.id == id).context("Unregistered site")?;
    // The managed files are not checked: a missing one is a reason to look, not to refuse.
    let site = validate(&record.site, records, registry::panel_port()?)?;
    account(host, &site.user, Some(record.uid), None, false)?;
    Ok((record, site))
}

/// `site answer <id> <health path>`: the status that the app gives by itself, for a deploy that just
/// restarted it. `0` without an answer.
pub fn health(host: &impl Host, records: &[Record], id: u64, path: &str) -> Result<u16> {
    let (_, site) = find(host, records, id, path)?;
    ask_for(host, &site, path, HEALTH).context("This site has no release")
}

fn units(host: &impl Host, site: &SiteTarget) -> Result<(Option<UnitLook>, Option<UnitLook>)> {
    let web_server = system::web_server(host).ok().map(|server| server.unit());
    let app = site.web_unit();
    let mut args = vec![
        "show",
        "--timestamp=unix",
        "-p",
        "Id,ActiveState,StateChangeTimestamp",
        "--",
        &app,
    ];
    args.extend(web_server);
    let shown = host.exec(SYSTEMCTL, &args)?;
    let mut blocks = shown.trim().split("\n\n").map(unit);
    let app = blocks.next().flatten();
    Ok((blocks.next().flatten(), app))
}

pub fn unit(block: &str) -> Option<UnitLook> {
    let field = |key: &str| block.lines().find_map(|line| line.strip_prefix(key));
    Some(UnitLook {
        state: UnitState::from_active_state(field("ActiveState=")?)?,
        since: field("StateChangeTimestamp=@").and_then(|time| time.parse().ok()),
    })
}

/// `Some(0)` when it gives no answer, and `None` when it was not asked.
fn answer(host: &impl Host, site: &SiteTarget, path: &str, app: Option<UnitLook>) -> Option<u16> {
    match app?.state {
        UnitState::Running => ask(host, site, path),
        // A request to the socket of a PHP site would start it, and this only reads.
        _ => Some(0),
    }
}

/// Asks a site on its own socket or port. `Some(0)` when it gives no answer, and `None` when a PHP site
/// has no release.
pub fn ask(host: &impl Host, site: &SiteTarget, path: &str) -> Option<u16> {
    ask_for(host, site, path, ANSWER)
}

fn ask_for(host: &impl Host, site: &SiteTarget, path: &str, limit: Duration) -> Option<u16> {
    if site.php.is_none() {
        return Some(host.web_page(site.port, &site.domain, path, limit).unwrap_or(0));
    }
    let folder = release::live(host, site).ok()??;
    let page = Page {
        domain: &site.domain,
        path,
        release: &format!("{}/releases/{folder}", site.base_dir),
    };
    let socket = format!("/run/{}-web.sock", site.slug());
    Some(host.page(&socket, None, &page, limit).unwrap_or(0))
}

/// The status of a page on a port of this server, as the web server would ask for it.
pub fn web_page(port: u16, domain: &str, path: &str, limit: Duration) -> Result<u16> {
    let mut stream = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), limit)?;
    stream.set_write_timeout(Some(limit))?;
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {domain}\r\nUser-Agent: sokmo-agent\r\nAccept: */*\r\n\
         X-Forwarded-For: 127.0.0.1\r\nX-Forwarded-Proto: https\r\nX-Forwarded-Host: {domain}\r\n\
         Connection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes())?;
    let give_up = Instant::now() + limit;
    let mut start = Vec::new();
    let mut part = [0; 64];
    // "HTTP/1.1 500" is all it needs.
    while start.len() < 12 {
        let left = give_up.saturating_duration_since(Instant::now());
        ensure!(!left.is_zero(), "No answer in time");
        stream.set_read_timeout(Some(left))?;
        let read = stream.read(&mut part)?;
        ensure!(read > 0, "The answer was cut off");
        start.extend(&part[..read]);
    }
    let start = String::from_utf8_lossy(&start);
    let (version, status) = start.split_once(' ').context("Not an HTTP answer")?;
    ensure!(version.starts_with("HTTP/1."), "Not an HTTP answer");
    Ok(status.get(..3).context("Not an HTTP answer")?.parse()?)
}

/// The program of a site that has its data on this server, but not in PostgreSQL.
fn beside(host: &impl Host, kind: DatabaseKind) -> Option<DatabaseLook> {
    let program = database::beside(host).ok()??;
    (kind != DatabaseKind::Postgresql && program.kind == kind).then(|| DatabaseLook {
        kind,
        version: program.version,
        runs: program.running,
        connections: program.connections.zip(program.max_connections),
    })
}

fn postgres(host: &impl Host) -> Result<Option<PostgresLook>> {
    if !system::role(host)?.needs("postgresql") {
        return Ok(None);
    }
    let clusters = host.exec("/usr/bin/pg_lsclusters", &["--no-header"])?;
    let Some((version, state)) = clusters.lines().find_map(|line| {
        let fields: Vec<_> = line.split_whitespace().collect();
        match fields[..] {
            [version, "main", "5432", state, ..] => Some((version.parse().ok()?, state.to_owned())),
            _ => None,
        }
    }) else {
        return Ok(None);
    };
    let runs = state.split(',').next() == Some("online");
    let count = || {
        let query = "SELECT count(*), current_setting('max_connections') FROM pg_stat_activity \
                     WHERE backend_type = 'client backend'";
        let args = [
            "2",
            RUNUSER,
            "-u",
            "postgres",
            "--",
            "/usr/bin/psql",
            "-XAtqw",
            "-p",
            "5432",
            "-d",
            &safely("postgres"),
            "-c",
        ];
        let said = host.exec(TIMEOUT, &[&args[..], &[query]].concat()).ok()?;
        let (used, most) = said.trim().split_once('|')?;
        // This question is one of them.
        Some((used.parse::<u32>().ok()?.saturating_sub(1), most.parse().ok()?))
    };
    Ok(Some(PostgresLook {
        version,
        runs,
        connections: runs.then(count).flatten(),
    }))
}

/// How the app signs in, read as the app's own user, who may read these values anyway.
pub fn database_address(host: &impl Host, site: &SiteTarget) -> Result<Option<DatabaseAddress>> {
    let file = format!("{}/shared/.env", site.base_dir);
    let read = ["-u", &*site.user, "--", "/usr/bin/head", "-c", "262144", "--", &*file];
    // The agent cannot tell an app on Rust from one on Go, so the last line counts for both.
    Ok(DatabaseAddress::from_environment(
        &host.exec(RUNUSER, &read)?,
        Runtime::Go,
    ))
}

/// Tries the app's own login, as the app's own user.
fn login(host: &impl Host, site: &SiteTarget) -> Result<Option<LoginLook>> {
    let Some(address) = database_address(host, site)? else {
        return Ok(None);
    };
    let as_site = ["-u", &*site.user, "--"];
    let ask = ["/usr/bin/dash", "-c", address.script()];
    let said = host.run(
        RUNUSER,
        &[&as_site[..], &ask].concat(),
        &address.input(),
        &[0, 1, 2, 3, 124],
    );
    Ok(Some(said.map_or(LoginLook::Unknown, |said| address.read(&said))))
}

/// A line of the journal as JSON.
#[derive(Deserialize)]
pub struct Entry {
    #[serde(rename = "__REALTIME_TIMESTAMP")]
    micros: String,
    #[serde(rename = "MESSAGE")]
    message: serde_json::Value,
}

impl Entry {
    /// When it was written, in Unix seconds, and its text.
    pub fn read(line: &str) -> Option<(i64, String)> {
        let entry: Self = serde_json::from_str(line).ok()?;
        let message = match entry.message {
            serde_json::Value::String(text) => text,
            // journalctl gives a line with colours as bytes.
            bytes => String::from_utf8_lossy(&serde_json::from_value::<Vec<u8>>(bytes).ok()?).into_owned(),
        };
        Some((entry.micros.parse::<i64>().ok()? / 1_000_000, message))
    }
}

/// The error, and whether there was more to search than [`ERRORS`] lines.
fn newest_error(host: &impl Host, site: &SiteTarget, uid: u32, since: i64) -> Result<(Option<ErrorLook>, bool)> {
    let mut source = journal_source(site, uid, "web", None)?;
    // A release that never went live is not why the site is down.
    let trial = format!("_SYSTEMD_UNIT={}", site.trial_unit());
    source.filters.retain(|filter| *filter != trial);
    let since = match registry::began(host, site.id)? {
        Some(began) => since.max(began.try_into()?),
        None => since,
    };
    let (since, most) = (format!("--since=@{since}"), ERRORS.to_string());
    let grep = format!("--grep={MAYBE_ERROR}");
    let mut args = vec![
        "2",
        JOURNALCTL,
        "--no-pager",
        "--quiet",
        "-o",
        "json",
        "--output-fields=MESSAGE",
        "-n",
        &most,
        &since,
        &grep,
        "--case-sensitive=yes",
    ];
    args.extend(source.filters.iter().map(String::as_str));
    // 1: no line has any of the words.
    let output = host.run(TIMEOUT, &args, &[], &[0, 1])?;
    let mut read = 0;
    let mut errors: Vec<(i64, String)> = output
        .lines()
        .inspect(|_| read += 1)
        .filter_map(|line| {
            let (at, message) = Entry::read(line)?;
            Some((at, error_in(&message)?))
        })
        .collect();
    // With a pattern, journalctl gives the newest first.
    errors.sort_by_key(|(at, _)| *at);
    let Some((last, line)) = errors.last().cloned() else {
        return Ok((None, read >= ERRORS));
    };
    let equal = || errors.iter().filter(|(_, other)| *other == line);
    let more = read >= ERRORS;
    let error = ErrorLook {
        count: u32::try_from(equal().count())?,
        more,
        first: equal().map(|(at, _)| *at).next().unwrap_or(last),
        last,
        line: line[..line.floor_char_boundary(LINE)].to_owned(),
    };
    Ok((Some(error), more))
}

#[cfg(test)]
mod tests;
