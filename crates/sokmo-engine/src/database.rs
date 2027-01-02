//! The database programs and versions a server can have, and the ownership checks shared by root setup and the helper.

use serde::{Deserialize, Serialize};

use crate::php::Day;

/// The PostgreSQL major versions a server may run, newest first: each one that postgresql.org still
/// repairs. `ops/provision/05-postgresql.sh` has the same list.
pub const POSTGRES_VERSIONS: [i16; 5] = [19, 18, 17, 16, 15];

/// The day of its last fixes, from <https://www.postgresql.org/support/versioning/>.
pub fn postgres_until(version: i16) -> Option<Day> {
    Some(match version {
        15 => (2027, 11, 11),
        16 => (2028, 11, 9),
        17 => (2029, 11, 8),
        18 => (2030, 11, 14),
        19 => (2031, 11, 19),
        _ => return None,
    })
}

/// What a new server can have on `today`: the versions that still get fixes, newest first.
pub fn postgres_offered(today: Day) -> impl Iterator<Item = i16> {
    let gets_fixes = move |version: &i16| postgres_until(*version).is_some_and(|until| today <= until);
    POSTGRES_VERSIONS.into_iter().filter(gets_fixes)
}

/// A database program that can keep the data of sites. A server has PostgreSQL, one of the other two,
/// or PostgreSQL beside one of them.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DatabaseKind {
    /// PostgreSQL, which every server for sites has.
    #[default]
    Postgresql,
    /// MySQL, from its own packages.
    Mysql,
    /// MariaDB, from its own packages.
    Mariadb,
}

impl DatabaseKind {
    /// Requests leave PostgreSQL out, so that an agent from before the other two understands them.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// All of them, in the order of a list.
    pub const ALL: [Self; 3] = [Self::Postgresql, Self::Mysql, Self::Mariadb];

    /// Its word in the database, in JSON and in addresses.
    pub fn key(self) -> &'static str {
        match self {
            Self::Postgresql => "postgresql",
            Self::Mysql => "mysql",
            Self::Mariadb => "mariadb",
        }
    }

    /// The kind with this [`DatabaseKind::key`].
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.key() == key)
    }

    /// Its name for a person.
    pub fn name(self) -> &'static str {
        match self {
            Self::Postgresql => "PostgreSQL",
            Self::Mysql => "MySQL",
            Self::Mariadb => "MariaDB",
        }
    }

    /// The port it listens on.
    pub fn port(self) -> u16 {
        match self {
            Self::Postgresql => 5432,
            Self::Mysql | Self::Mariadb => 3306,
        }
    }

    /// Laravel's name for the connection, for `DB_CONNECTION`.
    pub fn connection(self) -> &'static str {
        match self {
            Self::Postgresql => "pgsql",
            Self::Mysql => "mysql",
            Self::Mariadb => "mariadb",
        }
    }

    /// The versions a server may run, newest first. Of MySQL and MariaDB only those with long-term support.
    pub fn versions(self) -> &'static [&'static str] {
        match self {
            Self::Postgresql => &["19", "18", "17", "16", "15"],
            Self::Mysql => &["9.7", "8.4"],
            Self::Mariadb => &["12.3", "11.8"],
        }
    }

    /// The one that a server gets when nobody chooses.
    pub fn suggested(self) -> &'static str {
        match self {
            Self::Postgresql => "18",
            Self::Mysql => "9.7",
            Self::Mariadb => "12.3",
        }
    }

    /// The day of the last fixes of a version.
    pub fn until(self, version: &str) -> Option<Day> {
        match (self, version) {
            (Self::Postgresql, _) => postgres_until(version.parse().ok()?),
            (Self::Mysql, "9.7") => Some((2034, 4, 30)),
            (Self::Mysql, "8.4") => Some((2032, 4, 30)),
            (Self::Mariadb, "12.3") => Some((2029, 6, 12)),
            (Self::Mariadb, "11.8") => Some((2028, 6, 4)),
            _ => None,
        }
    }

    /// The versions that still get fixes on `today`, newest first.
    pub fn offered(self, today: Day) -> impl Iterator<Item = &'static str> {
        let gets_fixes = move |version: &&str| self.until(version).is_some_and(|until| today <= until);
        self.versions().iter().copied().filter(gets_fixes)
    }

    /// Whether both can run on one server. MySQL and MariaDB use the same folder, port and package names.
    pub fn fits_beside(self, other: Self) -> bool {
        self != other && (self == Self::Postgresql || other == Self::Postgresql)
    }
}

