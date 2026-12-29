use std::{fs, io::Read, net::IpAddr};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::copies::{AgreedCopy, COPIES_NOT_SAID, DatabaseName, RemovedDatabases};
use sokmo_engine::{
    agent::{DATABASE_LEFT, DatabaseIdentity, NewDatabaseLogin, RemoteDatabase, private_pair},
    database::{
        DATABASE, DatabaseKind, QUEUE, database_sql, is_identifier, is_login, ownership_sql, unused_role_sql,
        valid_owner,
    },
    failures,
};

use crate::{
    copies,
    database::{
        self, listen,
        sites::{self, Look},
    },
    host::{ForeignDatabase, Host},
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
                kind => listen::authority(host, kind, grant.address)?,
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
        RemoteDatabase::Revoke {
            site,
            drop_database,
            copies,
        } => {
            ensure!(!drop_database || copies.is_some(), COPIES_NOT_SAID);
            let databases = revoke(host, grants, &site, copies.as_deref().filter(|_| drop_database))?;
            if !databases.is_empty() {
                crate::say(&RemovedDatabases { databases })?;
            }
            Ok(())
        }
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
            let (look, sql) = if queue {
                (Look::Queue, QUEUE)
            } else {
                (Look::Facts, DATABASE)
            };
            print!("{}", report(host, &grants, &site, look, sql)?);
            Ok(())
        }
        RemoteDatabase::Failures { site, ask } => {
            let sql = failures::postgresql(ask);
            print!("{}", report(host, &grants, &site, Look::Failures(ask), &sql)?);
            Ok(())
        }
    }
}

/// Looks into the database of a site, with `sql` when it is in PostgreSQL. It takes no lock: see [`only_reads`].
fn report(host: &impl Host, grants: &[Grant], site: &DatabaseIdentity, look: Look, sql: &str) -> Result<String> {
    let active = |grants: &[Grant]| -> Result<()> {
        let active = lookup(grants, site)?.is_some_and(|i| grants[i].access == Access::Active);
        ensure!(active, "Unknown database");
        Ok(())
    };
    active(grants)?;
    let answer = if site.kind == DatabaseKind::Postgresql {
        as_site(host, &site.name, sql)?
    } else {
        sites::report(host, site, look)?
    };
    // A site can go meanwhile, and the next one get its name. It gets it only after the grant of this one is gone.
    active(&registry(host)?)?;
    Ok(answer)
}

