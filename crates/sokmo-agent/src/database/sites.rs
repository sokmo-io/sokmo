//! The databases of sites in MySQL and MariaDB, with the statements of `sokmo_engine::mysql`. Every operation asks
//! first whose the name is. The callers hold the lock for sites, so nothing changes between the two.

use anyhow::{Context, Result, bail, ensure};
use sokmo_engine::agent::DatabaseIdentity;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::failures::{Ask, read_mysql};
use sokmo_engine::mysql::{
    Found, columns_sql, connections_sql, create_sql, drop_sql, facts_sql, find_sql, lock_sql, queue_sql, read_facts,
    read_queue, reasons_sql, sizes_sql,
};
use std::net::IpAddr;

use super::{SIZES, ask, ask_as, ask_for, other};
use crate::host::Host;

/// How often it looks for connections that are still there.
const TRIES: u32 = 100;
/// A report never waits longer, in seconds.
const REPORT: &str = "12";

fn find(host: &impl Host, site: &DatabaseIdentity, seconds: &str) -> Result<Found> {
    let program = site.kind.name();
    ensure!(
        other(host)? == Some(site.kind),
        "This server has no {program} from Sokmo"
    );
    let sql = find_sql(site.kind, &site.name).map_err(anyhow::Error::msg)?;
    let answer = ask_for(host, &sql, seconds).with_context(|| format!("{program} does not answer"))?;
    Ok(Found::read(&answer, &site.owner))
}

fn own(host: &impl Host, site: &DatabaseIdentity) -> Result<Vec<String>> {
    match find(host, site, "60")? {
        Found::Nothing => Ok(Vec::new()),
        Found::Own(hosts) => Ok(hosts),
        Found::Foreign => bail!(
            "{} already has a database or a user {} that is not of this site.",
            site.kind.name(),
            site.name
        ),
    }
}

/// Refuses a name that is in use, also one with the mark of this site: nothing here knows about it.
pub fn unused(host: &impl Host, site: &DatabaseIdentity) -> Result<()> {
    ensure!(
        own(host, site)?.is_empty(),
        "{} already has a user {}.",
        site.kind.name(),
        site.name
    );
    Ok(())
}

/// Refuses only what belongs to somebody else.
pub fn available(host: &impl Host, site: &DatabaseIdentity) -> Result<()> {
    own(host, site).map(drop)
}

/// Makes it, goes on where a run before was cut off, or gives the app another password.
pub fn create(
    host: &impl Host,
    site: &DatabaseIdentity,
    password: &str,
    source: IpAddr,
    encrypted: bool,
) -> Result<()> {
    let sql = creation(host, site, password, source, encrypted)?;
    ask(host, &sql).with_context(|| format!("{} did not make the database", site.kind.name()))?;
    Ok(())
}

pub fn creation(
    host: &impl Host,
    site: &DatabaseIdentity,
    password: &str,
    source: IpAddr,
    encrypted: bool,
) -> Result<String> {
    let hosts = own(host, site)?;
    create_sql(site.kind, &site.name, password, &site.owner, source, encrypted, &hosts).map_err(anyhow::Error::msg)
}

/// Lets nobody in any more, and removes the data only when a person chose that.
pub fn revoke(host: &impl Host, site: &DatabaseIdentity, drop_database: bool) -> Result<()> {
    let hosts = own(host, site)?;
    if hosts.is_empty() {
        return Ok(());
    }
    let refused = || format!("{} did not close the database", site.kind.name());
    ask(host, &lock_sql(&site.name, &hosts).map_err(anyhow::Error::msg)?).with_context(refused)?;
    let sql = connections_sql(&site.name).map_err(anyhow::Error::msg)?;
    disconnect(host, site.kind, &sql)?;
    if drop_database {
        let sql = drop_sql(&site.name, &hosts).map_err(anyhow::Error::msg)?;
        ask(host, &sql).with_context(|| format!("{} did not remove the database", site.kind.name()))?;
    }
    Ok(())
}

/// Closes the connections that `sql` finds. One stays open after its account is locked or gone.
pub fn disconnect(host: &impl Host, program: DatabaseKind, sql: &str) -> Result<()> {
    disconnect_with(host, program, sql, |sql| ask(host, sql))
}