/// A database program on a server, as its agent sees it now.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DatabaseProgram {
    /// Which one.
    pub kind: DatabaseKind,
    /// The whole version, such as `9.7.4`.
    pub version: String,
    /// Whether its service runs.
    pub running: bool,
    /// What its processes hold in memory.
    pub memory_bytes: Option<u64>,
    /// The panel services on this server, sent once with PostgreSQL from agent 0.22.0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel_memory_bytes: Option<u64>,
    /// The most that Sokmo's settings let it take.
    pub memory_limit_bytes: Option<u64>,
    /// Connections that are open now.
    pub connections: Option<u32>,
    /// The most it takes.
    pub max_connections: Option<u32>,
}

/// A friendly or legacy database name.
pub fn is_identifier(name: &str) -> bool {
    crate::target::is_site_user(name)
}

/// Legacy database and role name from the row ID: `site_12`. A site's ID never changes and
/// no two sites share one, unlike names made from domains (`1.example.com` and `s-1.example.com`
/// once both became `s_1_example_com`).
pub fn database_name(site_id: u64) -> String {
    format!("site_{site_id}")
}

/// The first agent that makes every new database of a site in UTF-8. See [`IN_UTF8`].
pub const UTF8_AGENT: (u64, u64, u64) = (0, 17, 0);

/// The end of a `CREATE DATABASE` for `\gexec`, so that the new one is in UTF-8 on every server. A cluster that was made
/// with `LANG=C` is in SQL_ASCII, and its new databases would be too. Only a copy of `template0` may have another
/// encoding, and a locale fits only some of them: `C.UTF-8` is part of Ubuntu. A cluster in UTF-8 copies `template1`
/// as always, with its locale and all that a person added there. `ops/install.sh` has the same.
pub const IN_UTF8: &str = "CASE WHEN EXISTS (SELECT FROM pg_database \
    WHERE datname = 'template1' AND pg_encoding_to_char(encoding) = 'UTF8') THEN '' \
    ELSE ' TEMPLATE template0 ENCODING ''UTF8'' LOCALE_PROVIDER libc LOCALE ''C.UTF-8''' END";

/// Creates the role and database `name` (the role owns the database) and sets the role's password,
/// as the `postgres` superuser. The role carries `owner` in its comment, so a second run for the same
/// site carries on where the first stopped, while a role or database of that name that Sokmo did not
/// make for this site stops the setup instead of being taken over.
///
/// Even a slow or failed password statement stays out of the server's log. It comes last, so that an app
/// keeps its password when something before it fails.
pub fn database_sql(name: &str, password: &str, owner: &str) -> Result<String, &'static str> {
    if password.is_empty() || !password.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err("The database password must be letters and digits.");
    }
    let guard = ownership_sql(name, owner, true)?;
    let sql = format!(
        r#"SET log_statement = 'none';
SET log_min_duration_statement = -1;
SET log_min_duration_sample = -1;
SET log_min_error_statement = 'panic';
SET pg_stat_statements.track = 'none';
SET password_encryption = 'scram-sha-256';
{guard}
SELECT format('CREATE DATABASE %I OWNER %I', '{name}', '{name}') || {IN_UTF8} WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = '{name}')\gexec
REVOKE ALL ON DATABASE "{name}" FROM PUBLIC;
GRANT ALL ON DATABASE "{name}" TO "{name}";
ALTER ROLE "{name}" WITH LOGIN PASSWORD '{password}';
"#
    );

    Ok(sql)
}

