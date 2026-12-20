//! Remote commands the engine has no plan for: the site's PostgreSQL database, reading `APP_KEY`
//! back, the units' state, their journals and restarts.
//!
//! Every value placed in a script is validated first and then quoted with the engine's
//! [`quote`](sokmo_engine::shell::quote). Secrets travel on standard input, never in the script,
//! so they stay out of process lists.

use std::time::Duration;

use sokmo_engine::shell::quote;
use sokmo_engine::{RemoteCommand, Runner, SiteTarget};

use crate::models::DaemonKind;

/// What a command printed, and whether it exited with 0.
pub struct Captured {
    pub succeeded: bool,
    pub lines: Vec<String>,
    pub exit: String,
}

impl Captured {
    /// The last line printed, for error messages.
    pub fn last_line(&self) -> &str {
        self.lines
            .iter()
            .rev()
            .find(|line| !line.trim().is_empty())
            .map(String::as_str)
            .unwrap_or_default()
    }
}

/// Runs a command and collects its output (standard output and standard error, in order).
pub async fn capture(runner: &dyn Runner, command: &RemoteCommand) -> laravel::Result<Captured> {
    let mut running = runner.run(command).await?;
    let mut lines = Vec::new();
    while let Some(line) = running.next_line().await {
        lines.push(line.text);
    }
    let exit = running.wait().await?;

    Ok(Captured {
        succeeded: exit.success(),
        lines,
        exit: exit.describe(),
    })
}

/// A PostgreSQL identifier Sokmo made: lowercase letters, digits and `_`, starting with a letter.
pub fn is_identifier(name: &str) -> bool {
    (1..=63).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// The database and role name for a site, from its row ID: `site_12`. A site's ID never changes and
/// no two sites share one, unlike names made from domains (`1.example.com` and `s-1.example.com`
/// once both became `s_1_example_com`).
pub fn database_name(site_id: u64) -> String {
    format!("site_{site_id}")
}

/// Creates the role and database `name` (the role owns the database) and sets the role's password,
/// as the `postgres` superuser. The role carries `owner` in its comment, so a second run for the same
/// site carries on where the first stopped, while a role or database of that name that Sokmo did not
/// make for this site stops the setup instead of being taken over.
pub fn create_database(name: &str, password: &str, owner: &str) -> laravel::Result<RemoteCommand> {
    if !is_identifier(name) {
        return Err(laravel::Error::msg(format!(
            "{name:?} is not a database name Sokmo can use."
        )));
    }
    if password.is_empty() || !password.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(laravel::Error::msg("The database password must be letters and digits."));
    }
    if owner.is_empty() || !owner.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err(laravel::Error::msg(
            "The database owner mark must be letters, digits and dashes.",
        ));
    }
    let mark = format!("sokmo:{owner}");

    // `name`, `password` and `mark` are checked above; they are still quoted as SQL literals and
    // identifiers.
    let sql = format!(
        r#"DO $sokmo$
DECLARE note text;
BEGIN
  IF EXISTS (SELECT FROM pg_roles WHERE rolname = '{name}') THEN
    SELECT shobj_description(oid, 'pg_authid') INTO note FROM pg_roles WHERE rolname = '{name}';
    IF note IS DISTINCT FROM '{mark}' THEN
      RAISE EXCEPTION 'A PostgreSQL role named {name} already exists on this server and Sokmo did not make it for this site. Remove or rename it, then run the setup again.';
    END IF;
  ELSE
    EXECUTE format('CREATE ROLE %I LOGIN', '{name}');
    EXECUTE format('COMMENT ON ROLE %I IS %L', '{name}', '{mark}');
  END IF;
  IF EXISTS (SELECT FROM pg_database d JOIN pg_roles r ON r.oid = d.datdba WHERE d.datname = '{name}' AND r.rolname <> '{name}') THEN
    RAISE EXCEPTION 'A PostgreSQL database named {name} already exists on this server with another owner. Remove or rename it, then run the setup again.';
  END IF;
END
$sokmo$;
ALTER ROLE "{name}" WITH LOGIN PASSWORD '{password}';
SELECT format('CREATE DATABASE %I OWNER %I', '{name}', '{name}') WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = '{name}')\gexec
REVOKE ALL ON DATABASE "{name}" FROM PUBLIC;
GRANT ALL ON DATABASE "{name}" TO "{name}";
"#
    );

    Ok(RemoteCommand {
        key: "site.database".to_owned(),
        script: "set -eu\ncd /\nexec runuser -u postgres -- psql -X -q -v ON_ERROR_STOP=1 -d postgres\n".to_owned(),
        display: format!("create the PostgreSQL role and database {name}"),
        stdin: Some(sql.into_bytes()),
        timeout: Duration::from_secs(60),
    })
}

