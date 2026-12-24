use std::net::IpAddr;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::{
    agent::{DatabaseIdentity, NewDatabaseLogin, RemoteDatabase, private_pair},
    database::{
        DATABASE, DatabaseKind, QUEUE, database_sql, is_identifier, is_login, ownership_sql, unused_role_sql,
        valid_owner,
    },
};

use crate::{
    database::{listen, sites},
    host::Host,
    logins, openings, postgres,
    system::postgres_config::{file, version},
    updates::now,
};

/// Keeps even slow or failed statements with a password out of the server's log.
pub(crate) const UNLOGGED: &str = "SET log_statement = 'none';
SET log_min_duration_statement = -1;
SET log_min_duration_sample = -1;
SET log_min_error_statement = 'panic';
SET pg_stat_statements.track = 'none';
SET password_encryption = 'scram-sha-256';
";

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
    /// The logins of people, which come over the same way as the app.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    logins: Vec<String>,
}

fn valid_endpoint(ip: IpAddr) -> bool {
    !ip.is_loopback()
        && !ip.is_unspecified()
        && !ip.is_multicast()
        && ip.to_canonical() == ip
        && match ip {
            IpAddr::V4(v) => !v.is_broadcast() && !v.is_link_local() && v.octets()[0] != 0,
            IpAddr::V6(v) => !v.is_unicast_link_local(),
        }
}

/// Whether an app server can come from one address to the other.
pub fn check_endpoints(source: IpAddr, address: IpAddr, public: bool) -> Result<()> {
    for ip in [address, source] {
        ensure!(valid_endpoint(ip), "Invalid database endpoint");
    }
    ensure!(
        source != address && source.is_ipv4() == address.is_ipv4(),
        "Incompatible database endpoints"
    );
    ensure!(public || private_pair(source, address), "Expected private network");
    Ok(())
}

pub fn check_firewall(host: &impl Host) -> Result<()> {
    ensure!(
        host.exec(UFW, &["status"])?.starts_with("Status: active"),
        "Enable ufw first"
    );
    Ok(())
}

impl Grant {
    fn validate(&self) -> Result<()> {
        check_endpoints(self.source, self.address, self.public)
    }

    fn rule(&self) -> String {
        let kind = if self.public { "hostssl" } else { "host" };
        let bits = if self.source.is_ipv4() { 32 } else { 128 };
        let logins: String = self.logins.iter().map(|login| format!(",\"{login}\"")).collect();
        format!(
            "{kind} \"{0}\" \"{0}\"{logins} {1}/{bits} scram-sha-256\n",
            self.site.name, self.source
        )
    }
}

pub fn execute(host: &impl Host, data: &[u8]) -> Result<()> {
    let operation: RemoteDatabase =
        serde_json::from_slice(data).map_err(|_| anyhow::anyhow!("Invalid database request"))?;
    let grants = registry(host)?;
    match operation {
        RemoteDatabase::Certificate { site } => {
            let grant = lookup(&grants, &site)?
                .map(|i| &grants[i])
                .filter(|g| g.public && g.access == Access::Active)
                .context("No active public grant")?;
            let ca = match site.kind {
                DatabaseKind::Postgresql => public_listener(host, grant.address)?,
                _ => listen::authority(host, grant.address)?,
            };
            print!("{ca}");
            Ok(())
        }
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
                logins: Vec::new(),
            };
            grant(host, grants, request, &password)
        }
        RemoteDatabase::Revoke { site, drop_database } => revoke(host, grants, &site, drop_database),
        RemoteDatabase::Open {
            kind,
            source,
            address,
            public,
        } => openings::open(host, kind, source, address, public, now()?),
        RemoteDatabase::Close {
            kind, source, address, ..
        } => openings::close(host, kind, source, address),
        RemoteDatabase::Prove {
            source,
            address,
            port,
            word,
        } => openings::prove(host, source, address, port, &word, now()?),
        RemoteDatabase::AddLogin { site, login } => add_login(host, grants, &site, &login),
        RemoteDatabase::RemoveLogin { site, login } => remove_login(host, grants, &site, &login.name),
        RemoteDatabase::Status { site, queue } => {
            ensure!(
                lookup(&grants, &site)?.is_some_and(|i| grants[i].access == Access::Active),
                "Unknown database"
            );
            if site.kind != DatabaseKind::Postgresql {
                print!("{}", sites::report(host, &site, queue)?);
                return Ok(());
            }
            let report = if queue { QUEUE } else { DATABASE };
            let sql = format!("SET SESSION AUTHORIZATION \"{}\";\n{report}", site.name);
            print!("{}", query(host, &site.name, &sql)?);
            Ok(())
        }
    }
}

