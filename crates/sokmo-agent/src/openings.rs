//! An open port for the test of two servers: the app server connects once, and nobody can sign in by it.
//! It is the port of a database program, or one where the server hands over a word.
//!
//! The panel closes it again. One that nobody closes ends by itself: the list is on the disk with the time
//! of each end, and a timer looks at it every minute for as long as there is one. The timer is enabled, so
//! it also runs after a restart of the server, where the firewall still has its rule.

use std::net::IpAddr;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::agent::{PROOF_PORTS, PROOF_WAIT};
use sokmo_engine::database::DatabaseKind;

use crate::SYSTEMCTL;
use crate::database::{listen, other};
use crate::host::Host;
use crate::remote_db::{self, firewall};
use crate::system::loading;

const STATE: &str = "/var/lib/sokmo/openings.json";
/// How long one stays open, in seconds.
const LIFE: u64 = 600;

const SERVICE_PATH: &str = "/etc/systemd/system/sokmo-openings.service";
const SERVICE: &str = "# Managed by the sokmo-agent package.
[Unit]
Description=Close a database port that was open for a test

[Service]
Type=oneshot
ExecStart=/usr/sbin/sokmo-agent db expire
StandardInput=null
TimeoutStartSec=5min
";
const TIMER_NAME: &str = "sokmo-openings.timer";
const TIMER_PATH: &str = "/etc/systemd/system/sokmo-openings.timer";
const TIMER: &str = "# Managed by the sokmo-agent package.
[Unit]
Description=Look every minute whether a database port is open for too long

[Timer]
OnActiveSec=1min
OnUnitActiveSec=1min
AccuracySec=5s

[Install]
WantedBy=timers.target
";

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Door {
    #[serde(rename = "kind")]
    Program(DatabaseKind),
    #[serde(rename = "port")]
    Word(u16),
}

#[derive(Serialize, Deserialize)]
struct Opening {
    #[serde(flatten)]
    door: Door,
    source: IpAddr,
    address: IpAddr,
    /// In seconds since 1970.
    until: u64,
}

fn load(host: &impl Host) -> Result<Vec<Opening>> {
    let text = host.config(STATE)?;
    serde_json::from_str(text.as_deref().unwrap_or("[]")).context("Unreadable openings.json")
}

fn save(host: &impl Host, openings: &[Opening]) -> Result<()> {
    host.save(STATE, &serde_json::to_vec(openings)?)
}

impl Opening {
    fn is(&self, door: Door, source: IpAddr, address: IpAddr) -> bool {
        (self.door, self.source, self.address) == (door, source, address)
    }

    fn rule(&self, host: &impl Host, allow: bool) -> Result<()> {
        match self.door {
            Door::Program(kind) => firewall(host, kind, self.source, allow),
            Door::Word(port) => remote_db::allow(host, port, "Test", self.source, allow),
        }
    }

    /// Whether a site comes the same way.
    fn used(&self, host: &impl Host) -> Result<bool> {
        match self.door {
            Door::Program(kind) => remote_db::comes_from(host, kind, self.source),
            Door::Word(_) => Ok(false),
        }
    }
}

/// Lets one address reach the port of a program, after the same checks as for a site.
pub fn open(
    host: &impl Host,
    kind: DatabaseKind,
    source: IpAddr,
    address: IpAddr,
    public: bool,
    now: u64,
) -> Result<()> {
    remote_db::check_endpoints(source, address, public)?;
    ensure!(
        kind == DatabaseKind::Postgresql || other(host)? == Some(kind),
        "This server has no {} from Sokmo",
        kind.name()
    );
    ensure!(
        listen::of_this_server(host)?.contains(&address),
        "The database server does not have this address itself."
    );
    remote_db::check_firewall(host)?;
    if kind != DatabaseKind::Postgresql {
        listen::open(host, kind, address, public)?;
    } else if public || !remote_db::listens(host, address)? {
        // A private address can come later than PostgreSQL.
        remote_db::public_listener(host, address)?;
    }

    start(
        host,
        Opening {
            door: Door::Program(kind),
            source,
            address,
            until: now + LIFE,
        },
    )
}

/// Waits on a private address of this server until the app server has fetched the word there.
pub fn prove(host: &impl Host, source: IpAddr, address: IpAddr, port: u16, word: &str, now: u64) -> Result<()> {
    remote_db::check_endpoints(source, address, false)?;
    ensure!(
        PROOF_PORTS.contains(&port) && word.len() == 32 && word.bytes().all(|b| b.is_ascii_alphanumeric()),
        "Invalid database request"
    );
    ensure!(
        listen::of_this_server(host)?.contains(&address),
        "The database server does not have this address itself."
    );
    remote_db::check_firewall(host)?;
    let door = Door::Word(port);
    let opening = Opening {
        door,
        source,
        address,
        until: now + LIFE,
    };
    let fetched = start(host, opening).and_then(|()| host.hand_over(address, port, source, word, PROOF_WAIT));
    remove(host, |one| one.is(door, source, address))?;
    ensure!(fetched?, "The app server did not come over the private network.");
    Ok(())
}

fn start(host: &impl Host, opening: Opening) -> Result<()> {
    let mut openings = load(host)?;
    openings.retain(|one| !one.is(opening.door, opening.source, opening.address));
    openings.push(opening);
    // Before the rule, so nothing is ever open without an end.
    save(host, &openings)?;
    watch(host)?;
    openings.last().context("Missing opening")?.rule(host, true)
}

/// Turns on the timer that ends what nobody closes.
fn watch(host: &impl Host) -> Result<()> {
    let files = [(SERVICE_PATH, Some(SERVICE)), (TIMER_PATH, Some(TIMER))];
    let mark = loading::timer_mark(TIMER_NAME);
    let Some(pending) = loading::reload(host, &mark, files)? else {
        return crate::system::turn_on(host, TIMER_NAME);
    };
    host.exec(SYSTEMCTL, &["enable", "--now", TIMER_NAME])?;
    pending.finish(host)
}

/// A purge of the package takes the timer away, and the list and the rule in the firewall stay.
pub fn configure(host: &impl Host) -> Result<()> {
    if load(host)?.is_empty() {
        return Ok(());
    }
    watch(host)
}

/// Takes the rule away, unless a site comes the same way. The program keeps listening: a site often comes
/// next, and would need another restart.
pub fn close(host: &impl Host, kind: DatabaseKind, source: IpAddr, address: IpAddr) -> Result<()> {
    remove(host, |one| one.is(Door::Program(kind), source, address))
}

/// Closes what nobody closed in time.
pub fn expire(host: &impl Host, now: u64) -> Result<()> {
    // With a clock that was set back, one would stay open for longer.
    remove(host, |one| one.until <= now || one.until > now + LIFE)
}

fn remove(host: &impl Host, ends: impl Fn(&Opening) -> bool) -> Result<()> {
    let (ended, left): (Vec<_>, Vec<_>) = load(host)?.into_iter().partition(ends);
    for (at, one) in ended.iter().enumerate() {
        // The firewall has one rule for a source and a program, whatever address it comes to.
        let same = |other: &Opening| (other.door, other.source) == (one.door, one.source);
        let again = ended[..at].iter().any(same);
        if !again && !left.iter().any(same) && !one.used(host)? {
            one.rule(host, false)?;
        }
    }
    // Only now: a rule that did not go is tried again in a minute.
    if !ended.is_empty() {
        save(host, &left)?;
    }
    if left.is_empty() && host.exists(TIMER_PATH)? {
        host.exec(SYSTEMCTL, &["disable", "--now", TIMER_NAME])?;
    }
    Ok(())
}
