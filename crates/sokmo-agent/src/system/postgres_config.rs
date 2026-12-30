use super::{Tuning, start_again::clear_tries};
use crate::{database::listen::missing, host::Host, registry, remote_db::safely};
use anyhow::{Context, Result, ensure};
use sokmo_engine::database::{DatabaseKind, POSTGRES_VERSIONS};

pub(crate) fn version(host: &impl Host) -> Result<String> {
    let clusters = host.exec("/usr/bin/pg_lsclusters", &["--no-header"])?;
    let mut online = clusters.lines().filter_map(|line| {
        let mut fields = line.split_whitespace();
        let v = fields.next()?;
        (fields.next()? == "main"
            && fields.next()? == "5432"
            && fields.next()? == "online"
            && fields.next()? == "postgres")
            .then_some(v)
    });
    let v = online
        .next()
        .context("No online PostgreSQL main cluster on port 5432")?;
    ensure!(
        v.parse().is_ok_and(|major| POSTGRES_VERSIONS.contains(&major)) && online.next().is_none(),
        "Unexpected PostgreSQL clusters"
    );
    Ok(v.into())
}

pub(super) fn settings(v: &str, t: &Tuning, libraries: &str) -> String {
    // PostgreSQL 18 and later have a good value of their own.
    let io = if matches!(v, "15" | "16" | "17") {
        "effective_io_concurrency = 200\n"
    } else {
        ""
    };
    format!(
        "# Managed by Sokmo.
shared_buffers = {}MB
effective_cache_size = {}MB
work_mem = {}MB
maintenance_work_mem = {}MB
max_connections = {}
random_page_cost = 1.1
{io}wal_compression = zstd
checkpoint_timeout = 15min
max_wal_size = {}GB
log_min_duration_statement = 500ms
log_lock_waits = on
log_temp_files = 10MB
log_destination = 'stderr,syslog'
syslog_split_messages = off
syslog_sequence_numbers = off
shared_preload_libraries = '{libraries}'
track_io_timing = on
idle_in_transaction_session_timeout = 10min
jit = off
",
        t.buffers, t.cache, t.work, t.maintenance, t.connections, t.wal
    )
}

fn libraries(host: &impl Host, v: &str) -> Result<Vec<String>> {
    let preload = host.exec(
        "/usr/sbin/runuser",
        &[
            "-u",
            "postgres",
            "--",
            &format!("/usr/lib/postgresql/{v}/bin/postgres"),
            "-D",
            &format!("/etc/postgresql/{v}/main"),
            "-C",
            "shared_preload_libraries",
        ],
    )?;
    let mut names = Vec::new();
    for entry in preload.split(',') {
        let name = entry.trim().trim_matches(['\'', '"']).trim();
        ensure!(
            !name.contains(['\n', '\r', '\'', '\\']),
            "Unexpected preload library name"
        );
        if !name.is_empty() && !names.iter().any(|s| s == name) {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

const STATS: &str = "pg_stat_statements";
const OVERRIDDEN: &str = "shared_preload_libraries is set by another file; pg_stat_statements not loaded";

fn check(host: &impl Host, v: &str) -> Result<bool> {
    ensure!(
        host.exists(&format!("/usr/lib/postgresql/{v}/lib/pg_stat_statements.so"))?,
        "Check pg_stat_statements before restarting PostgreSQL"
    );
    Ok(libraries(host, v)?.iter().any(|name| name == STATS))
}

const TUNING: &str = "conf.d/50-sokmo.conf";

// The cluster owns its configuration directory. Resolve paths and replace files as postgres, never as root.
pub(crate) fn file(host: &impl Host, v: &str, name: &str, operation: &str, input: &str) -> Result<String> {
    let script = r#"cd "$1"
file=$3
test ! -L "$file"
if test "$2" = read && test "$file" = pg-server.key && test -e "$file"; then
    test "$(stat -c %a "$file")" = 600 || exit 0
fi
case "$2" in
    read) if test -e "$file"; then printf +; cat "$file"; fi ;;
    write) tmp=$(mktemp "$file.XXXXXXXX")
           trap 'rm -f "$tmp"' EXIT
           cat > "$tmp"
           mv -fT "$tmp" "$file" ;;
    remove) rm -f "$file" ;;
esac"#;
    host.run(
        "/usr/sbin/runuser",
        &[
            "-u",
            "postgres",
            "--",
            "/usr/bin/dash",
            "-ec",
            script,
            "pg-config",
            &format!("/etc/postgresql/{v}/main"),
            operation,
            name,
        ],
        input.as_bytes(),
        &[0],
    )
    .with_context(|| format!("Could not {operation} {name} in the settings of PostgreSQL"))
}