fn registry(host: &impl Host) -> Result<Vec<Grant>> {
    let grants: Vec<Grant> = serde_json::from_str(host.config(STATE)?.as_deref().unwrap_or("[]"))?;
    for grant in &grants {
        ensure!(
            is_identifier(&grant.site.name)
                && valid_owner(&grant.site.owner)
                && grant.logins.iter().all(|login| is_login(&grant.site.name, login)),
            "Invalid database registry"
        );
        grant.validate()?;
    }
    Ok(grants)
}

pub fn configure(host: &impl Host) -> Result<()> {
    let grants = registry(host)?;
    if let Some(grant) = grants
        .iter()
        .find(|g| g.site.kind == DatabaseKind::Postgresql && g.public && g.access == Access::Active)
    {
        public_listener(host, grant.address)?;
    }
    Ok(())
}

/// Where the sites on other servers reach a program.
pub fn addresses(host: &impl Host, kind: DatabaseKind) -> Result<Vec<IpAddr>> {
    let grants = registry(host)?;
    let active = grants
        .iter()
        .filter(|g| g.site.kind == kind && g.access == Access::Active);
    Ok(active.map(|g| g.address).collect())
}

/// Whether a site on the server with this address has its database in a program here.
pub fn comes_from(host: &impl Host, kind: DatabaseKind, source: IpAddr) -> Result<bool> {
    Ok(anyone_from(&registry(host)?, kind, source))
}

fn anyone_from(grants: &[Grant], kind: DatabaseKind, source: IpAddr) -> bool {
    grants
        .iter()
        .any(|g| g.access == Access::Active && g.source == source && g.site.kind == kind)
}

fn lookup(grants: &[Grant], site: &DatabaseIdentity) -> Result<Option<usize>> {
    ensure!(
        is_identifier(&site.name) && valid_owner(&site.owner),
        "Invalid database identity"
    );
    Ok(grants.iter().position(|g| g.site == *site))
}

fn sizes(host: &impl Host, grants: &[Grant]) -> Result<()> {
    let names = |of: fn(DatabaseKind) -> bool| -> Vec<&str> {
        let active = grants.iter().filter(|g| g.access == Access::Active && of(g.site.kind));
        active.map(|g| g.site.name.as_str()).collect()
    };
    let postgres = names(|kind| kind == DatabaseKind::Postgresql);
    let others = names(|kind| kind != DatabaseKind::Postgresql);
    // A program that is down does not hide the sizes of the other one.
    let mut result = Ok(());
    if !others.is_empty() {
        match sites::sizes(host, &others) {
            Ok(sizes) => print!("{sizes}"),
            Err(error) => result = Err(error),
        }
    }
    if !postgres.is_empty() {
        let names: Vec<_> = postgres.iter().map(|name| format!("'{name}'")).collect();
        let sql = format!(
            "SELECT datname,pg_database_size(oid) FROM pg_database WHERE datname IN ({});",
            names.join(",")
        );
        print!("{}", query(host, "postgres", &sql)?);
    }
    result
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
    // A closed one of this site under another name is only kept data, and the site goes on with a new name.
    let kept = |g: &Grant| g.access == Access::Revoked && g.site.owner == *owner && g.site.name != *name;
    ensure!(
        !grants.iter().any(|g| (g.site.owner == *owner || g.site.name == *name)
            && !kept(g)
            && (g.site != grant.site
                || (g.access == Access::Active && (g.address != address || g.source != source || g.public != public)))),
        "Revoke the previous database grant first"
    );
    let site = grant.site.clone();
    let postgresql = site.kind == DatabaseKind::Postgresql;
    let sql = database_sql(name, password, owner).map_err(anyhow::Error::msg)?;
    check_firewall(host)?;
    let index = if let Some(i) = current {
        ensure!(
            grants[i].access != Access::Revoking,
            "Finish revoking database access first"
        );
        if grants[i].access != Access::Active {
            // A grant that failed halfway closed the way in, and the logins of people are still there.
            let logins = std::mem::take(&mut grants[i].logins);
            grants[i] = Grant { logins, ..grant };
        }
        i
    } else {
        // A matching comment alone cannot claim a pre-existing role.
        if postgresql {
            let mut preflight = unused_role_sql(name).map_err(anyhow::Error::msg)?;
            preflight.push_str(&ownership_sql(name, owner, false).map_err(anyhow::Error::msg)?);
            postgres(host, &preflight)?;
        } else {
            sites::unused(host, &site)?;
        }
        grants.push(grant);
        grants.len() - 1
    };
    host.save(STATE, &serde_json::to_vec(&grants)?)?;
    let ca = if postgresql {
        let ca = public.then(|| public_listener(host, address)).transpose()?;
        postgres(host, &sql)?;
        ca
    } else {
        let ca = listen::open(host, address, public)?;
        sites::create(host, &site, password, source, public)?;
        ca
    };
    // Persist before opening access so a retry can always finish cleanup.
    grants[index].access = Access::Active;
    host.save(STATE, &serde_json::to_vec(&grants)?)?;
    let opened = if postgresql { hba(host, &grants) } else { Ok(()) };
    let result = opened.and_then(|()| firewall(host, site.kind, source, true));
    if result.is_err() {
        grants[index].access = Access::Revoking;
        host.save(STATE, &serde_json::to_vec(&grants)?)?;
        close(host, &grants, &site, source)?;
        grants[index].access = Access::Pending;
        host.save(STATE, &serde_json::to_vec(&grants)?)?;
    }
    result?;
    if let Some(pem) = ca {
        print!("{pem}");
    }
    Ok(())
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
        close(host, &grants, site, grants[index].source)?;
    }
    let mut grant = grants.remove(index);
    let mut others = grants
        .iter()
        .filter(|other| other.access != Access::Revoked && other.site.kind == site.kind);
    if site.kind == DatabaseKind::Postgresql {
        let used = others.any(|other| other.public && other.address == grant.address);
        if grant.access != Access::Revoked && grant.public && !used {
            remove_listener(host, grant.address)?;
        }
        crate::revoke_database(host, name, owner, drop_database)?;
    } else {
        let used = others.any(|other| other.address == grant.address);
        sites::revoke(host, site, drop_database)?;
        // After the database: once nobody has one here, MySQL can restart by itself.
        if !used {
            listen::close(host, grant.address, grant.public)?;
        }
    }
    if !drop_database {
        grant.access = Access::Revoked;
        grant.logins.clear();
        grants.push(grant);
    }
    host.save(STATE, &serde_json::to_vec(&grants)?)
}

