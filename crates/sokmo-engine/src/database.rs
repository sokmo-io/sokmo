//! The PostgreSQL versions a server can have, and the ownership checks shared by root setup and the helper.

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

/// Creates the role and database `name` (the role owns the database) and sets the role's password,
/// as the `postgres` superuser. The role carries `owner` in its comment, so a second run for the same
/// site carries on where the first stopped, while a role or database of that name that Sokmo did not
/// make for this site stops the setup instead of being taken over.
pub fn database_sql(name: &str, password: &str, owner: &str) -> Result<String, &'static str> {
    if password.is_empty() || !password.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err("The database password must be letters and digits.");
    }
    let guard = ownership_sql(name, owner, true)?;
    let sql = format!(
        r#"{guard}
ALTER ROLE "{name}" WITH LOGIN PASSWORD '{password}';
SELECT format('CREATE DATABASE %I OWNER %I', '{name}', '{name}') WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = '{name}')\gexec
REVOKE ALL ON DATABASE "{name}" FROM PUBLIC;
GRANT ALL ON DATABASE "{name}" TO "{name}";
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
    RAISE EXCEPTION 'A role exists and Sokmo did not make it for this site';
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

/// Fixed read-only site report.
pub const DATABASE: &str = r"BEGIN READ ONLY;
SET LOCAL search_path = pg_catalog;
WITH tables AS MATERIALIZED (
    SELECT schemaname || '.' || relname AS name, pg_total_relation_size(relid) AS bytes
    FROM pg_stat_user_tables
)
SELECT json_build_object(
    'version', current_setting('server_version_num')::int / 10000,
    'bytes', pg_database_size(current_database()),
    'connections', (SELECT count(*) FROM pg_stat_activity
        WHERE datname = current_database() AND state = 'active' AND pid <> pg_backend_pid()),
    'tables', (SELECT count(*) FROM tables),
    'largest', ARRAY(SELECT row_to_json(t) FROM
        (SELECT * FROM tables WHERE bytes IS NOT NULL ORDER BY bytes DESC, name LIMIT 5) t)
);
COMMIT;
";

// The runner cuts lines at 16 KiB. Split JSON on character boundaries, including for UTF-8 errors.
/// Fixed read-only site report. Laravel for Rust and Laravel PHP name and type some queue columns
/// differently, so it looks at them first. Only PostgreSQL 16 and later can check JSON without an
/// error. For 15 it takes the names out of the text, and leaves out one with an escaped character.
pub const QUEUE: &str = r#"BEGIN ISOLATION LEVEL REPEATABLE READ, READ ONLY;
SET LOCAL search_path = pg_catalog;
SET LOCAL TIME ZONE 'UTC';
SELECT to_regclass('public.jobs') IS NOT NULL AND to_regclass('public.failed_jobs') IS NOT NULL AS ready \gset
\if :ready
SELECT CASE WHEN created.atttypid = 'timestamptz'::regtype OR created.atttypid = 'timestamp'::regtype
        THEN 'created_at' ELSE 'to_timestamp(created_at)' END AS created,
    CASE WHEN 'job_id' = ANY (failed.names) THEN 'job_id::text'
        WHEN 'uuid' = ANY (failed.names) THEN 'coalesce(uuid::text, id::text)' ELSE 'id::text' END AS job,
    CASE WHEN 'exception' = ANY (failed.names) THEN 'exception' ELSE 'error' END AS error,
    CASE WHEN current_setting('server_version_num')::int >= 160000
        THEN $$CASE WHEN pg_input_is_valid(payload, 'jsonb') THEN payload::jsonb END$$
        ELSE $$jsonb_build_object(
            'displayName', (regexp_match(payload,
                '"(?:displayName|display_name)"\s*:\s*("(?:[^"\\[:cntrl:]]|\\["\\/bfnrt])*")'))[1]::jsonb,
            'job', (regexp_match(payload,
                '"job"\s*:\s*("(?:[^"\\[:cntrl:]]|\\["\\/bfnrt])*")'))[1]::jsonb)$$ END AS data
FROM pg_attribute created, (
    SELECT array_agg(attname::text) AS names FROM pg_attribute
    WHERE attrelid = to_regclass('public.failed_jobs') AND attnum > 0 AND NOT attisdropped
) failed
WHERE created.attrelid = to_regclass('public.jobs') AND created.attname = 'created_at' \gset
WITH jobs AS (
    SELECT queue, count(*) FILTER (WHERE reserved_at IS NULL) AS pending,
        count(reserved_at) AS reserved, min(:created) FILTER (WHERE reserved_at IS NULL) AS oldest
    FROM public.jobs GROUP BY queue
), failures AS (
    SELECT queue, count(*) AS failed FROM public.failed_jobs GROUP BY queue
), counts AS (
    SELECT queue, coalesce(pending, 0) AS pending, coalesce(reserved, 0) AS reserved,
        coalesce(failed, 0) AS failed,
        CASE WHEN oldest IS NOT NULL THEN greatest(0, extract(epoch FROM now() - oldest)::bigint) END AS oldest_seconds
    FROM jobs FULL JOIN failures USING (queue) ORDER BY queue
), recent AS MATERIALIZED (
    SELECT id, :job AS job_id, queue, failed_at, left(:error, 8192) AS error,
        CASE WHEN octet_length(payload) <= 1048576 THEN :data END AS data
    FROM public.failed_jobs ORDER BY failed_at DESC, id DESC LIMIT 50
), details AS (
    SELECT job_id, queue, failed_at::timestamptz AS failed_at, error,
        left(coalesce(
            CASE WHEN jsonb_typeof(data->'displayName') = 'string' THEN data->>'displayName' END,
            CASE WHEN jsonb_typeof(data->'display_name') = 'string' THEN data->>'display_name' END,
            CASE WHEN jsonb_typeof(data->'job') = 'string' THEN data->>'job' END,
            'Unknown job'), 512) AS name
    FROM recent ORDER BY failed_at DESC, id DESC
), report AS MATERIALIZED (
    SELECT json_build_object('state', 'ready',
        'queues', ARRAY(SELECT row_to_json(c) FROM counts c),
        'failed', ARRAY(SELECT row_to_json(d) FROM details d))::text AS body
)
SELECT substr(body, pos, 3000) FROM report, generate_series(1, length(body), 3000) pos ORDER BY pos;
\else
SELECT json_build_object('state', 'missing', 'queues', json_build_array(), 'failed', json_build_array());
\endif
COMMIT;
"#;