/// Owner marks become part of a SQL literal.
pub fn valid_owner(owner: &str) -> bool {
    (1..=64).contains(&owner.len()) && owner.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Check the site's separate role and guard against peer access via an unrelated Unix name.
pub fn account_sql(site: &crate::SiteTarget, owner: &str, shared: bool) -> Result<String, &'static str> {
    let mut sql = ownership_sql(&site.database, owner, false)?;
    if !shared && site.user != site.database {
        sql.push_str(&unused_role_sql(&site.user)?);
    }
    Ok(sql)
}

/// A fresh registration cannot reclaim a retained role, even with the same owner mark.
pub fn unused_role_sql(name: &str) -> Result<String, &'static str> {
    if !is_identifier(name) {
        return Err("Invalid role name.");
    }
    Ok(format!(
        r#"DO $sokmo$
BEGIN
  IF EXISTS (SELECT FROM pg_roles WHERE rolname = '{name}') THEN
    RAISE EXCEPTION 'A role named {name} exists and Sokmo did not make it for this site';
  END IF;
END
$sokmo$;
"#
    ))
}

/// Check for peer login conflicts before touching the Unix account. Only database
/// creation may claim an absent role, in the same transaction as the check.
pub fn ownership_sql(name: &str, owner: &str, create: bool) -> Result<String, &'static str> {
    if !is_identifier(name) {
        return Err("Invalid database name.");
    }
    if !valid_owner(owner) {
        return Err("Invalid database owner mark.");
    }
    let mark = format!("sokmo:{owner}");

    let missing = if create {
        format!(
            r#"  ELSE
    EXECUTE format('CREATE ROLE %I LOGIN CONNECTION LIMIT 31', '{name}');
    EXECUTE format('COMMENT ON ROLE %I IS %L', '{name}', '{mark}');"#
        )
    } else {
        String::new()
    };
    let sql = format!(
        r#"DO $sokmo$
DECLARE note text;
BEGIN
  IF EXISTS (SELECT FROM pg_roles WHERE rolname = '{name}') THEN
    SELECT shobj_description(oid, 'pg_authid') INTO note FROM pg_roles WHERE rolname = '{name}';
    IF note IS DISTINCT FROM '{mark}' THEN
      RAISE EXCEPTION 'A PostgreSQL role named {name} already exists on this server and Sokmo did not make it for this site. Remove or rename it, then run the setup again.';
    END IF;
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = '{name}' AND rolconnlimit <> 31) THEN
      EXECUTE format('ALTER ROLE %I CONNECTION LIMIT 31', '{name}');
    END IF;
{missing}
  END IF;
  IF EXISTS (SELECT FROM pg_database d JOIN pg_roles r ON r.oid = d.datdba WHERE d.datname = '{name}' AND r.rolname <> '{name}') THEN
    RAISE EXCEPTION 'A PostgreSQL database named {name} already exists on this server with another owner. Remove or rename it, then run the setup again.';
  END IF;
END
$sokmo$;
"#
    );
    Ok(sql)
}

/// What the login of a person or a tool may do in a site's database.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginAccess {
    /// Looks at the data and changes nothing.
    Read,
    /// Can also add, change and delete rows.
    Write,
}

/// How many such logins one site can have.
pub const MAX_LOGINS: usize = 5;
/// The connections of one login. With all five of a site that is 15, beside the 31 of its app: two such
/// sites still fit in the 100 connections of the smallest server.
pub const LOGIN_CONNECTIONS: usize = 3;

/// `shop_monthly_report` for the site role `shop`. The part of its own starts with a letter, so it can
/// never be the `shop_2` that Sokmo gives to a second site.
pub fn is_login(site: &str, login: &str) -> bool {
    is_identifier(site)
        && login.len() <= 63
        && login
            .strip_prefix(site)
            .and_then(|rest| rest.strip_prefix('_'))
            .is_some_and(|own| {
                own.starts_with(|c: char| c.is_ascii_lowercase())
                    && own
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            })
}

/// The comment of each login of a site starts with this. Nothing without it is ever changed.
fn login_mark(owner: &str) -> String {
    format!("sokmo:{owner}:login:")
}