pub fn configure(host: &impl Host, t: &Tuning) -> Result<()> {
    ensure!(write(host, t, false)?, OVERRIDDEN);
    if pending(host)? {
        println!("PostgreSQL restart pending");
    }
    Ok(())
}

/// Gives PostgreSQL its settings, or the old ones again when it refuses them. Says whether it loads
/// `pg_stat_statements`. With `again` it has to read them also when the file has them already.
pub(super) fn write(host: &impl Host, t: &Tuning, again: bool) -> Result<bool> {
    let v = version(host)?;
    let old = file(host, &v, TUNING, "read", "")?;
    let previous = old.strip_prefix('+');
    let mut preload = libraries(host, &v)?;
    if !preload.iter().any(|name| name == STATS) {
        preload.push(STATS.into());
    }
    let desired = settings(&v, t, &preload.join(","));
    let changed = previous != Some(&desired);
    if changed {
        file(host, &v, TUNING, "write", &desired)?;
    }
    let result = check(host, &v).and_then(|loaded| {
        if changed || again {
            host.exec("/usr/bin/pg_ctlcluster", &[&v, "main", "reload"])?;
        }
        Ok(loaded)
    });
    match result {
        Err(error) if changed => {
            match previous {
                Some(text) => file(host, &v, TUNING, "write", text)?,
                None => file(host, &v, TUNING, "remove", "")?,
            };
            Err(error.context("PostgreSQL rejected the configuration, previous file restored"))
        }
        result => result,
    }
}

/// Settings that wait, or an address that the server got after the last start. PostgreSQL starts
/// without one that is not there, and its settings still name it.
pub fn pending(host: &impl Host) -> Result<bool> {
    Ok(ask(
        host,
        "SELECT EXISTS (SELECT FROM pg_settings WHERE pending_restart
        AND name IN ('listen_addresses','shared_buffers','max_connections','shared_preload_libraries'))",
    )? || !missing(host, DatabaseKind::Postgresql)?.is_empty())
}

/// Whether PostgreSQL has no database of an app and nobody is connected.
pub(super) fn unused(host: &impl Host) -> Result<bool> {
    if !crate::remote_db::addresses(host, DatabaseKind::Postgresql)?.is_empty() {
        return Ok(false);
    }
    ask(
        host,
        "SELECT NOT EXISTS (SELECT FROM pg_database WHERE datname NOT IN ('postgres','template0','template1'))
        AND NOT EXISTS (SELECT FROM pg_stat_activity
            WHERE backend_type = 'client backend' AND pid <> pg_backend_pid())",
    )
}

fn ask(host: &impl Host, sql: &str) -> Result<bool> {
    let result = host.exec(
        "/usr/sbin/runuser",
        &[
            "-u",
            "postgres",
            "--",
            "/usr/bin/psql",
            "-XAtq",
            "-p",
            "5432",
            "-d",
            &safely("postgres"),
            "-c",
            sql,
        ],
    )?;
    match result.trim() {
        "t" => Ok(true),
        "f" => Ok(false),
        _ => anyhow::bail!("Unexpected answer from PostgreSQL"),
    }
}

