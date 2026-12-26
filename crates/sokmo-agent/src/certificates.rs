//! `certificates why`: why names have no certificate yet. It only reads, and takes no lock.
//!
//! With Nginx, `sokmo-certificates` keeps a small file for each such name. Caddy keeps nothing but its log, so
//! there the last lines of the journal say it.

use std::cmp::Reverse;

use anyhow::{Result, bail, ensure};
use serde::Deserialize;
use sokmo_engine::WebServer;
use sokmo_engine::certificate::{MOST_NAMES, NGINX_STATE, NoCertificate, STATE_LIMIT};
use sokmo_engine::target::validate_domain;

use crate::host::Host;
use crate::look::Entry;
use crate::{JOURNALCTL, system};

/// Seconds for the search in the journal.
const LIMIT: &str = "5";
/// Caddy waits at most six hours between two tries.
const SINCE: &str = "--since=-12h";
const LINES: &str = "1000";

pub fn execute(host: &impl Host, args: &[&str], data: &[u8]) -> Result<()> {
    let ["why"] = args else { bail!("Unknown operation") };
    host.check_directory("/var/lib/sokmo")?;
    crate::say(&why(host, &serde_json::from_slice::<Vec<String>>(data)?)?)
}

pub fn why(host: &impl Host, names: &[String]) -> Result<Vec<NoCertificate>> {
    ensure!(names.len() <= MOST_NAMES, "Too many names");
    for name in names {
        validate_domain(name)?;
    }
    match system::web_server(host)? {
        _ if names.is_empty() => Ok(Vec::new()),
        WebServer::Nginx => Ok(names.iter().filter_map(|name| from_state(host, name)).collect()),
        WebServer::Caddy => from_log(host, names),
    }
}

fn from_state(host: &impl Host, name: &str) -> Option<NoCertificate> {
    // One name with a damaged file says nothing about the others.
    // One byte more than a good file has shows that it is too long.
    let text = host
        .config_start(&format!("{NGINX_STATE}/{name}"), STATE_LIMIT as u64 + 1)
        .ok()??;
    NoCertificate::from_state(name, &text)
}

/// What the part of Caddy that gets certificates logs. The names of the fields are those of certmagic.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Line {
    logger: String,
    msg: String,
    identifier: String,
    issuer: String,
    error: String,
    /// Seconds.
    retrying_in: f64,
}

const FAILED: &str = "could not get certificate from issuer";
const WAITS: &str = "will retry";
const GAVE_UP: &str = "final attempt; giving up";
const DONE: &str = "certificate obtained successfully";

fn from_log(host: &impl Host, names: &[String]) -> Result<Vec<NoCertificate>> {
    // Names have no other sign that means something in a pattern.
    let any = names.join("|").replace('.', "\\.");
    let grep = format!("--grep=\"({FAILED}|{WAITS}|{GAVE_UP}|{DONE})\".*({any})");
    let args = [
        LIMIT,
        JOURNALCTL,
        "--no-pager",
        "--quiet",
        "-o",
        "json",
        "--output-fields=MESSAGE",
        "-n",
        LINES,
        SINCE,
        &grep,
        "--case-sensitive=yes",
        "_SYSTEMD_UNIT=caddy.service",
    ];
    // 1: no line has any of them.
    let output = host.run("/usr/bin/timeout", &args, &[], &[0, 1])?;
    let mut lines: Vec<(i64, Line)> = output
        .lines()
        .filter_map(|line| {
            let (at, message) = Entry::read(line)?;
            // An app or a visitor can write such words too, but never as this part of Caddy.
            let line: Line = serde_json::from_str(&message).ok()?;
            line.logger.starts_with("tls.").then_some((at, line))
        })
        .collect();
    // With a pattern, journalctl gives the newest first. Two lines of one second keep that order.
    lines.sort_by_key(|(at, _)| Reverse(*at));
    Ok(names.iter().filter_map(|name| last_try(name, &lines)).collect())
}

/// Reads backwards to the newest try. In it Caddy asks Let's Encrypt first, and then maybe another authority.
fn last_try(name: &str, lines: &[(i64, Line)]) -> Option<NoCertificate> {
    let own = format!("[{name}] ");
    let (mut next, mut gave_up) = (None, false);
    let mut found: Option<NoCertificate> = None;
    for (at, line) in lines {
        match &*line.msg {
            DONE if line.identifier == name => break,
            // The line that ends a try.
            WAITS | GAVE_UP if line.error.starts_with(&own) => {
                if found.is_some() {
                    break;
                }
                let seconds = line.retrying_in.clamp(0.0, 86_400.0);
                next = (line.msg == WAITS && seconds > 0.0).then_some(at + seconds as i64);
                gave_up = line.msg == GAVE_UP;
            }
            FAILED if line.identifier == name => {
                let failure = NoCertificate {
                    name: name.to_owned(),
                    tried: Some(*at),
                    next,
                    gave_up,
                    ..NoCertificate::default()
                }
                .with_logged(&line.error, &line.issuer);
                if failure.authority.is_none() {
                    return Some(failure);
                }
                found.get_or_insert(failure);
            }
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod tests;