/// The marked logins of a site, or one of them, as a condition on `pg_roles r`.
fn marked(site: &str, owner: &str, login: Option<&str>) -> String {
    let one = login
        .map(|name| format!(" AND r.rolname = '{name}'"))
        .unwrap_or_default();
    let mark = login_mark(owner);
    format!("starts_with(r.rolname, '{site}_') AND starts_with(shobj_description(r.oid, 'pg_authid'), '{mark}'){one}")
}

fn valid_login(site: &str, owner: &str, login: Option<&str>) -> Result<(), &'static str> {
    if !is_identifier(site) {
        return Err("Invalid database name.");
    }
    if !valid_owner(owner) {
        return Err("Invalid database owner mark.");
    }
    if login.is_some_and(|name| !is_login(site, name)) {
        return Err("Invalid login name.");
    }
    Ok(())
}

/// The personal logins still enabled for this site, for the database inventory.
pub fn login_names_sql(site: &str, owner: &str) -> Result<String, &'static str> {
    valid_login(site, owner, None)?;
    let logins = marked(site, owner, None);
    Ok(format!(
        "ARRAY(SELECT r.rolname FROM pg_roles r WHERE r.rolcanlogin AND {logins} ORDER BY r.rolname)"
    ))
}

/// Makes a login with rights of its own on the site's data. It runs in the site's database, all or
/// nothing. The login is no member of the site's role, so it cannot make or drop a table, and cannot
/// change the app's password.
pub fn add_login_sql(
    site: &str,
    owner: &str,
    login: &str,
    access: LoginAccess,
    password: &str,
) -> Result<String, &'static str> {
    valid_login(site, owner, Some(login))?;
    if password.len() < 20 || !password.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err("The database password must be at least 20 letters and digits.");
    }
    let guard = ownership_sql(site, owner, false)?;
    let mark = login_mark(owner);
    let kind = match access {
        LoginAccess::Read => "read",
        LoginAccess::Write => "write",
    };
    let rights = login_rights_sql(site, owner)?;
    let all = marked(site, owner, None);
    Ok(format!(
        r#"BEGIN;
SET LOCAL lock_timeout = '10s';
SET LOCAL statement_timeout = '40s';
SET LOCAL password_encryption = 'scram-sha-256';
{guard}DO $sokmo$
BEGIN
  IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = '{site}') THEN
    RAISE EXCEPTION 'The site has no PostgreSQL role';
  END IF;
  IF EXISTS (SELECT FROM pg_roles WHERE rolname = '{login}') THEN
    RAISE EXCEPTION 'A PostgreSQL role named {login} already exists on this server';
  END IF;
  IF (SELECT count(*) FROM pg_roles r WHERE {all}) >= {MAX_LOGINS} THEN
    RAISE EXCEPTION 'This site has {MAX_LOGINS} database logins already';
  END IF;
END
$sokmo$;
CREATE ROLE "{login}" LOGIN NOINHERIT CONNECTION LIMIT {LOGIN_CONNECTIONS} PASSWORD '{password}';
COMMENT ON ROLE "{login}" IS '{mark}{kind}';
ALTER ROLE "{login}" SET statement_timeout = '5min';
ALTER ROLE "{login}" SET idle_in_transaction_session_timeout = '1min';
ALTER ROLE "{login}" SET idle_session_timeout = '1h';
{rights}COMMIT;
"#
    ))
}

/// Gives every login of the site its rights in the current database: on what is there, and on what
/// the site's role makes later, in every schema. A restored copy comes without them.
pub fn login_rights_sql(site: &str, owner: &str) -> Result<String, &'static str> {
    rights_sql(site, owner, LoginAccess::Write, CONNECT)
}

/// Prepare live objects while the copy is still closed to personal logins.
pub fn live_objects_sql(site: &str, owner: &str) -> Result<String, &'static str> {
    rights_sql(site, owner, LoginAccess::Write, "")
}

/// Open only after all writes, including grants on future objects, have gone.
pub fn copy_rights_sql(site: &str, owner: &str) -> Result<String, &'static str> {
    rights_sql(site, owner, LoginAccess::Read, CONNECT)
}