/// PostgreSQL does not start with a certificate and the key of another one. It says nothing before that:
/// while it runs, it goes on with the pair it has.
pub(crate) fn check_pair(host: &impl Host, v: &str) -> Result<()> {
    let script = r#"value() { "$1" -D "$2" -C "$3"; }
test "$(value "$1" "$2" ssl)" = on || { echo ok; exit; }
cert=$(value "$1" "$2" ssl_cert_file)
key=$(value "$1" "$2" ssl_key_file)
cd "$(value "$1" "$2" data_directory)"
# Only PostgreSQL knows the password of such a key.
if grep -q ENCRYPTED "$key"; then echo locked; exit; fi
cert=$(openssl x509 -in "$cert" -noout -pubkey)
key=$(openssl pkey -in "$key" -pubout)
if test -n "$cert" && test "$cert" = "$key"; then echo ok; else echo differ; fi"#;
    let said = host.exec(
        "/usr/sbin/runuser",
        &[
            "-u",
            "postgres",
            "--",
            "/usr/bin/dash",
            "-c",
            script,
            "pg-pair",
            &format!("/usr/lib/postgresql/{v}/bin/postgres"),
            &format!("/etc/postgresql/{v}/main"),
        ],
    )?;
    ensure!(
        said.trim() != "locked",
        "The key of PostgreSQL has a password, so Sokmo cannot check that it belongs to the certificate. With \
         another one, PostgreSQL would not start again. It was not restarted. If the two belong together, run this \
         on the server: pg_ctlcluster {v} main restart"
    );
    ensure!(
        said.trim() == "ok",
        "The certificate and the key of PostgreSQL do not belong together, so it would not start again. \
         It was not restarted"
    );
    Ok(())
}

pub fn restart(host: &impl Host) -> Result<()> {
    let v = version(host)?;
    let old = crate::updates::database_is_old(host, DatabaseKind::Postgresql).unwrap_or(false);
    ensure!(old || pending(host)?, "No PostgreSQL restart pending");
    // PostgreSQL would not start again with a mistake in its files, so this is always read.
    let loaded = check(host, &v)?;
    ensure!(loaded || old, OVERRIDDEN);
    check_pair(host, &v)?;
    clear_tries(host, &format!("postgresql@{v}-main.service"))?;
    host.exec("/usr/bin/pg_ctlcluster", &[&v, "main", "restart"])?;
    ensure!(!pending(host)?, "PostgreSQL still requires a restart");
    Ok(())
}

const IDENT: &str = "pg_ident.conf";
const HBA: &str = "pg_hba.conf";
const RELOAD: &str = "/var/lib/sokmo/peer-reload";

fn mapped_hba(current: &str) -> String {
    let mut result = String::new();
    for line in current.split_inclusive('\n') {
        let rule = line.split('#').next().unwrap().trim_end();
        let fields: Vec<_> = rule.split_whitespace().collect();
        if matches!(fields.as_slice(), ["local", _, _, "peer"]) {
            result.push_str(rule);
            result.push_str(" map=sokmo");
            result.push_str(&line[rule.len()..]);
        } else {
            result.push_str(line);
        }
    }
    result
}

fn ident(current: &str, mappings: &[(String, String, &str)]) -> String {
    let mut result = String::new();
    for line in current.lines() {
        if line.split_whitespace().next() != Some("sokmo") {
            result.push_str(line);
            result.push('\n');
        }
    }
    result.push_str("sokmo postgres postgres\n");
    for (user, role, _) in mappings {
        result.push_str(&format!("sokmo {user} {role}\n"));
    }
    result
}

