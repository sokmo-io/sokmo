//! PostgreSQL reads listen_addresses only at startup. Check its files even while sites can still connect.

use std::collections::BTreeSet;
use std::net::IpAddr;

use anyhow::{Context, Result, anyhow, ensure};
use sokmo_engine::database::DatabaseKind;

use super::{
    Grant, LISTENER, active, addresses, check_tls, install_tls, listen, postgres, public, query, query_for, registry,
    valid_endpoint, version,
};
use crate::host::Host;

struct Listeners {
    saved: String,
    missing: BTreeSet<IpAddr>,
}

fn grants(host: &impl Host) -> Result<Vec<Grant>> {
    registry(host).map_err(|_| anyhow!("Could not read the database registry. Check databases.json."))
}

fn read(host: &impl Host, grants: &[Grant]) -> Result<Option<Listeners>> {
    let mut missing: BTreeSet<_> = active(grants, DatabaseKind::Postgresql).map(|g| g.address).collect();
    if missing.is_empty() {
        return Ok(None);
    }
    let saved = query_for(host, "5", "postgres", NEXT_ADDRESSES)
        .map_err(|_| anyhow!("Could not ask PostgreSQL for its settings. Check that it is running."))?;
    ensure!(!saved.is_empty(), "{UNREADABLE}");
    let saved = saved.trim();
    let there = listen::of_this_server(host)
        .map_err(|_| anyhow!("Could not read the network addresses. Check the network interfaces."))?;
    missing.retain(|ip| there.contains(ip));
    if !saved.is_empty() {
        for entry in saved.split(',') {
            covered(entry.trim(), &mut missing)?;
        }
    }
    Ok(Some(Listeners {
        saved: saved.into(),
        missing,
    }))
}

fn covered(entry: &str, missing: &mut BTreeSet<IpAddr>) -> Result<()> {
    match entry.parse::<IpAddr>() {
        Ok(ip) if ip.is_unspecified() => missing.retain(|other| other.is_ipv4() != ip.is_ipv4()),
        Ok(ip) => {
            missing.remove(&ip);
        }
        Err(_) if entry == "*" => missing.clear(),
        Err(_) => ensure!(
            !entry.is_empty() && entry.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b)),
            "Could not read a PostgreSQL listener. Check listen_addresses."
        ),
    }
    Ok(())
}

/// The panel retries configure hourly only while there is a tuning warning.
pub fn listener_problem(host: &impl Host) -> Option<String> {
    match grants(host).and_then(|grants| read(host, &grants)) {
        Ok(Some(list)) if !list.missing.is_empty() => Some(
            "After its next restart, PostgreSQL would not accept some sites on other servers, because its settings \
             lack an address of this server. Sokmo tries to put it back every hour."
                .into(),
        ),
        Err(error) => Some(format!("PostgreSQL addresses: {error}")),
        _ => None,
    }
}

/// Puts back what the next start of PostgreSQL would miss.
pub fn keep_listening(host: &impl Host) -> Result<()> {
    let grants = grants(host)?;
    match read(host, &grants)? {
        Some(list) if !list.missing.is_empty() => {
            let public = public(&grants, DatabaseKind::Postgresql).collect();
            restore(host, &version(host)?, &list, &public)
        }
        _ => Ok(()),
    }
}

/// A step of its own: a mistake in some other setting must not let the certificate expire.
pub fn renew_certificate(host: &impl Host) -> Result<()> {
    let public: BTreeSet<_> = public(&grants(host)?, DatabaseKind::Postgresql).collect();
    let Some(address) = public.first() else {
        return Ok(());
    };
    let names = public.iter().map(ToString::to_string).collect::<Vec<_>>();
    renew(host, &version(host)?, &names, *address)
}

/// The list that runs, if `next` differs only in its order or spaces. PostgreSQL compares the text, so any
/// other spelling would ask for a restart that changes nothing.
fn as_it_runs(host: &impl Host, next: String) -> Result<String> {
    let entries = |list: &str| {
        let mut entries: Vec<_> = list.split(',').map(|entry| entry.trim().to_owned()).collect();
        entries.sort_unstable();
        entries
    };
    let running = query_for(host, "5", "postgres", "SHOW listen_addresses;")?;
    let running = running.trim_end_matches('\n');
    Ok(if entries(running) == entries(&next) {
        running.to_owned()
    } else {
        next
    })
}

fn restore(host: &impl Host, v: &str, list: &Listeners, public: &BTreeSet<IpAddr>) -> Result<()> {
    let mut next = list.saved.clone();
    for address in &list.missing {
        if !next.is_empty() {
            next.push(',');
        }
        next.push_str(&address.to_string());
    }
    let next = as_it_runs(host, next)
        .map_err(|_| anyhow!("Could not ask PostgreSQL for its settings. Check that it is running."))?;
    if let Some(public) = public.intersection(&list.missing).next() {
        host.save(LISTENER, public.to_string().as_bytes())?;
    }
    // Only validated host names, IP addresses and wildcards can reach this statement.
    let sql = format!("ALTER SYSTEM SET listen_addresses = '{next}';");
    query_for(host, "5", "postgres", &sql).map_err(|_| {
        anyhow!("Could not save the PostgreSQL addresses. Check postgresql.auto.conf and allow_alter_system.")
    })?;
    host.exec("/usr/bin/pg_ctlcluster", &[v, "main", "reload"])
        .context("Could not reload PostgreSQL. Check its log.")?;
    Ok(())
}