const CONNECT: &str = "EXECUTE format('GRANT CONNECT ON DATABASE %I TO %s', current_database(), everyone);";

// Ownership can change without taking a person's grants away. REVOKE can also just warn.
const WRITES: &str = "SELECT n.nspname, c.relname, c.relkind
    FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
    WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f', 'S') AND n.nspname NOT IN ('pg_catalog', 'information_schema')
    AND EXISTS (SELECT FROM unnest(people) person WHERE CASE WHEN c.relkind = 'S'
      THEN has_sequence_privilege(person, c.oid, 'USAGE, UPDATE')
      ELSE has_table_privilege(person, c.oid, 'INSERT, UPDATE, DELETE, TRUNCATE, TRIGGER')
        OR has_any_column_privilege(person, c.oid, 'INSERT, UPDATE') END)";

fn rights_sql(site: &str, owner: &str, limit: LoginAccess, connect: &str) -> Result<String, &'static str> {
    valid_login(site, owner, None)?;
    let logins = marked(site, owner, None);
    let revoke = match limit {
        LoginAccess::Write => String::new(),
        LoginAccess::Read => format!(
            r"IF writers IS NOT NULL THEN
    EXECUTE format('ALTER DEFAULT PRIVILEGES FOR ROLE %I REVOKE INSERT, UPDATE, DELETE ON TABLES FROM %s',
      '{site}', writers);
    EXECUTE format('ALTER DEFAULT PRIVILEGES FOR ROLE %I REVOKE USAGE ON SEQUENCES FROM %s', '{site}', writers);
    FOR item IN {WRITES} AND c.relowner = site AND c.relpersistence <> 't'
    LOOP
      EXECUTE format('REVOKE %s %I.%I FROM %s', CASE WHEN item.relkind = 'S' THEN 'USAGE ON SEQUENCE'
        ELSE 'INSERT, UPDATE, DELETE ON TABLE' END, item.nspname, item.relname, writers);
    END LOOP;
  END IF;
  IF EXISTS ({WRITES})
    OR EXISTS (SELECT FROM unnest(people) person WHERE has_database_privilege(person, current_database(), 'CREATE, TEMP')
      OR EXISTS (SELECT FROM pg_namespace n WHERE has_schema_privilege(person, n.oid, 'CREATE'))) THEN
    RAISE EXCEPTION 'Write access remains. Check the grants of the personal logins.';
  END IF;
  writers := NULL;"
        ),
    };
    Ok(format!(
        r#"DO $sokmo$
DECLARE
  site oid := (SELECT oid FROM pg_catalog.pg_roles WHERE rolname = '{site}');
  people oid[];
  writers text;
  everyone text;
  item record;
BEGIN
  PERFORM pg_catalog.set_config('search_path', 'pg_catalog', true);
  SELECT array_agg(r.oid), string_agg(quote_ident(r.rolname), ', '),
    string_agg(quote_ident(r.rolname), ', ') FILTER (WHERE shobj_description(r.oid, 'pg_authid') LIKE '%:write')
    INTO people, everyone, writers FROM pg_roles r WHERE r.rolcanlogin AND {logins};
  IF everyone IS NULL THEN
    RETURN;
  END IF;
  {revoke}
  EXECUTE format('ALTER DEFAULT PRIVILEGES FOR ROLE %I GRANT USAGE ON SCHEMAS TO %s', '{site}', everyone);
  FOR item IN SELECT nspname AS name FROM pg_namespace
    WHERE nspowner IN (site, 'pg_database_owner'::regrole) AND nspname NOT LIKE 'pg\_%'
  LOOP
    EXECUTE format('GRANT USAGE ON SCHEMA %I TO %s', item.name, everyone);
  END LOOP;
  EXECUTE format('ALTER DEFAULT PRIVILEGES FOR ROLE %I GRANT SELECT ON TABLES TO %s', '{site}', everyone);
  EXECUTE format('ALTER DEFAULT PRIVILEGES FOR ROLE %I GRANT SELECT ON SEQUENCES TO %s', '{site}', everyone);
  IF writers IS NOT NULL THEN
    EXECUTE format('ALTER DEFAULT PRIVILEGES FOR ROLE %I GRANT INSERT, UPDATE, DELETE ON TABLES TO %s',
      '{site}', writers);
    EXECUTE format('ALTER DEFAULT PRIVILEGES FOR ROLE %I GRANT USAGE ON SEQUENCES TO %s', '{site}', writers);
  END IF;
  FOR item IN SELECT n.nspname AS schema, c.relname AS name, c.relkind = 'S' AS sequence
    FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
    WHERE c.relowner = site AND c.relkind IN ('r', 'p', 'v', 'm', 'f', 'S') AND c.relpersistence <> 't'
  LOOP
    EXECUTE format('GRANT SELECT ON %s %I.%I TO %s',
      CASE WHEN item.sequence THEN 'SEQUENCE' ELSE 'TABLE' END, item.schema, item.name, everyone);
    IF writers IS NOT NULL THEN
      EXECUTE format('GRANT %s %I.%I TO %s', CASE WHEN item.sequence THEN 'USAGE ON SEQUENCE'
        ELSE 'INSERT, UPDATE, DELETE ON TABLE' END, item.schema, item.name, writers);
    END IF;
  END LOOP;
  {connect}
END
$sokmo$;
"#
    ))
}