/// Prints the `APP_KEY=` line of the site's `shared/.env`, if it has one. Its output is a secret:
/// read it, never log it. It reads as the site's user, never as root: the site owns the file, so
/// it could be a link to a file only root may read.
pub fn read_app_key(site: &SiteTarget) -> RemoteCommand {
    let body = format!(
        // grep exits 1 for no match, which is fine, and 2 when it cannot read the file, which must
        // fail the command: the caller would otherwise save a new .env without the server's key.
        "set -eu\nf={}/shared/.env\nif [ -f \"$f\" ]; then\n  line=$(grep -E '^APP_KEY=' \"$f\" || [ $? -eq 1 ])\n  printf '%s\\n' \"$line\" | tail -n 1\nfi\n",
        quote(&site.base_dir)
    );
    RemoteCommand {
        key: "site.app_key".to_owned(),
        script: format!("set -eu\nexec runuser -u {} -- sh -c {}\n", site.user, quote(&body)),
        display: "read APP_KEY from shared/.env (not shown)".to_owned(),
        stdin: None,
        timeout: Duration::from_secs(30),
    }
}

/// `systemctl restart` for the web unit or every worker instance, then one state line: `active`
/// when all of them are, otherwise the first other state.
pub fn restart_unit(site: &SiteTarget, kind: DaemonKind) -> laravel::Result<RemoteCommand> {
    let units = units(site, kind)?;
    let quoted = units.iter().map(|unit| quote(unit)).collect::<Vec<_>>().join(" ");
    Ok(RemoteCommand {
        key: "site.restart".to_owned(),
        script: format!(
            "set -eu\nsystemctl restart {quoted}\nstate=active\nfor unit in {quoted}; do\n  \
             now=$(systemctl is-active \"$unit\" || true)\n  \
             if [ \"$state\" = active ] && [ \"$now\" != active ]; then state=$now; fi\ndone\necho \"$state\"\n"
        ),
        display: format!("systemctl restart {}", units.join(" ")),
        stdin: None,
        timeout: sokmo_engine::UNIT_RESTART_TIMEOUT,
    })
}

/// The state of the web unit and every worker instance, one `systemctl is-active` line each, then
/// `active` or `inactive` for whether the scheduler's cron entry is installed.
pub fn unit_states(site: &SiteTarget) -> RemoteCommand {
    let units = site.app_units();
    let cron = DaemonKind::Scheduler.unit_name(site.slug());
    RemoteCommand {
        key: "site.status".to_owned(),
        script: format!(
            "systemctl is-active {} || true\nif [ -f {} ]; then echo active; else echo inactive; fi\n",
            units.iter().map(|unit| quote(unit)).collect::<Vec<_>>().join(" "),
            quote(&cron)
        ),
        display: format!("systemctl is-active {}", units.join(" ")),
        stdin: None,
        timeout: Duration::from_secs(30),
    }
}

/// The last `lines` journal lines of one unit; the scheduler logs under its own tag.
pub fn journal(site: &SiteTarget, kind: DaemonKind, lines: u32) -> RemoteCommand {
    let tag = kind.journal_tag(site.slug());
    RemoteCommand {
        key: "site.journal".to_owned(),
        script: format!(
            "exec journalctl -t {} -n {} --no-pager -o short-iso\n",
            quote(&tag),
            lines.clamp(1, 500)
        ),
        display: format!("journalctl -t {tag} -n {lines}"),
        stdin: None,
        timeout: Duration::from_secs(30),
    }
}

fn units(site: &SiteTarget, kind: DaemonKind) -> laravel::Result<Vec<String>> {
    match kind {
        DaemonKind::Web => Ok(vec![site.web_unit()]),
        DaemonKind::Worker => Ok(site.worker_units()),
        DaemonKind::Scheduler => Err(laravel::Error::msg(
            "The scheduler runs from cron every minute, so there is nothing to restart.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn database_names_are_safe_identifiers() {
        assert_eq!(database_name(12), "site_12");
        let sql = String::from_utf8(
            create_database("site_12", "Pw123abc", "0193f2a1-7c4d")
                .unwrap()
                .stdin
                .unwrap(),
        )
        .unwrap();
        assert!(
            sql.contains("COMMENT ON ROLE %I IS %L', 'site_12', 'sokmo:0193f2a1-7c4d'"),
            "{sql}"
        );
        assert!(sql.contains("Sokmo did not make it for this site"), "{sql}");
        assert!(sql.contains(")\\gexec\n"), "{sql}");
        assert!(create_database("site_12", "Pw123abc", "x'; DROP ROLE postgres; --").is_err());
        assert!(is_identifier(&database_name(u64::MAX)));
        assert!(!is_identifier("x\"; DROP"));
        assert!(create_database("bad name", "pw", "owner").is_err());
        assert!(create_database("shop", "pw'--", "owner").is_err());
    }

    #[test]
    fn the_password_travels_on_stdin_only() {
        let command = create_database("shop_example_com", "Secr3tPassw0rd", "owner").unwrap();
        assert!(!command.script.contains("Secr3tPassw0rd"));
        assert!(!command.display.contains("Secr3tPassw0rd"));
        let sql = String::from_utf8(command.stdin.unwrap()).unwrap();
        assert!(sql.contains("ALTER ROLE \"shop_example_com\" WITH LOGIN PASSWORD 'Secr3tPassw0rd';"));
    }
}
