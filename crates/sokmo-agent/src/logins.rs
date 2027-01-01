//! Logins for people and tools in a site's database. The mark in a role's comment says whose it is, and
//! nothing without that mark is touched.

use std::os::unix::net::UnixDatagram;
use std::time::{Duration, Instant};

use anyhow::{Result, bail, ensure};
use sokmo_engine::agent::{DatabaseIdentity, DatabaseLoginName, NewDatabaseLogin};
use sokmo_engine::database::{
    DatabaseKind, add_login_sql, close_logins_sql, copy_rights_sql, drop_logins_sql, release_logins_sql,
};
use sokmo_engine::restore::is_copy_name;

use crate::host::Host;
use crate::registry::Record;
use crate::remote_db::{UNLOGGED, query, query_for};

/// Before anything asks PostgreSQL about a site that is not there.
pub fn supported(site: &DatabaseIdentity) -> Result<()> {
    ensure!(
        site.kind == DatabaseKind::Postgresql,
        "Sokmo cannot make logins for people in {} yet.",
        site.kind.name()
    );
    Ok(())
}

pub fn execute(host: &impl Host, site: &DatabaseIdentity, records: &[Record], verb: &str, data: &[u8]) -> Result<()> {
    supported(site)?;
    let invalid = |_| anyhow::anyhow!("Invalid database login request");
    match verb {
        "add" => {
            let login: NewDatabaseLogin = serde_json::from_slice(data).map_err(invalid)?;
            // A site reserves its name before its database exists.
            if let Some(other) = records
                .iter()
                .find(|r| r.user == login.name || r.site.database_name() == login.name)
            {
                bail!(
                    "The login name is reserved by site {}. Choose another name.",
                    other.site.id
                );
            }
            add(host, site, &login)
        }
        "remove" => {
            let login: DatabaseLoginName = serde_json::from_slice(data).map_err(invalid)?;
            remove(host, site, Some(&login.name))
        }
        _ => bail!("Unknown database login operation"),
    }
}

pub fn add(host: &impl Host, site: &DatabaseIdentity, login: &NewDatabaseLogin) -> Result<()> {
    let started = Instant::now();
    let sql = add_login_sql(&site.name, &site.owner, &login.name, login.access, &login.password)
        .map_err(anyhow::Error::msg)?;
    query(host, &site.name, &format!("{UNLOGGED}{sql}"))?;
    refresh_copies(host, site, started);
    Ok(())
}

fn refresh_copies(host: &impl Host, site: &DatabaseIdentity, started: Instant) {
    let out_of_time = || started.elapsed() >= Duration::from_secs(20);
    if out_of_time() {
        return;
    }
    let copies = format!("SELECT d.datname {} AND {PREVIEW};", copies(site));
    let Ok(names) = query_for(host, "5", "postgres", &copies) else {
        preview_warning();
        return;
    };
    for copy in names.lines() {
        if out_of_time() {
            break;
        }
        preview(host, site, copy);
    }
}

/// Removes one login of the site, or all of them. Each database that knows a login must forget it
/// first: the site's own, and the copies that a restore left.
pub fn remove(host: &impl Host, site: &DatabaseIdentity, login: Option<&str>) -> Result<()> {
    let DatabaseIdentity { name, owner, .. } = site;
    let close = close_logins_sql(name, owner, login).map_err(anyhow::Error::msg)?;
    let release = release_logins_sql(name, owner, login).map_err(anyhow::Error::msg)?;
    for database in query(host, "postgres", &close)?.lines().map(str::trim) {
        // psql reads a name with other characters as a connection string.
        ensure!(
            !database.is_empty()
                && database
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
            "Unexpected database name"
        );
        query(host, database, &release)?;
    }
    let drop = drop_logins_sql(name, owner, login).map_err(anyhow::Error::msg)?;
    query(host, "postgres", &drop)?;
    Ok(())
}

/// Only a kept restore with a live source gets this setting. A missing database can reappear later.
const PREVIEW: &str = "EXISTS (SELECT FROM pg_db_role_setting s WHERE s.setdatabase = d.oid
    AND s.setrole = 0 AND 'sokmo.preview=on' = ANY(s.setconfig))";

fn copies(site: &DatabaseIdentity) -> String {
    let DatabaseIdentity { name, owner, .. } = site;
    format!(
        "FROM pg_database d JOIN pg_roles r ON r.oid = d.datdba
         WHERE r.rolname = '{name}' AND shobj_description(r.oid, 'pg_authid') = 'sokmo:{owner}' AND {}",
        crate::copies::marked(owner)
    )
}

pub fn copy_guard(site: &DatabaseIdentity, condition: &str) -> String {
    format!(
        "BEGIN;
DO $check$ BEGIN
  IF NOT EXISTS (SELECT {} AND d.datname = current_database() AND {condition} FOR UPDATE OF d) THEN
    RAISE EXCEPTION 'The copy changed. Check the database owner and retry.';
  END IF;
END $check$;",
        copies(site)
    )
}

/// A kept copy is optional. Only the last statement inside the transaction admits people.
pub fn preview(host: &impl Host, site: &DatabaseIdentity, copy: &str) {
    let open = || -> Result<()> {
        ensure!(is_copy_name(copy, &site.name), "Unexpected copy name");
        let rights = copy_rights_sql(&site.name, &site.owner).map_err(anyhow::Error::msg)?;
        let sql = format!(
            r#"SET statement_timeout = '5s';
SET lock_timeout = '500ms';
{}
SET LOCAL ROLE "{}";
{rights}COMMIT;"#,
            copy_guard(site, PREVIEW),
            site.name
        );
        query_for(host, "7", copy, &sql)?;
        Ok(())
    };
    if open().is_err() {
        preview_warning();
    }
}

// Job units discard stderr. Never send PostgreSQL output or customer names to the journal.
fn preview_warning() {
    let message =
        b"<12>sokmo-agent: Could not open a kept database for reading. Check PostgreSQL locks, owners and grants.";
    if let Ok(socket) = UnixDatagram::unbound()
        && socket.set_nonblocking(true).is_ok()
    {
        let _ = socket.send_to(message, "/dev/log");
    }
}

#[test]
fn a_slow_login_leaves_copies_for_the_next_command() {
    struct NoQueries;
    impl Host for NoQueries {
        fn run(&self, _: &str, _: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            panic!("the command has no time left for copies");
        }
    }
    let site = DatabaseIdentity {
        name: "shop".into(),
        owner: "owner-1".into(),
        kind: Default::default(),
    };
    refresh_copies(&NoQueries, &site, Instant::now() - Duration::from_secs(20));
}
