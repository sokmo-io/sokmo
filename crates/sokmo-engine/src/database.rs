//! PostgreSQL ownership checks shared by root setup and the helper.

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
