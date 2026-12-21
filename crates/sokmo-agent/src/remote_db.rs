use std::net::IpAddr;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::{
    agent::{DatabaseIdentity, RemoteDatabase, private_pair},
    database::{DATABASE, QUEUE, database_sql, is_identifier, ownership_sql, unused_role_sql, valid_owner},
};

use crate::{
    host::Host,
    postgres,
    system::postgres_config::{file, version},
};

const STATE: &str = "/var/lib/sokmo/databases.json";
const LISTENER: &str = "/var/lib/sokmo/public-listener";
const UFW: &str = "/usr/sbin/ufw";
const BEGIN: &str = "# BEGIN Sokmo remote databases";
const END: &str = "# END Sokmo remote databases";

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
enum Access {
    Pending,
    Active,
    Revoking,
    Revoked,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Grant {
    site: DatabaseIdentity,
    source: IpAddr,
    address: IpAddr,
    public: bool,
    access: Access,
}

impl Grant {
    fn validate(&self) -> Result<()> {
        for ip in [self.address, self.source] {
            ensure!(
                !ip.is_loopback() && !ip.is_unspecified() && !ip.is_multicast() && ip.to_canonical() == ip,
                "Invalid database endpoint"
            );
        }
        ensure!(
            self.source != self.address && self.source.is_ipv4() == self.address.is_ipv4(),
            "Incompatible database endpoints"
        );
        ensure!(
            self.public || private_pair(self.source, self.address),
            "Expected private network"
        );
        Ok(())
    }