fn renew(host: &impl Host, v: &str, names: &[String], address: IpAddr) -> Result<()> {
    let (_, changed) = install_tls(host, v, names)?;
    if changed {
        host.exec("/usr/bin/pg_ctlcluster", &[v, "main", "reload"])?;
    }
    check_tls(host, v, address)
}

/// Whether PostgreSQL has this address in its settings.
pub(crate) fn listens(host: &impl Host, address: IpAddr) -> Result<bool> {
    let listen = query(host, "postgres", "SHOW listen_addresses;")?;
    Ok(listen
        .trim()
        .split(',')
        .any(|one| one.trim() == "*" || one.trim().parse() == Ok(address)))
}

/// Adds the addresses that active sites use, because the files can lack some while PostgreSQL still has them.
fn keep_used(host: &impl Host, next: &mut Vec<String>) -> Result<()> {
    for one in addresses(host, DatabaseKind::Postgresql)? {
        let one = one.to_string();
        if !next.contains(&one) {
            next.push(one);
        }
    }
    Ok(())
}

/// Read the files once, in PostgreSQL's order, including postgresql.auto.conf last. No row when a mistake
/// hides a part of them: a partial list must never replace the real one. A setting that waits for a restart
/// has an error there too, but its name with it. A row without a source file is about the main file, which
/// PostgreSQL could not read, or about a removed setting, for which the boot value counts.
pub(super) const NEXT_ADDRESSES: &str = "WITH files AS MATERIALIZED (SELECT * FROM pg_file_settings)
    SELECT coalesce((SELECT setting FROM files WHERE lower(name) = 'listen_addresses'
        ORDER BY seqno DESC LIMIT 1), boot_val)
    FROM pg_settings WHERE name = 'listen_addresses'
    AND NOT EXISTS (SELECT FROM files WHERE name IS NULL
        AND (sourcefile IS NOT NULL OR error IS NULL OR error NOT LIKE 'parameter \"%'));";

const UNREADABLE: &str = "Could not read the PostgreSQL settings. Check the configuration files.";

pub(super) fn listeners(host: &impl Host, sql: &str) -> Result<Vec<String>> {
    let listen = query(host, "postgres", sql)?;
    ensure!(!listen.is_empty(), "{UNREADABLE}");
    let parts = listen.trim().split(',').map(str::trim);
    parts
        .map(|part| {
            if part != "localhost" {
                let ip = part.parse::<IpAddr>().context("Unexpected PostgreSQL listener")?;
                ensure!(ip.is_loopback() || valid_endpoint(ip), "Invalid PostgreSQL listener");
            }
            Ok(part.to_owned())
        })
        .collect()
}

pub(crate) fn public_listener(host: &impl Host, address: IpAddr) -> Result<String> {
    let now = listeners(host, "SHOW listen_addresses;")?;
    let mut next = listeners(host, NEXT_ADDRESSES)?;
    let mut names = vec![address.to_string()];
    for ip in now.iter().filter_map(|part| part.parse::<IpAddr>().ok()) {
        if !ip.is_loopback() && ip != address {
            names.push(ip.to_string());
        }
    }
    let bound = now.contains(&address.to_string());
    let v = version(host)?;
    let (ca, changed) = install_tls(host, &v, &names)?;
    let had = next.len();
    let absent = !next.contains(&address.to_string());
    keep_used(host, &mut next)?;
    if absent {
        host.save(LISTENER, address.to_string().as_bytes())?;
        if !next.contains(&address.to_string()) {
            next.push(address.to_string());
        }
    }
    let missing = next.len() > had;
    if missing {
        postgres(
            host,
            &format!("ALTER SYSTEM SET listen_addresses = '{}';", next.join(",")),
        )?;
    }
    // It only restarts for a setting that it has read.
    if missing || changed || !bound {
        host.exec("/usr/bin/pg_ctlcluster", &[&v, "main", "reload"])?;
    }
    ensure!(
        bound,
        "Restart PostgreSQL on the database server to bind its public address, then try again."
    );
    check_tls(host, &v, address)?;
    Ok(ca)
}

pub(super) fn remove_listener(host: &impl Host, address: IpAddr) -> Result<()> {
    if host.config(LISTENER)?.as_deref() != Some(&address.to_string()) {
        return Ok(());
    }
    let mut keep = listeners(host, NEXT_ADDRESSES)?;
    keep.retain(|one| *one != address.to_string());
    ensure!(keep.iter().any(|one| one == "localhost"), "Unexpected listener");
    keep_used(host, &mut keep)?;
    postgres(
        host,
        &format!("ALTER SYSTEM SET listen_addresses = '{}';", keep.join(",")),
    )?;
    host.exec("/usr/bin/pg_ctlcluster", &[&version(host)?, "main", "reload"])?;
    host.save(LISTENER, format!("retiring {address}").as_bytes())
}
