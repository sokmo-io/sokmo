//! Logins for people and tools in a site's database. The mark in a role's comment says whose it is, and
//! nothing without that mark is touched.

use anyhow::{Result, bail, ensure};
use sokmo_engine::agent::{DatabaseIdentity, DatabaseLoginName, NewDatabaseLogin};
use sokmo_engine::database::{
    DatabaseKind, add_login_sql, close_logins_sql, drop_logins_sql, login_rights_sql, release_logins_sql,
};

use crate::host::Host;
use crate::registry::Record;
use crate::remote_db::{UNLOGGED, query};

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
    let sql = add_login_sql(&site.name, &site.owner, &login.name, login.access, &login.password)
        .map_err(anyhow::Error::msg)?;
    query(host, &site.name, &format!("{UNLOGGED}{sql}"))?;
    Ok(())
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

/// Lets the site's logins into a copy that is about to become its database.
pub fn admit(host: &impl Host, site: &DatabaseIdentity, database: &str) -> Result<()> {
    let sql = login_rights_sql(&site.name, &site.owner).map_err(anyhow::Error::msg)?;
    query(host, database, &format!("SET lock_timeout = '10s';\n{sql}"))?;
    Ok(())
}
