use super::Tuning;
use crate::host::Host;
use anyhow::{Context, Result, ensure};

fn version(host: &impl Host) -> Result<String> {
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
        matches!(v, "17" | "18" | "19") && online.next().is_none(),
        "Unexpected PostgreSQL clusters"
    );
    Ok(v.into())
}

pub(super) fn settings(v: &str, t: &Tuning, libraries: &str) -> String {
    let io = if v == "17" {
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

// The cluster owns conf.d. Resolve paths and replace files as postgres, never as root.
fn file(host: &impl Host, v: &str, operation: &str, input: &str) -> Result<String> {
    let script = r#"cd "$1"
file=50-sokmo.conf
test ! -L "$file"
case "$2" in
    read) if test -e "$file"; then printf +; cat "$file"; fi ;;
    write) tmp=$(mktemp .sokmo.XXXXXXXX)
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
            &format!("/etc/postgresql/{v}/main/conf.d"),
            operation,
        ],
        input.as_bytes(),
        &[0],
    )
}

pub fn configure(host: &impl Host, t: &Tuning) -> Result<()> {
    let v = version(host)?;
    let old = file(host, &v, "read", "")?;
    let previous = old.strip_prefix('+');
    let mut preload = libraries(host, &v)?;
    if !preload.iter().any(|name| name == STATS) {
        preload.push(STATS.into());
    }
    let desired = settings(&v, t, &preload.join(","));
    let changed = previous != Some(&desired);
    if changed {
        file(host, &v, "write", &desired)?;
    }
    let result = check(host, &v).and_then(|loaded| {
        if changed {
            host.exec("/usr/bin/pg_ctlcluster", &[&v, "main", "reload"])?;
        }
        Ok(loaded)
    });
    let loaded = match result {
        Err(error) if changed => {
            match previous {
                Some(text) => file(host, &v, "write", text)?,
                None => file(host, &v, "remove", "")?,
            };
            return Err(error.context("PostgreSQL rejected the configuration, previous file restored"));
        }
        result => result?,
    };
    ensure!(loaded, OVERRIDDEN);
    if pending(host)? {
        println!("PostgreSQL restart pending");
    }
    Ok(())
}

pub fn pending(host: &impl Host) -> Result<bool> {
    let sql = "SELECT EXISTS (SELECT FROM pg_settings WHERE pending_restart
        AND name IN ('shared_buffers','max_connections','shared_preload_libraries'))";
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
            "postgres",
            "-c",
            sql,
        ],
    )?;
    match result.trim() {
        "t" => Ok(true),
        "f" => Ok(false),
        _ => anyhow::bail!("Unexpected PostgreSQL restart status"),
    }
}

pub fn restart(host: &impl Host) -> Result<()> {
    let v = version(host)?;
    ensure!(pending(host)?, "No PostgreSQL restart pending");
    ensure!(check(host, &v)?, OVERRIDDEN);
    host.exec("/usr/bin/pg_ctlcluster", &[&v, "main", "restart"])?;
    ensure!(!pending(host)?, "PostgreSQL still requires a restart");
    Ok(())
}