// Check the files PostgreSQL actually parses, including any included rules. A role can
// still be absent between site apply and db create, but may never belong to another site.
fn validate_peer(host: &impl Host, mappings: &[(String, String, &str)]) -> Result<()> {
    let mut values = String::from("('postgres','postgres',NULL::text)");
    for (user, role, owner) in mappings {
        values.push_str(&format!(",('{user}','{role}','sokmo:{owner}')"));
    }
    let sql = format!(
        "WITH expected (os_name, role_name, mark) AS (VALUES {values}),
        actual AS (SELECT sys_name, pg_username FROM pg_ident_file_mappings WHERE map_name = 'sokmo')
        SELECT NOT EXISTS (SELECT FROM pg_ident_file_mappings WHERE error IS NOT NULL)
        AND NOT EXISTS (SELECT FROM pg_hba_file_rules WHERE error IS NOT NULL OR
            (type = 'local' AND auth_method NOT IN ('peer','scram-sha-256','reject')) OR
            (type = 'local' AND auth_method = 'peer' AND options IS DISTINCT FROM ARRAY['map=sokmo']))
        AND NOT EXISTS (SELECT FROM expected e FULL JOIN actual a
            ON e.os_name = a.sys_name AND e.role_name = a.pg_username
            WHERE e.os_name IS NULL OR a.sys_name IS NULL)
        AND NOT EXISTS (SELECT FROM expected e JOIN pg_roles r ON r.rolname = e.role_name
            WHERE e.mark IS NOT NULL AND shobj_description(r.oid, 'pg_authid') IS DISTINCT FROM e.mark);"
    );
    let output = host.run(
        "/usr/sbin/runuser",
        &[
            "-u",
            "postgres",
            "--",
            "/usr/bin/psql",
            "-XAtq",
            "-p",
            "5432",
            "-d",
            &safely("postgres"),
            "-v",
            "ON_ERROR_STOP=1",
        ],
        sql.as_bytes(),
        &[0],
    )?;
    ensure!(
        output.trim() == "t",
        "Invalid PostgreSQL peer rules, mappings or site role ownership"
    );
    Ok(())
}

pub fn peer<'a>(host: &impl Host, records: impl IntoIterator<Item = &'a registry::Record>) -> Result<()> {
    if !super::role(host)?.needs("postgresql") {
        return Ok(());
    }
    let mut mappings = Vec::new();
    for record in records {
        if host.exists(&registry::removing(record.site.id))? {
            continue;
        }
        let site = record.site.target()?;
        let entry = host.exec("/usr/bin/getent", &["passwd", &site.user])?;
        let mut fields = entry.split(':');
        ensure!(
            record.user == site.user
                && record.uid != 0
                && fields.next() == Some(site.user.as_str())
                && fields.nth(1).and_then(|uid| uid.parse().ok()) == Some(record.uid),
            "UID mismatch for {}",
            site.user
        );
        mappings.push((site.user, site.database, record.site.owner.as_str()));
    }
    mappings.sort_unstable();
    let v = version(host)?;
    let read = |name| -> Result<String> {
        let data = file(host, &v, name, "read", "")?;
        Ok(data
            .strip_prefix('+')
            .with_context(|| format!("Missing {name}"))?
            .to_owned())
    };
    let old_ident = read(IDENT)?;
    let old_hba = read(HBA)?;
    let changes = [
        (IDENT, &old_ident, ident(&old_ident, &mappings)),
        (HBA, &old_hba, mapped_hba(&old_hba)),
    ];
    let mut restore = Vec::new();
    let result = (|| {
        for (name, old, new) in &changes {
            if *old != new {
                if restore.is_empty() {
                    host.save(RELOAD, b"1")?;
                }
                file(host, &v, name, "write", new)?;
                restore.push((*name, *old));
            }
        }
        validate_peer(host, &mappings)?;
        if host.exists(RELOAD)? {
            host.exec("/usr/bin/pg_ctlcluster", &[&v, "main", "reload"])?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        for (name, old) in restore.into_iter().rev() {
            file(host, &v, name, "write", old)?;
        }
        return Err(error);
    }
    if host.exists(RELOAD)? {
        host.install(RELOAD, None)?;
    }
    Ok(())
}