/// Closes the site's logins, or one of them, and prints each database that still knows them. Without
/// [`release_logins_sql`] in all of those PostgreSQL refuses to drop the roles.
pub fn close_logins_sql(site: &str, owner: &str, login: Option<&str>) -> Result<String, &'static str> {
    valid_login(site, owner, login)?;
    let logins = marked(site, owner, login);
    Ok(format!(
        r"SELECT format('ALTER ROLE %I NOLOGIN', r.rolname) FROM pg_roles r WHERE {logins} \gexec
SELECT count(pg_terminate_backend(a.pid, 5000)) AS closed FROM pg_stat_activity a JOIN pg_roles r ON r.oid = a.usesysid WHERE {logins} \gset
SELECT DISTINCT d.datname FROM pg_shdepend s JOIN pg_database d ON d.oid = s.dbid JOIN pg_roles r ON r.oid = s.refobjid
WHERE s.refclassid = 'pg_authid'::regclass AND {logins};
"
    ))
}

/// Takes their rights away in the current database. Should one own something there, the site keeps it.
pub fn release_logins_sql(site: &str, owner: &str, login: Option<&str>) -> Result<String, &'static str> {
    valid_login(site, owner, login)?;
    let logins = marked(site, owner, login);
    Ok(format!(
        r"SET lock_timeout = '10s';
SELECT format('REASSIGN OWNED BY %I TO %I', r.rolname, '{site}') FROM pg_roles r WHERE {logins} \gexec
SELECT format('DROP OWNED BY %I', r.rolname) FROM pg_roles r WHERE {logins} \gexec
"
    ))
}

/// Removes the closed logins, with their right to connect.
pub fn drop_logins_sql(site: &str, owner: &str, login: Option<&str>) -> Result<String, &'static str> {
    let release = release_logins_sql(site, owner, login)?;
    let logins = marked(site, owner, login);
    Ok(format!(
        "{release}SELECT format('DROP ROLE %I', r.rolname) FROM pg_roles r WHERE {logins} \\gexec\n"
    ))
}

/// Fixed read-only site report.
pub const DATABASE: &str = r"BEGIN READ ONLY;
SET LOCAL lock_timeout = '3s';
SET LOCAL statement_timeout = '12s';
SET LOCAL search_path = pg_catalog;
WITH tables AS MATERIALIZED (
    SELECT schemaname || '.' || relname AS name, pg_total_relation_size(relid) AS bytes
    FROM pg_stat_user_tables
)
SELECT json_build_object(
    'version', current_setting('server_version_num')::int / 10000,
    'bytes', pg_database_size(current_database()),
    'encoding', current_setting('server_encoding'),
    'connections', (SELECT count(*) FROM pg_stat_activity
        WHERE datname = current_database() AND state = 'active' AND pid <> pg_backend_pid()),
    'tables', (SELECT count(*) FROM tables),
    'largest', ARRAY(SELECT row_to_json(t) FROM
        (SELECT * FROM tables WHERE bytes IS NOT NULL ORDER BY bytes DESC, name LIMIT 5) t)
);
COMMIT;
";