    fn rule(&self) -> String {
        let kind = if self.public { "hostssl" } else { "host" };
        let bits = if self.source.is_ipv4() { 32 } else { 128 };
        format!(
            "{kind} \"{0}\" \"{0}\" {1}/{bits} scram-sha-256\n",
            self.site.name, self.source
        )
    }
}

pub fn execute(host: &impl Host, data: &[u8]) -> Result<()> {
    let operation: RemoteDatabase =
        serde_json::from_slice(data).map_err(|_| anyhow::anyhow!("Invalid database request"))?;
    let grants: Vec<Grant> = serde_json::from_str(host.config(STATE)?.as_deref().unwrap_or("[]"))?;
    for grant in &grants {
        ensure!(
            is_identifier(&grant.site.name) && valid_owner(&grant.site.owner),
            "Invalid database registry"
        );
        grant.validate()?;
    }
    match operation {
        RemoteDatabase::Sizes {} => sizes(host, &grants),
        RemoteDatabase::Grant {
            site,
            password,
            source,
            address,
            public,
        } => {
            let request = Grant {
                site,
                source,
                address,
                public,
                access: Access::Pending,
            };
            grant(host, grants, request, &password)
        }
        RemoteDatabase::Revoke { site, drop_database } => revoke(host, grants, &site, drop_database),
        RemoteDatabase::Status { site, queue } => {
            ensure!(
                lookup(&grants, &site)?.is_some_and(|i| grants[i].access == Access::Active),
                "Unknown database"
            );
            let report = if queue { QUEUE } else { DATABASE };
            let sql = format!("SET SESSION AUTHORIZATION \"{}\";\n{report}", site.name);
            print!("{}", query(host, &site.name, &sql)?);
            Ok(())
        }
    }
}

fn lookup(grants: &[Grant], site: &DatabaseIdentity) -> Result<Option<usize>> {
    ensure!(
        is_identifier(&site.name) && valid_owner(&site.owner),
        "Invalid database identity"
    );
    Ok(grants.iter().position(|g| g.site == *site))
}

fn sizes(host: &impl Host, grants: &[Grant]) -> Result<()> {
    let names = grants
        .iter()
        .filter(|g| g.access == Access::Active)
        .map(|g| format!("'{}'", g.site.name))
        .collect::<Vec<_>>();
    if !names.is_empty() {
        let sql = format!(
            "SELECT datname,pg_database_size(oid) FROM pg_database WHERE datname IN ({});",
            names.join(",")
        );
        print!("{}", query(host, "postgres", &sql)?);
    }

    Ok(())
}

fn grant(host: &impl Host, mut grants: Vec<Grant>, grant: Grant, password: &str) -> Result<()> {
    ensure!(password.len() == 32, "Expected a random database password");
    grant.validate()?;
    let current = lookup(&grants, &grant.site)?;
    let name = &grant.site.name;
    let owner = &grant.site.owner;
    let Grant {
        address,
        source,
        public,
        ..
    } = grant;
    ensure!(
        !grants.iter().any(|g| (g.site.owner == *owner || g.site.name == *name)
            && (g.site != grant.site
                || (g.access == Access::Active && (g.address != address || g.source != source || g.public != public)))),
        "Revoke the previous database grant first"
    );
    let sql = database_sql(name, password, owner).map_err(anyhow::Error::msg)?;
    ensure!(
        host.exec(UFW, &["status"])?.starts_with("Status: active"),
        "Enable ufw first"
    );
    let index = if let Some(i) = current {
        ensure!(
            grants[i].access != Access::Revoking,
            "Finish revoking database access first"
        );
        if grants[i].access != Access::Active {
            grants[i] = grant;
        }
        i
    } else {
        // A matching comment alone cannot claim a pre-existing role.
        let mut preflight = unused_role_sql(name).map_err(anyhow::Error::msg)?;
        preflight.push_str(&ownership_sql(name, owner, false).map_err(anyhow::Error::msg)?);
        postgres(host, &preflight)?;
        grants.push(grant);
        grants.len() - 1
    };
    host.save(STATE, &serde_json::to_vec(&grants)?)?;
    if public {
        public_listener(host, address)?;
    }
    // Keep even slow or failed password statements out of the server log.
    postgres(
        host,
        &format!(
            "SET log_statement = 'none';
SET log_min_duration_statement = -1;
SET log_min_duration_sample = -1;
SET log_min_error_statement = 'panic';
SET pg_stat_statements.track = 'none';
SET password_encryption = 'scram-sha-256';\n{sql}"
        ),
    )?;
    // Persist before opening access so a retry can always finish cleanup.
    grants[index].access = Access::Active;
    host.save(STATE, &serde_json::to_vec(&grants)?)?;
    let result = hba(host, &grants).and_then(|()| firewall(host, source, true));
    if result.is_err() {
        grants[index].access = Access::Revoking;
        host.save(STATE, &serde_json::to_vec(&grants)?)?;
        close(host, &grants, source)?;
        grants[index].access = Access::Pending;
        host.save(STATE, &serde_json::to_vec(&grants)?)?;
    }
    result
}

fn revoke(host: &impl Host, mut grants: Vec<Grant>, site: &DatabaseIdentity, drop_database: bool) -> Result<()> {
    let Some(index) = lookup(&grants, site)? else {
        return Ok(());
    };
    let name = &site.name;
    let owner = &site.owner;
    if matches!(grants[index].access, Access::Active | Access::Revoking) {
        // Another site's reconciliation must not restore a partially revoked entry.
        grants[index].access = Access::Revoking;
        host.save(STATE, &serde_json::to_vec(&grants)?)?;
        close(host, &grants, grants[index].source)?;
    }
    let mut grant = grants.remove(index);
    if grant.access != Access::Revoked
        && grant.public
        && !grants
            .iter()
            .any(|other| other.access != Access::Revoked && other.public && other.address == grant.address)
    {
        remove_listener(host, grant.address)?;
    }
    let guard = ownership_sql(name, owner, false).map_err(anyhow::Error::msg)?;
    let mut sql = format!(
        r#"{guard}
SELECT format('ALTER ROLE %I NOLOGIN','{name}') WHERE EXISTS (SELECT FROM pg_roles WHERE rolname='{name}')\gexec
SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE usename='{name}';
"#
    );
    if drop_database {
        sql.push_str(&format!(
            "DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE);\nDROP ROLE IF EXISTS \"{name}\";\n"
        ));
    }
    postgres(host, &sql)?;
    if !drop_database {
        grant.access = Access::Revoked;
        grants.push(grant);
    }
    host.save(STATE, &serde_json::to_vec(&grants)?)
}

fn query(host: &impl Host, db: &str, sql: &str) -> Result<String> {
    host.run(
        "/usr/sbin/runuser",
        &[
            "-u",
            "postgres",
            "--",
            "/usr/bin/psql",
            "-XAtqw",
            "-p",
            "5432",
            "-v",
            "ON_ERROR_STOP=1",
            "-d",
            db,
        ],
        sql.as_bytes(),
        &[0],
    )
}

fn public_listener(host: &impl Host, address: IpAddr) -> Result<()> {
    let listen = query(host, "postgres", "SHOW listen_addresses;")?;
    let mut addresses = Vec::new();
    for part in listen.trim().split(',').map(str::trim) {
        ensure!(
            part == "localhost" || part.parse::<IpAddr>().is_ok(),
            "Unexpected PostgreSQL listener"
        );
        addresses.push(part.to_owned());
    }
    let bound = addresses.contains(&address.to_string());
    let ssl = query(host, "postgres", "SHOW ssl;")?.trim() == "on";
    if !ssl {
        if !host.exists("/etc/ssl/certs/ssl-cert-snakeoil.pem")? {
            host.exec("/usr/sbin/make-ssl-cert", &["generate-default-snakeoil"])?;
        }
        postgres(
            host,
            "ALTER SYSTEM SET ssl_cert_file = '/etc/ssl/certs/ssl-cert-snakeoil.pem';\nALTER SYSTEM SET ssl_key_file = '/etc/ssl/private/ssl-cert-snakeoil.key';\nALTER SYSTEM SET ssl = on;",
        )?;
    }
    // A new grant may arrive before a pending unbind takes effect.
    let retiring = host.config(LISTENER)?.as_deref() == Some(&format!("retiring {address}"));
    if !bound || retiring {
        host.save(LISTENER, address.to_string().as_bytes())?;
        if !bound {
            addresses.push(address.to_string());
        }
        postgres(
            host,
            &format!("ALTER SYSTEM SET listen_addresses = '{}';", addresses.join(",")),
        )?;
    }
    if !bound || !ssl || retiring {
        host.exec("/usr/bin/pg_ctlcluster", &[&version(host)?, "main", "reload"])?;
        ensure!(
            bound,
            "Restart PostgreSQL on the database server to bind its public address, then retry site setup."
        );
        ensure!(
            query(host, "postgres", "SHOW ssl;")?.trim() == "on",
            "PostgreSQL TLS is unavailable"
        );
    }
    Ok(())
}

fn remove_listener(host: &impl Host, address: IpAddr) -> Result<()> {
    if host.config(LISTENER)?.as_deref() != Some(&address.to_string()) {
        return Ok(());
    }
    let listen = query(host, "postgres", "SHOW listen_addresses;")?;
    let keep: Vec<_> = listen
        .trim()
        .split(',')
        .map(str::trim)
        .filter(|s| *s != address.to_string())
        .collect();
    ensure!(
        keep.contains(&"localhost") && keep.iter().all(|s| *s == "localhost" || s.parse::<IpAddr>().is_ok()),
        "Unexpected listener"
    );
    postgres(
        host,
        &format!("ALTER SYSTEM SET listen_addresses = '{}';", keep.join(",")),
    )?;
    host.exec("/usr/bin/pg_ctlcluster", &[&version(host)?, "main", "reload"])?;
    host.save(LISTENER, format!("retiring {address}").as_bytes())
}

fn close(host: &impl Host, remaining: &[Grant], source: IpAddr) -> Result<()> {
    let removal = if remaining
        .iter()
        .any(|g| g.access == Access::Active && g.source == source)
    {
        Ok(())
    } else {
        firewall(host, source, false)
    };
    hba(host, remaining)?;
    removal
}

fn firewall(host: &impl Host, source: IpAddr, allow: bool) -> Result<()> {
    let ip = source.to_string();
    let mut args = Vec::new();
    if !allow {
        args.extend(["--force", "delete"]);
    }
    args.extend([
        "allow",
        "from",
        &ip,
        "to",
        "any",
        "port",
        "5432",
        "proto",
        "tcp",
        "comment",
        "PostgreSQL (Sokmo)",
    ]);
    host.exec(UFW, &args)?;
    Ok(())
}

fn hba(host: &impl Host, grants: &[Grant]) -> Result<()> {
    let v = version(host)?;
    let old = file(host, &v, "pg_hba.conf", "read", "")?;
    let old = old.strip_prefix('+').context("Missing pg_hba.conf")?;
    let mut next = String::new();
    let mut inside = false;
    for line in old.split_inclusive('\n') {
        match line.trim_end() {
            BEGIN if !inside => inside = true,
            END if inside => inside = false,
            BEGIN | END => bail!("Invalid managed pg_hba block"),
            _ if !inside => next.push_str(line),
            _ => {}
        }
    }
    ensure!(!inside, "Unclosed managed pg_hba block");
    if grants.iter().any(|g| g.access == Access::Active) {
        if !next.ends_with('\n') {
            next.push('\n');
        }
        next.push_str(&format!("{BEGIN}\n"));
        for grant in grants.iter().filter(|g| g.access == Access::Active) {
            next.push_str(&grant.rule());
        }
        next.push_str(&format!("{END}\n"));
    }
    if next != old {
        file(host, &v, "pg_hba.conf", "write", &next)?;
    }
    let result = (|| {
        ensure!(
            query(
                host,
                "postgres",
                "SELECT NOT EXISTS (SELECT FROM pg_hba_file_rules WHERE error IS NOT NULL);"
            )?
            .trim()
                == "t",
            "Invalid pg_hba rules"
        );
        host.exec("/usr/bin/pg_ctlcluster", &[&v, "main", "reload"])?;
        Ok(())
    })();
    if result.is_err() && next != old {
        file(host, &v, "pg_hba.conf", "write", old)?;
    }
    result
}