fn add_login(
    host: &impl Host,
    mut grants: Vec<Grant>,
    site: &DatabaseIdentity,
    login: &NewDatabaseLogin,
) -> Result<()> {
    logins::supported(site)?;
    let index = lookup(&grants, site)?
        .filter(|i| grants[*i].access == Access::Active)
        .context("Unknown database")?;
    logins::add(host, site, login)?;
    grants[index].logins.push(login.name.clone());
    let opened = host
        .save(STATE, &serde_json::to_vec(&grants)?)
        .and_then(|()| hba(host, &grants));
    if opened.is_err() {
        // A login that cannot connect is of no use to anyone.
        remove_login(host, grants, site, &login.name)?;
    }
    opened
}

fn remove_login(host: &impl Host, mut grants: Vec<Grant>, site: &DatabaseIdentity, login: &str) -> Result<()> {
    logins::supported(site)?;
    let index = lookup(&grants, site)?.context("Unknown database")?;
    logins::remove(host, site, Some(login))?;
    if !grants[index].logins.iter().any(|known| known == login) {
        return Ok(());
    }
    grants[index].logins.retain(|known| known != login);
    host.save(STATE, &serde_json::to_vec(&grants)?)?;
    hba(host, &grants)
}

pub(crate) fn query(host: &impl Host, db: &str, sql: &str) -> Result<String> {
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

/// Whether PostgreSQL has this address in its settings.
pub(crate) fn listens(host: &impl Host, address: IpAddr) -> Result<bool> {
    let listen = query(host, "postgres", "SHOW listen_addresses;")?;
    Ok(listen
        .trim()
        .split(',')
        .any(|one| one.trim() == "*" || one.trim().parse() == Ok(address)))
}

const ISSUE: &str = include_str!("postgres-tls.sh");

pub(crate) fn public_listener(host: &impl Host, address: IpAddr) -> Result<String> {
    let listen = query(host, "postgres", "SHOW listen_addresses;")?;
    let mut addresses = Vec::new();
    let mut names = vec![address.to_string()];
    for part in listen.trim().split(',').map(str::trim) {
        if part != "localhost" {
            let ip = part.parse::<IpAddr>().context("Unexpected PostgreSQL listener")?;
            ensure!(ip.is_loopback() || valid_endpoint(ip), "Invalid PostgreSQL listener");
            if !ip.is_loopback() && ip != address {
                names.push(ip.to_string());
            }
        }
        addresses.push(part.to_owned());
    }
    let bound = addresses.contains(&address.to_string());
    let v = version(host)?;
    let (ca, changed) = install_tls(host, &v, &names)?;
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
    if !bound || changed || retiring {
        host.exec("/usr/bin/pg_ctlcluster", &[&v, "main", "reload"])?;
        ensure!(
            bound,
            "Restart PostgreSQL on the database server to bind its public address, then try again."
        );
    }
    // A reload can succeed while PostgreSQL keeps serving its previous certificate.
    let check = r#"for attempt in 1 2 3; do
        if chain=$(timeout 4 openssl s_client -starttls postgres -connect localhost:5432 -noservername \
            -verify_ip "$1" -verify_return_error -CAfile /var/lib/sokmo/pg-ca.pem -showcerts </dev/null 2>/dev/null) &&
            printf '%s\n' "$chain" | openssl x509 -outform PEM | cmp -s - /var/lib/sokmo/pg-server.pem; then
            exit 0
        fi
        # Repair a previous run interrupted between the atomic rename and reload.
        if test "$attempt" = 1; then pg_ctlcluster "$2" main reload || exit 1; fi
        sleep 1
    done
    exit 1"#;
    host.exec("/usr/bin/dash", &["-c", check, "pg-check", &address.to_string(), &v])
        .context("PostgreSQL TLS verification failed")?;
    Ok(ca)
}

/// Makes `<server>.pem` and its key in Sokmo's own directory, or renews them.
pub(crate) fn issue(host: &impl Host, server: &str, names: &[String]) -> Result<()> {
    let mut args = vec!["-c", ISSUE, "pg-tls", "/var/lib/sokmo", server];
    args.extend(names.iter().map(String::as_str));
    host.exec("/usr/bin/dash", &args)?;
    Ok(())
}

fn install_tls(host: &impl Host, v: &str, names: &[String]) -> Result<(String, bool)> {
    issue(host, "pg-server", names)?;
    let ca = host
        .config("/var/lib/sokmo/pg-ca.pem")?
        .context("Missing PostgreSQL CA")?;
    // Only postgres resolves paths in its cluster directory. The signing key stays with root.
    let mut changed = false;
    for name in ["pg-server.key", "pg-server.pem"] {
        let data = host
            .config(&format!("/var/lib/sokmo/{name}"))?
            .context("Missing PostgreSQL TLS file")?;
        if file(host, v, name, "read", "")?.strip_prefix('+') != Some(data.as_str()) {
            file(host, v, name, "write", &data)?;
            changed = true;
        }
    }
    let dir = format!("/etc/postgresql/{v}/main");
    let current = query(host, "postgres", "SHOW ssl; SHOW ssl_cert_file; SHOW ssl_key_file;")?;
    if current.trim() != format!("on\n{dir}/pg-server.pem\n{dir}/pg-server.key") {
        postgres(
            host,
            &format!(
                "ALTER SYSTEM SET ssl_cert_file = '{dir}/pg-server.pem';\nALTER SYSTEM SET ssl_key_file = '{dir}/pg-server.key';\nALTER SYSTEM SET ssl = on;"
            ),
        )?;
        changed = true;
    }
    Ok((ca, changed))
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

fn close(host: &impl Host, remaining: &[Grant], site: &DatabaseIdentity, source: IpAddr) -> Result<()> {
    let removal = if anyone_from(remaining, site.kind, source) {
        Ok(())
    } else {
        firewall(host, site.kind, source, false)
    };
    match site.kind {
        DatabaseKind::Postgresql => hba(host, remaining)?,
        _ => sites::revoke(host, site, false)?,
    }
    removal
}

pub(crate) fn firewall(host: &impl Host, kind: DatabaseKind, source: IpAddr, allow: bool) -> Result<()> {
    self::allow(host, kind.port(), kind.name(), source, allow)
}

/// Lets one address reach a port, or takes that away again.
pub(crate) fn allow(host: &impl Host, port: u16, name: &str, source: IpAddr, allow: bool) -> Result<()> {
    let ip = source.to_string();
    let port = port.to_string();
    let comment = format!("{name} (Sokmo)");
    let mut args = Vec::new();
    if !allow {
        args.extend(["--force", "delete"]);
    }
    args.extend([
        "allow", "from", &ip, "to", "any", "port", &port, "proto", "tcp", "comment", &comment,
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
    let of_postgres = |g: &&Grant| g.access == Access::Active && g.site.kind == DatabaseKind::Postgresql;
    if grants.iter().any(|g| of_postgres(&g)) {
        if !next.ends_with('\n') {
            next.push('\n');
        }
        next.push_str(&format!("{BEGIN}\n"));
        for grant in grants.iter().filter(of_postgres) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};

    /// The certificate script targets OpenSSL 3 on Ubuntu (servers and CI), and works with 4 too. Other
    /// builds, such as LibreSSL on macOS, cannot run it, so these tests are skipped there with a note.
    fn openssl_3() -> bool {
        let found = Command::new("openssl").arg("version").output().is_ok_and(|out| {
            ["OpenSSL 3", "OpenSSL 4"]
                .iter()
                .any(|v| out.stdout.starts_with(v.as_bytes()))
        });
        if !found {
            eprintln!("skipped: needs OpenSSL 3 on PATH, as on Ubuntu");
        }
        found
    }

    #[test]
    fn site_trust_file_is_public_and_rejects_a_leaf_or_extra_data() -> Result<()> {
        if !openssl_3() {
            return Ok(());
        }
        let dir = tempfile::tempdir()?;
        let path = dir.path();
        let status = Command::new("/bin/sh")
            .args(["-c", ISSUE, "pg-tls"])
            .arg(path)
            .args(["pg-server", "203.0.113.9"])
            .status()?;
        ensure!(status.success());
        let ca = fs::read_to_string(path.join("pg-ca.pem"))?;
        for bad in [
            format!("{ca}{ca}"),
            format!("{ca}extra"),
            fs::read_to_string(path.join("pg-ca.key"))?,
        ] {
            assert!(!sokmo_engine::agent::valid_postgres_ca(&bad));
        }
        for (input, success) in [("pg-ca.pem", true), ("pg-server.pem", false)] {
            let result = Command::new("/bin/sh")
                .args(["-c", sokmo_engine::agent::INSTALL_DATABASE_CA, "pg-ca"])
                .arg(path)
                .arg("pg-ca.pem")
                .stdin(fs::File::open(path.join(input))?)
                .status()?;
            assert_eq!(result.success(), success);
            let installed = path.join("shared/pg-ca.pem");
            assert_eq!(fs::read_to_string(&installed)?, ca);
            assert_eq!(fs::metadata(installed)?.permissions().mode() & 0o777, 0o644);
        }
        Ok(())
    }

    #[test]
    fn certificates_cover_both_ips_and_only_the_leaf_renews() -> Result<()> {
        if !openssl_3() {
            return Ok(());
        }
        let dir = tempfile::tempdir()?;
        let path = dir.path();
        let issue = |script: &str| -> Result<()> {
            let status = Command::new("/bin/sh")
                .args(["-c", script, "pg-tls"])
                .arg(path)
                .args(["pg-server", "2001:db8::9", "10.8.2.8"])
                .status()?;
            ensure!(status.success());
            Ok(())
        };
        let read = |name: &str| fs::read_to_string(path.join(name));
        // Use real short-lived leaves on either side of the 90-day threshold.
        issue(&ISSUE.replace("-days 730", "-days 91"))?;
        let ca = read("pg-ca.pem")?;
        let leaf = read("pg-server.pem")?;
        assert!(sokmo_engine::agent::valid_postgres_ca(&ca));
        for name in ["pg-ca.key", "pg-server.key", "pg-ca.pem", "pg-server.pem"] {
            assert_eq!(fs::metadata(path.join(name))?.permissions().mode() & 0o777, 0o600);
        }
        issue(ISSUE)?;
        assert_eq!(leaf, read("pg-server.pem")?);
        for (ip, expected) in [("2001:db8::9", true), ("10.8.2.8", true), ("10.8.2.9", false)] {
            let output = Command::new("openssl")
                .current_dir(path)
                .args(["verify", "-CAfile", "pg-ca.pem", "-verify_ip", ip, "pg-server.pem"])
                .output()?;
            assert_eq!(output.status.success(), expected);
        }
        fs::remove_file(path.join("pg-server.pem"))?;
        issue(&ISSUE.replace("-days 730", "-days 89"))?;
        let expiring = read("pg-server.pem")?;
        issue(ISSUE)?;
        let renewed = read("pg-server.pem")?;
        assert_ne!(expiring, renewed);
        issue(ISSUE)?;
        assert_eq!(renewed, read("pg-server.pem")?);
        assert_eq!(ca, read("pg-ca.pem")?);
        for (cert, days) in [("pg-server.pem", 730), ("pg-ca.pem", 3650)] {
            for (offset, ok) in [(-1, true), (1, false)] {
                let output = Command::new("openssl")
                    .current_dir(path)
                    .args([
                        "x509",
                        "-in",
                        cert,
                        "-noout",
                        "-checkend",
                        &((days + offset) * 86400).to_string(),
                    ])
                    .output()?;
                assert_eq!(output.status.success(), ok);
            }
        }
        Ok(())
    }
}