// The runner cuts lines at 16 KiB. Split JSON on character boundaries, including for UTF-8 errors.
/// What PostgreSQL says when something else holds a table for longer than a question waits.
pub const LOCKED: &str = "due to lock timeout";

/// Fixed read-only site report. Laravel for Rust and Laravel PHP name and type some queue columns
/// differently, so it looks at them first. Only PostgreSQL 16 and later can check JSON without an
/// error. For 15 it takes the names out of the text, and leaves out one with an escaped character.
/// An app can have one of the two tables only, and a table `jobs` can be something else, such as a job board. The
/// report reads nothing in the place of a table that is not there.
pub const QUEUE: &str = r#"BEGIN ISOLATION LEVEL REPEATABLE READ, READ ONLY;
SET LOCAL lock_timeout = '3s';
SET LOCAL statement_timeout = '12s';
SET LOCAL search_path = pg_catalog;
SET LOCAL TIME ZONE 'UTC';
SELECT waiting.there OR failed.there AS ready,
    array_to_json(array_remove(ARRAY[CASE WHEN NOT waiting.there THEN 'jobs' END,
        CASE WHEN NOT failed.there THEN 'failed_jobs' END], NULL)) AS missing,
    CASE WHEN waiting.there THEN 'public.jobs' ELSE '(SELECT NULL::text AS queue, NULL::int AS reserved_at,
        now() AS created_at WHERE false) none' END AS jobs,
    CASE WHEN failed.there THEN 'public.failed_jobs' ELSE '(SELECT 0 AS id, NULL::text AS queue, NULL::text AS payload,
        NULL::text AS error, now() AS failed_at WHERE false) none' END AS failures,
    CASE WHEN waiting.there AND NOT waiting.dated THEN 'to_timestamp(created_at)' ELSE 'created_at' END AS created,
    CASE WHEN 'job_id' = ANY (failed.names) THEN 'job_id::text'
        WHEN 'uuid' = ANY (failed.names) THEN 'coalesce(uuid::text, id::text)' ELSE 'id::text' END AS job,
    CASE WHEN 'exception' = ANY (failed.names) THEN 'exception' ELSE 'error' END AS error,
    CASE WHEN 'connection' = ANY (failed.names) THEN 'left(connection::text, 1024)' ELSE 'NULL::text' END AS came,
    CASE WHEN current_setting('server_version_num')::int >= 160000
        THEN $$CASE WHEN pg_input_is_valid(payload, 'jsonb') THEN payload::jsonb END$$
        ELSE $$jsonb_build_object(
            'displayName', (regexp_match(payload,
                '"(?:displayName|display_name)"\s*:\s*("(?:[^"\\[:cntrl:]]|\\["\\/bfnrt])*")'))[1]::jsonb,
            'job', (regexp_match(payload,
                '"job"\s*:\s*("(?:[^"\\[:cntrl:]]|\\["\\/bfnrt])*")'))[1]::jsonb)$$ END AS data