pub fn disconnect_with(
    host: &impl Host,
    program: DatabaseKind,
    sql: &str,
    ask: impl Fn(&str) -> Result<String>,
) -> Result<()> {
    for _ in 0..TRIES {
        let open = ask(sql)?;
        if open.trim().is_empty() {
            return Ok(());
        }
        for id in open.split_whitespace() {
            let id: u64 = id.parse().context("Unexpected connection")?;
            // It can end by itself before this.
            let _ = ask(&format!("KILL {id};"));
        }
        std::thread::sleep(host.session_poll_interval());
    }
    bail!("{} still has open connections", program.name())
}

/// A failed check must leave any clean-up request open, even after the site is removed.
pub fn owns_for_job(host: &impl Host, site: &DatabaseIdentity) -> Result<bool> {
    Ok(matches!(find(host, site, super::BUSY)?, Found::Own(_)))
}

/// Refuses everything that does not have the mark of this site.
pub fn known(host: &impl Host, site: &DatabaseIdentity) -> Result<()> {
    ensure!(matches!(find(host, site, "60")?, Found::Own(_)), "Unknown database");
    Ok(())
}

/// What the panel wants to know about the database of a site.
#[derive(Clone, Copy)]
pub enum Look {
    /// Its size and its tables.
    Facts,
    /// The jobs in each queue, and the latest failures.
    Queue,
    /// The failed jobs, for their reasons.
    Failures(Ask),
}

/// The answer in lines that the panel can read. It takes no lock, because a deploy must not wait for it.
pub fn report(host: &impl Host, site: &DatabaseIdentity, look: Look) -> Result<String> {
    known(host, site)?;
    let run = |user: &str, sql: Result<String, &'static str>| {
        ask_as(host, user, &sql.map_err(anyhow::Error::msg)?, REPORT, &["--raw"])
    };
    // What is in the tables is read with the rights of the site.
    let from_tables = |sql: &dyn Fn(&str) -> Result<Option<String>, &'static str>| {
        let sql = sql(&run("root", columns_sql(&site.name))?).map_err(anyhow::Error::msg)?;
        sql.map(|sql| run(&site.name, Ok(sql))).transpose()
    };
    let report = match look {
        Look::Facts => read_facts(&run("root", facts_sql(site.kind, &site.name))?),
        Look::Queue => {
            let answer = from_tables(&|columns| queue_sql(site.kind, &site.name, columns))?;
            read_queue(answer.as_deref())
        }
        Look::Failures(ask) => {
            let answer = from_tables(&|columns| reasons_sql(site.kind, &site.name, columns, ask))?;
            read_mysql(answer.as_deref(), ask)
                .map(|answer| serde_json::to_string(&answer))
                .transpose()?
        }
    };
    let report = report.with_context(|| format!("Unexpected answer of {}", site.kind.name()))?;
    // A site can go meanwhile, and the next one get its name. The mark goes after the data, and comes before it.
    known(host, site)?;
    Ok(in_lines(&report))
}

/// The panel puts them together again. It cuts a line that is too long.
fn in_lines(report: &str) -> String {
    let mut lines = String::new();
    for (at, letter) in report.chars().enumerate() {
        if at > 0 && at % 3000 == 0 {
            lines.push('\n');
        }
        lines.push(letter);
    }
    lines.push('\n');
    lines
}

/// The size of every database, one on each line, in the words of PostgreSQL's answer.
pub fn sizes(host: &impl Host, names: &[&str]) -> Result<String> {
    let program = other(host)?.context("This server has no such program")?;
    let sql = sizes_sql(program, names).map_err(anyhow::Error::msg)?;
    Ok(ask_for(host, &sql, SIZES)?.replace('\t', "|"))
}

pub fn local_sizes(host: &impl Host) -> Result<String> {
    let inventory = crate::registry::inventory(host)?;
    let names: Vec<_> = inventory
        .records
        .into_iter()
        .map(|record| record.site)
        .filter(|site| site.database_kind != DatabaseKind::Postgresql)
        .map(|site| site.database_name())
        .collect();
    let mut answer = String::new();
    if !names.is_empty() {
        answer = sizes(host, &names.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    if !inventory.errors.is_empty() {
        // Older panels take only lines of name|bytes.
        if !answer.is_empty() && !answer.ends_with('\n') {
            answer.push('\n');
        }
        answer.push_str(&serde_json::json!({ "record_errors": inventory.errors }).to_string());
        answer.push('\n');
    }
    Ok(answer)
}