/// Whether a request only looks into a database. Then no deploy or removal has to wait for it.
pub fn only_reads(data: &[u8]) -> bool {
    matches!(
        serde_json::from_slice(data),
        Ok(RemoteDatabase::Status { .. } | RemoteDatabase::Failures { .. })
    )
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
        print!("{}", query_for(host, crate::database::SIZES, "postgres", &sql)?);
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
    // A new password for a site that is in use. When that fails, its way in stays as it was.
    let live = current.is_some_and(|i| grants[i].access == Access::Active);
    let index = if let Some(i) = current {
        if grants[i].access == Access::Revoking {
            close(host, &grants, &site, grants[i].source)?;
        }
        if !live {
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
    let save = |grants: &[Grant]| host.save(STATE, &serde_json::to_vec(grants)?);
    save(&grants)?;
    let ca = if postgresql {
        public.then(|| public_listener(host, address)).transpose()?
    } else {
        listen::open(host, site.kind, address, public)?
    };
    let database = || {
        let result = if postgresql {
            postgres(host, &sql)
        } else {
            let sql = sites::creation(host, &site, password, source, public)?;
            database::ask(host, &sql).map(drop)
        };
        result.map_err(|error| creation_failed(host, &site, error))
    };
    if !live {
        database()?;
        // Persist before opening access so a retry can always finish cleanup.
        grants[index].access = Access::Active;
        save(&grants).context(DATABASE_LEFT)?;
    }
    let opened = if postgresql { hba(host, &grants) } else { Ok(()) };
    let result = opened.and_then(|()| firewall(host, site.kind, source, true));
    if result.is_err() && !live {
        let closed = (|| {
            grants[index].access = Access::Revoking;
            save(&grants)?;
            close(host, &grants, &site, source)?;
            grants[index].access = Access::Pending;
            save(&grants)
        })();
        closed.context(DATABASE_LEFT)?;
    }
    result.context(DATABASE_LEFT)?;
    if live {
        // Last, because the app still has the old password when something before it fails.
        database()?;
    }
    if let Some(pem) = ca {
        host.send_certificate(&pem).context(DATABASE_LEFT)?;
    }
    Ok(())
}

fn creation_failed(host: &impl Host, site: &DatabaseIdentity, error: anyhow::Error) -> anyhow::Error {
    if error.is::<ForeignDatabase>() {
        return error;
    }
    // A new connection can see an empty catalogue before the first one finishes.
    if let Some(io) = error.downcast_ref::<std::io::Error>() {
        use std::io::ErrorKind::*;
        return match io.kind() {
            NotFound | PermissionDenied | NotConnected => error,
            _ => error.context(DATABASE_LEFT),
        };
    }
    // One call can fail on either side of CREATE DATABASE. Only a definite absence frees the name.
    let database = DatabaseName {
        kind: site.kind,
        name: site.name.clone(),
    };
    if matches!(database::present(host, database), Ok(false)) {
        error
    } else {
        error.context(DATABASE_LEFT)
    }
}

/// `drop`: the database goes, and these copies that a person agreed to delete with it. `None` keeps it. Returns the
/// names of what it deleted, for PostgreSQL.
fn revoke(
    host: &impl Host,
    mut grants: Vec<Grant>,
    site: &DatabaseIdentity,
    drop: Option<&[AgreedCopy]>,
) -> Result<Vec<String>> {
    let Some(index) = lookup(&grants, site)? else {
        return Ok(Vec::new());
    };
    let mut databases = Vec::new();
    // Before anything is closed.
    if let Some(copies) = drop {
        copies::confirmed(host, site, copies)?;
    }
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
        databases = crate::revoke_database(host, name, owner, drop)?;
    } else {
        let used = others.any(|other| other.address == grant.address);
        sites::revoke(host, site, drop.is_some())?;
        // After the database: once nobody has one here, the program can restart by itself.
        if !used {
            listen::close(host, site.kind, grant.address, grant.public)?;
        }
    }
    if drop.is_none() {
        grant.access = Access::Revoked;
        grant.logins.clear();
        grants.push(grant);
    }
    host.save(STATE, &serde_json::to_vec(&grants)?)?;
    Ok(databases)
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

const PSQL: [&str; 11] = [
    "/usr/sbin/runuser",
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
];

/// Where a session looks for names. A site chooses that for its own database, and could put something of its own in the
/// place of what PostgreSQL has.
const OWN_NAMES: &str = "options='-c search_path=pg_catalog,pg_temp'";

/// The database for a `psql` of the superuser. What the connection asks for wins over the settings of a database.
pub(crate) fn safely(db: &str) -> String {
    format!("dbname={db} {OWN_NAMES}")
}

/// Goes on in the same `psql` as this login. A superuser that only takes another role can take its own back, and so
/// could a function of the site: what a site made is read only after this.
pub(crate) fn signed_in(port: u16, db: &str, login: &str, password: &str) -> String {
    format!(
        "\\connect \"host=127.0.0.1 port={port} dbname={db} user={login} password={password} connect_timeout=5 {OWN_NAMES}\"\n"
    )
}

pub(crate) fn random() -> Result<String> {
    let mut random = [0; 24];
    fs::File::open("/dev/urandom")?.read_exact(&mut random)?;
    Ok(random.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Reads something in a site's database with a login for this one time, which has the rights of the site and no more.
/// It takes the role of the site, because the site can hide rows from every other name.
/// One that is left after a crash lets nobody in after a minute, and the next report removes it.
pub(crate) fn as_site(host: &impl Host, site: &str, sql: &str) -> Result<String> {
    let (login, password) = (format!("sokmo_reader_{}", random()?), random()?);
    let sql = format!(
        "{UNLOGGED}SELECT format('CREATE ROLE {login} LOGIN PASSWORD ''{password}'' CONNECTION LIMIT 1 VALID UNTIL %L \
         IN ROLE \"{site}\"', now() + interval '1 minute') \\gexec\n{}SET ROLE \"{site}\";\n{sql}",
        signed_in(5432, site, &login, &password)
    );
    let said = query_for(host, REPORT, "postgres", &sql);
    let gone = format!(
        "DROP ROLE IF EXISTS {login};\n\
         SELECT format('DROP ROLE IF EXISTS %I', rolname) FROM pg_roles \
         WHERE rolname ~ '^sokmo_reader_[0-9a-f]{{48}}$' AND rolvaliduntil < now() \\gexec\n"
    );
    let _ = query_for(host, "3", "postgres", &gone);
    said
}

pub(crate) fn query(host: &impl Host, db: &str, sql: &str) -> Result<String> {
    let db = safely(db);
    let args = [&PSQL[1..], &[&db]].concat();
    host.run(PSQL[0], &args, sql.as_bytes(), &[0])
}

/// [`query`] that ends after so many seconds, also when PostgreSQL takes the connection and says nothing.
pub(crate) fn query_for(host: &impl Host, seconds: &str, db: &str, sql: &str) -> Result<String> {
    let db = safely(db);
    let args = [&["--kill-after=2", seconds], &PSQL[..], &[&db]].concat();
    host.run("/usr/bin/timeout", &args, sql.as_bytes(), &[0])
}

/// A little more than the report gives itself.
const REPORT: &str = "14";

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

const ISSUE: &str = include_str!("postgres-tls.sh");
const TLS: &str = "conf.d/90-sokmo-tls.conf";

/// The addresses that PostgreSQL has after its next start. A mistake in its files hides some of them, and then
/// the ones that it has now count. A row without a file is no mistake: that setting was taken out.
const NEXT_ADDRESSES: &str = "SELECT CASE WHEN EXISTS (SELECT FROM pg_file_settings
        WHERE name IS NULL AND sourcefile IS NOT NULL)
    THEN current_setting('listen_addresses')
    ELSE coalesce((SELECT setting FROM pg_file_settings WHERE lower(name) = 'listen_addresses'
        ORDER BY seqno DESC LIMIT 1), (SELECT boot_val FROM pg_settings WHERE name = 'listen_addresses')) END;";

fn listeners(host: &impl Host, sql: &str) -> Result<Vec<String>> {
    let listen = query(host, "postgres", sql)?;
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
    let (cert, key) = (format!("{dir}/pg-server.pem"), format!("{dir}/pg-server.key"));
    // One file, because PostgreSQL does not start with a certificate and the key of another one.
    let settings = format!("# Managed by Sokmo.\nssl = on\nssl_cert_file = '{cert}'\nssl_key_file = '{key}'\n");
    let written = file(host, v, TLS, "read", "")?.strip_prefix('+') == Some(settings.as_str());
    // What `ALTER SYSTEM` saved wins over every file. Older agents saved these same values there.
    let others = query(
        host,
        "postgres",
        &format!(
            "SELECT count(*) FROM pg_file_settings WHERE sourcefile LIKE '%/postgresql.auto.conf'
             AND name IN ('ssl', 'ssl_cert_file', 'ssl_key_file') AND setting NOT IN ('on', '{cert}', '{key}');"
        ),
    )?;
    let others = others.trim() != "0";
    if others || !written {
        // The values of now first, in this file. Then each `RESET`, which is saved by itself, still leaves a
        // certificate with its key, and the last step changes both at once.
        let now = query(host, "postgres", NOW)?;
        file(host, v, TLS, "write", &format!("# Managed by Sokmo.\n{now}"))?;
        let later = query(host, "postgres", &later_sql(&cert, &key))?;
        if !later.trim().is_empty() {
            if written {
                file(host, v, TLS, "write", &settings)?;
            } else {
                file(host, v, TLS, "remove", "")?;
            }
            bail!(
                "Another file decides which certificate PostgreSQL uses: {}. Take ssl, ssl_cert_file and \
                 ssl_key_file out of it, then try again. Nothing was changed.",
                later.trim().replace('\n', ", ")
            );
        }
        if others {
            postgres(
                host,
                "ALTER SYSTEM RESET ssl_cert_file;\nALTER SYSTEM RESET ssl_key_file;\nALTER SYSTEM RESET ssl;",
            )?;
        }
        file(host, v, TLS, "write", &settings)?;
    }
    Ok((ca, changed || others || !written))
}

/// The lines for the certificate that PostgreSQL would start with now.
const NOW: &str = r"SELECT format('%s = ''%s''', s.name, replace(replace(coalesce(
    (SELECT f.setting FROM pg_file_settings f WHERE lower(f.name) = s.name ORDER BY f.seqno DESC LIMIT 1),
    s.boot_val), '\', '\\'), '''', ''''''))
 FROM pg_settings s WHERE s.name IN ('ssl', 'ssl_cert_file', 'ssl_key_file') ORDER BY 1;";

/// The files that PostgreSQL reads after Sokmo's and that want another certificate.
fn later_sql(cert: &str, key: &str) -> String {
    format!(
        "SELECT DISTINCT sourcefile FROM pg_file_settings
         WHERE seqno > coalesce((SELECT max(seqno) FROM pg_file_settings WHERE sourcefile LIKE '%/{TLS}'), 0)
         AND sourcefile NOT LIKE '%/postgresql.auto.conf'
         AND CASE lower(name) WHEN 'ssl' THEN NOT setting::boolean
             WHEN 'ssl_cert_file' THEN setting <> '{cert}' WHEN 'ssl_key_file' THEN setting <> '{key}'
             ELSE false END ORDER BY 1;"
    )
}

fn remove_listener(host: &impl Host, address: IpAddr) -> Result<()> {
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
    use std::{os::unix::fs::PermissionsExt, process::Command};

    #[test]
    fn only_a_question_about_one_database_waits_for_nobody() {
        let site = r#""site":{"name":"shop","owner":"owner-1"}"#;
        assert!(only_reads(
            format!(r#"{{"operation":"status",{site},"queue":true}}"#).as_bytes()
        ));
        for ask in [
            r#"{"together":{}}"#,
            r#"{"each":{"oldest":1,"newest":2}}"#,
            r#"{"error":{"id":1}}"#,
        ] {
            assert!(
                only_reads(format!(r#"{{"operation":"failures",{site},"ask":{ask}}}"#).as_bytes()),
                "{ask}"
            );
        }
        for other in [
            format!(r#"{{"operation":"revoke",{site},"drop_database":false}}"#),
            r#"{"operation":"status"}"#.into(),
            format!(r#"{{"operation":"failures",{site},"ask":{{"error":{{"id":"1; DROP TABLE jobs"}}}}}}"#),
            format!(r#"{{"operation":"failures",{site},"ask":{{"flush":{{}}}}}}"#),
            "{}".into(),
        ] {
            assert!(serde_json::from_str::<serde_json::Value>(&other).is_ok());
            assert!(!only_reads(other.as_bytes()), "{other}");
        }
    }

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

    /// A PostgreSQL of its own, with its files where Ubuntu has them as far as the agent can tell. Of
    /// what it saves, each statement and each file by itself, only the first ones happen.
    struct Cluster {
        dir: tempfile::TempDir,
        bin: String,
        port: String,
        left: std::cell::Cell<usize>,
    }

    const CONFIG: &str = "/etc/postgresql/18/main";

    impl Cluster {
        fn new() -> Result<Self> {
            let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
            let cluster = Self {
                dir: tempfile::tempdir()?,
                bin: std::env::var("SOKMO_TEST_PG_BIN")?,
                port: port.to_string(),
                left: Default::default(),
            };
            let data = cluster.at("data");
            cluster.program("initdb", &["-A", "trust", "-U", "postgres", "-N", "-D", &data])?;
            for folder in ["etc/conf.d", "sokmo"] {
                fs::create_dir_all(cluster.at(folder))?;
            }
            // As on Ubuntu: a certificate of the server's own, and the folder after it.
            for name in ["own", "other"] {
                let status = Command::new("openssl")
                    .args(["req", "-new", "-x509", "-nodes", "-days", "9", "-newkey", "rsa:2048"])
                    .args(["-subj", "/CN=own.example.com", "-keyout"])
                    .arg(cluster.at(&format!("etc/{name}.key")))
                    .arg("-out")
                    .arg(cluster.at(&format!("etc/{name}.pem")))
                    .stderr(std::process::Stdio::null())
                    .status()?;
                ensure!(status.success());
                fs::set_permissions(
                    cluster.at(&format!("etc/{name}.key")),
                    fs::Permissions::from_mode(0o600),
                )?;
            }
            let etc = cluster.at("etc");
            fs::write(
                cluster.at("etc/postgresql.conf"),
                format!(
                    "data_directory = '{data}'\nhba_file = '{data}/pg_hba.conf'\nident_file = '{data}/pg_ident.conf'
port = {port}\nlisten_addresses = '127.0.0.1'\nunix_socket_directories = ''\nfsync = off
ssl = on\nssl_cert_file = '{etc}/own.pem'\nssl_key_file = '{etc}/own.key'\ninclude_dir = 'conf.d'\n"
                ),
            )?;
            Ok(cluster)
        }

        fn at(&self, name: &str) -> String {
            format!("{}/{name}", self.dir.path().display())
        }

        fn program(&self, name: &str, args: &[&str]) -> Result<bool> {
            let null = std::process::Stdio::null;
            let mut command = Command::new(format!("{}/{name}", self.bin));
            Ok(command.args(args).stdout(null()).stderr(null()).status()?.success())
        }

        fn restart(&self) -> Result<bool> {
            let etc = self.at("etc");
            self.program("pg_ctl", &["stop", "-w", "-m", "fast", "-D", &etc])?;
            self.program("pg_ctl", &["start", "-w", "-D", &etc])
        }

        fn sql(&self, sql: &str) -> Result<String> {
            let output = Command::new(format!("{}/psql", self.bin))
                .args([
                    "-XAtq",
                    "-U",
                    "postgres",
                    "-p",
                    &self.port,
                    "-d",
                    "postgres",
                    "-v",
                    "ON_ERROR_STOP=1",
                ])
                .args(["-c", &sql.replace(CONFIG, &self.at("etc"))])
                .env("PGHOST", "127.0.0.1")
                .output()?;
            ensure!(
                output.status.success(),
                "{sql}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            Ok(String::from_utf8(output.stdout)?.replace(&self.at("etc"), CONFIG))
        }

        fn save(&self) -> Result<()> {
            self.left.set(self.left.get().checked_sub(1).context("no power")?);
            Ok(())
        }
    }

    impl Drop for Cluster {
        fn drop(&mut self) {
            let _ = self.program("pg_ctl", &["stop", "-m", "immediate", "-D", &self.at("etc")]);
        }
    }

    impl Host for Cluster {
        fn config(&self, path: &str) -> Result<Option<String>> {
            Ok(fs::read_to_string(path.replace("/var/lib/sokmo", &self.at("sokmo"))).ok())
        }

        fn run(&self, _: &str, args: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
            let input = std::str::from_utf8(input)?;
            if args.contains(&"pg-tls") {
                let args: Vec<_> = args
                    .iter()
                    .map(|arg| arg.replace("/var/lib/sokmo", &self.at("sokmo")))
                    .collect();
                ensure!(Command::new("/bin/sh").args(args).status()?.success());
            } else if args.contains(&"pg-pair") {
                let args = args[4..].iter().map(|arg| {
                    arg.replace(CONFIG, &self.at("etc"))
                        .replace("/usr/lib/postgresql/18/bin", &self.bin)
                });
                let output = Command::new("/bin/sh").args(args).output()?;
                return Ok(String::from_utf8(output.stdout)?);
            } else if args.contains(&"pg-config") {
                let path = self.at(&format!("etc/{}", args[9]));
                if args[8] == "read" {
                    let text = fs::read_to_string(&path).map(|text| text.replace(&self.at("etc"), CONFIG));
                    return Ok(text.map_or(String::new(), |text| format!("+{text}")));
                }
                self.save()?;
                if args[8] == "remove" {
                    crate::host::remove(&path)?;
                    return Ok(String::new());
                }
                crate::host::replace(&path, input.replace(CONFIG, &self.at("etc")).as_bytes(), 0o600)?;
            } else {
                let mut said = String::new();
                for sql in input.split_inclusive(';').filter(|sql| !sql.trim().is_empty()) {
                    if sql.contains("ALTER SYSTEM") {
                        self.save()?;
                    }
                    said += &self.sql(sql)?;
                }
                return Ok(said);
            }
            Ok(String::new())
        }
    }

    /// The power can go after each file and each setting that is saved.
    #[test]
    #[ignore = "needs the programs of a PostgreSQL"]
    fn a_certificate_setup_that_is_cut_off_leaves_a_postgresql_that_starts() -> Result<()> {
        use crate::system::postgres_config::check_pair;
        ensure!(openssl_3());
        let cluster = Cluster::new()?;
        let auto = cluster.at("data/postgresql.auto.conf");
        let ours = format!("on\n{CONFIG}/pg-server.pem\n{CONFIG}/pg-server.key\n");
        let set = |name: &str, value: &str| format!("ssl_{name}_file = '{value}'\n");
        let names = ["203.0.113.9".to_owned()];
        let before = [
            String::new(),
            // From an older agent: all of it, and only the start.
            set("cert", &cluster.at("etc/pg-server.pem"))
                + &set("key", &cluster.at("etc/pg-server.key"))
                + "ssl = 'on'\n",
            set("cert", &cluster.at("etc/pg-server.pem")),
            // From somebody else.
            set("cert", &cluster.at("etc/other.pem")) + &set("key", &cluster.at("etc/other.key")),
            "ssl = 'off'\n".into(),
        ];
        for (case, settings) in before.iter().enumerate() {
            for steps in 0.. {
                for name in ["pg-server.key", "pg-server.pem", TLS] {
                    crate::host::remove(&cluster.at(&format!("etc/{name}")))?;
                }
                fs::write(&auto, "")?;
                ensure!(cluster.restart()?, "PostgreSQL does not start by itself");
                fs::write(&auto, settings)?;
                if matches!(case, 1 | 2) {
                    cluster.left.set(2);
                    let _ = install_tls(&cluster, "18", &names);
                    crate::host::remove(&cluster.at(&format!("etc/{TLS}")))?;
                }

                cluster.left.set(steps);
                let done = install_tls(&cluster, "18", &names).is_ok();
                let started = cluster.restart()?;
                // What an older agent left halfway is repaired by the file, not before.
                ensure!(
                    started || (case == 2 && steps <= 1),
                    "case {case}, cut off after {steps}"
                );
                // Apps that ask for TLS come in at every moment, unless somebody had turned it off.
                ensure!(
                    !started || case == 4 || cluster.sql("SHOW ssl")? == "on\n",
                    "case {case}, cut off after {steps}: no TLS"
                );
                ensure!(
                    check_pair(&cluster, "18").is_ok() == started,
                    "case {case}, {steps}: the check is wrong"
                );
                if !started {
                    continue;
                }
                cluster.left.set(usize::MAX);
                install_tls(&cluster, "18", &names)?;
                check_pair(&cluster, "18")?;
                ensure!(
                    !install_tls(&cluster, "18", &names)?.1,
                    "it changes something each time"
                );
                if done {
                    let settings = "SHOW ssl; SHOW ssl_cert_file; SHOW ssl_key_file";
                    ensure!(cluster.restart()? && cluster.sql(settings)? == ours);
                    println!("case {case}: {steps} steps");
                    break;
                }
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "needs the programs of a PostgreSQL"]
    fn the_addresses_after_the_next_start_come_from_the_files() -> Result<()> {
        let cluster = Cluster::new()?;
        ensure!(cluster.restart()?);
        let conf = cluster.at("etc/postgresql.conf");
        let whole = fs::read_to_string(&conf)?;
        let line = "listen_addresses = '127.0.0.1'\n";
        ensure!(whole.contains(line));
        let next = || cluster.sql(NEXT_ADDRESSES);
        assert_eq!(next()?, "127.0.0.1\n");
        // Somebody took the setting away, and PostgreSQL still runs with it.
        fs::write(&conf, whole.replace(line, ""))?;
        assert_eq!(next()?, "localhost\n");
        cluster.sql("ALTER SYSTEM SET listen_addresses = 'localhost,203.0.113.9'")?;
        assert_eq!(next()?, "localhost,203.0.113.9\n");
        // A mistake hides what the files have.
        fs::write(&conf, whole.replace(line, "listen_addresses 'x' = y\n"))?;
        assert_eq!(next()?, "127.0.0.1\n");
        Ok(())
    }

    /// PostgreSQL reads the files of `conf.d` by their names, and the last one wins.
    #[test]
    #[ignore = "needs the programs of a PostgreSQL"]
    fn a_later_file_with_another_certificate_stops_the_setup_before_it_changes_anything() -> Result<()> {
        ensure!(openssl_3());
        let cluster = Cluster::new()?;
        let names = ["203.0.113.9".to_owned()];
        let (later, tls) = (
            cluster.at("etc/conf.d/99-local.conf"),
            cluster.at(&format!("etc/{TLS}")),
        );
        fs::write(&later, format!("ssl_cert_file = '{}'\n", cluster.at("etc/own.pem")))?;
        ensure!(cluster.restart()?);
        cluster.left.set(usize::MAX);
        let error = install_tls(&cluster, "18", &names).err().context("it went on")?;
        assert!(error.to_string().contains("conf.d/99-local.conf"), "{error}");
        assert!(!fs::exists(&tls)? && cluster.restart()?);
        assert_eq!(cluster.sql("SHOW ssl")?, "on\n");

        // A key with a password, which only PostgreSQL knows: nobody else can tell whether it is the right one.
        let (key, locked) = (cluster.at("etc/own.key"), cluster.at("etc/locked.key"));
        let status = Command::new("openssl")
            .args([
                "pkcs8",
                "-topk8",
                "-passout",
                "pass:planted",
                "-in",
                &key,
                "-out",
                &locked,
            ])
            .status()?;
        ensure!(status.success());
        fs::write(&later, format!("ssl_key_file = '{locked}'\n"))?;
        let error = crate::system::postgres_config::check_pair(&cluster, "18").err();
        assert!(
            error
                .context("it was let through")?
                .to_string()
                .contains("has a password")
        );

        // One that wants the same is none of our business.
        fs::write(&later, "ssl = yes\n")?;
        install_tls(&cluster, "18", &names)?;
        assert!(fs::exists(&tls)? && cluster.restart()?);
        Ok(())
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