FROM (
    SELECT coalesce(array_agg(attname::text) @> '{queue,reserved_at,created_at}', false) AS there,
        coalesce(bool_or(attname = 'created_at' AND atttypid IN ('timestamptz'::regtype, 'timestamp'::regtype)), false)
            AS dated
    FROM pg_attribute WHERE attrelid = to_regclass('public.jobs') AND attnum > 0 AND NOT attisdropped
) waiting, (
    -- The names of a table that is not Laravel's own must not reach the question.
    SELECT there, CASE WHEN there THEN names END AS names
    FROM (
        SELECT names, coalesce(names @> '{id,queue,payload,failed_at}' AND names && '{exception,error}', false) AS there
        FROM (
            SELECT array_agg(attname::text) AS names FROM pg_attribute
            WHERE attrelid = to_regclass('public.failed_jobs') AND attnum > 0 AND NOT attisdropped
        ) columns
    ) checked
) failed \gset
\if :ready
WITH jobs AS (
    SELECT queue, count(*) FILTER (WHERE reserved_at IS NULL) AS pending,
        count(reserved_at) AS reserved, min(:created) FILTER (WHERE reserved_at IS NULL) AS oldest
    FROM :jobs GROUP BY queue
), failures AS (
    SELECT queue, count(*) AS failed FROM :failures GROUP BY queue
), counts AS (
    SELECT queue, coalesce(pending, 0) AS pending, coalesce(reserved, 0) AS reserved,
        coalesce(failed, 0) AS failed,
        CASE WHEN oldest IS NOT NULL THEN greatest(0, extract(epoch FROM now() - oldest)::bigint) END AS oldest_seconds
    FROM jobs FULL JOIN failures USING (queue) ORDER BY queue
), recent AS MATERIALIZED (
    SELECT id, :job AS job_id, :came AS connection, queue, failed_at, left(:error, 8192) AS error,
        CASE WHEN octet_length(payload) <= 1048576 THEN :data END AS data
    FROM :failures ORDER BY failed_at DESC, id DESC LIMIT 50
), details AS (
    SELECT job_id, connection, queue, failed_at::timestamptz AS failed_at, error,
        left(coalesce(
            CASE WHEN jsonb_typeof(data->'displayName') = 'string' THEN data->>'displayName' END,
            CASE WHEN jsonb_typeof(data->'display_name') = 'string' THEN data->>'display_name' END,
            CASE WHEN jsonb_typeof(data->'job') = 'string' THEN data->>'job' END,
            'Unknown job'), 512) AS name
    FROM recent ORDER BY failed_at DESC, id DESC
), origins AS (
    SELECT DISTINCT :came AS connection, queue FROM :failures LIMIT 51
), report AS MATERIALIZED (
    SELECT json_build_object('state', 'ready', 'missing_tables', :'missing'::json,
        'origins', ARRAY(SELECT row_to_json(o) FROM origins o),
        'queues', ARRAY(SELECT row_to_json(c) FROM counts c),
        'failed', ARRAY(SELECT row_to_json(d) FROM details d))::text AS body
)
SELECT substr(body, pos, 3000) FROM report, generate_series(1, length(body), 3000) pos ORDER BY pos;
\else
SELECT json_build_object('state', 'missing', 'missing_tables', :'missing'::json, 'queues', json_build_array(),
    'failed', json_build_array());
\endif
COMMIT;
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_offers_what_still_gets_fixes() {
        for kind in DatabaseKind::ALL {
            assert_eq!(DatabaseKind::from_key(kind.key()), Some(kind));
            assert_eq!(serde_json::to_value(kind).unwrap(), kind.key());
            assert!(kind.versions().iter().all(|version| kind.until(version).is_some()));
            assert!(kind.offered((2026, 12, 24)).any(|version| version == kind.suggested()));
        }
        let numbers: Vec<_> = POSTGRES_VERSIONS.iter().map(ToString::to_string).collect();
        assert_eq!(DatabaseKind::Postgresql.versions(), numbers);
        let mariadb = |day| DatabaseKind::Mariadb.offered(day).collect::<Vec<_>>();
        assert_eq!(mariadb((2028, 6, 4)), ["12.3", "11.8"]);
        assert_eq!(mariadb((2028, 6, 5)), ["12.3"]);
        assert_eq!(DatabaseKind::Mysql.until("8.0"), None);
    }

    #[test]
    fn mysql_and_mariadb_never_share_a_server() {
        use DatabaseKind::{Mariadb, Mysql, Postgresql};
        assert!(Postgresql.fits_beside(Mysql) && Mariadb.fits_beside(Postgresql));
        assert!(!Mysql.fits_beside(Mariadb) && !Mariadb.fits_beside(Mysql) && !Mysql.fits_beside(Mysql));
    }
}
