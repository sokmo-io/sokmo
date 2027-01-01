use super::*;
use sokmo_engine::database::{live_objects_sql, login_names_sql};

impl<H: Host> Restore<'_, H> {
    /// CONNECT must already be revoked when we drain existing sessions. Only then can we grant writes.
    pub(super) fn prepare_live(&self, copy: &str, oid: u32, missing_guard: Option<&str>) -> Result<String> {
        let DatabaseIdentity { name, owner, .. } = self.database;
        let people = login_names_sql(name, owner).map_err(anyhow::Error::msg)?;
        let rights = live_objects_sql(name, owner).map_err(anyhow::Error::msg)?;
        // A missing site's owner can also be holding a lock in the copy.
        let (guard, reset, sessions) = match missing_guard {
            Some(guard) => (
                guard.to_owned(),
                format!(r#"ALTER DATABASE "{copy}" RESET sokmo.preview;"#),
                "pid <> pg_backend_pid()".into(),
            ),
            None => (
                named(self.id) + &logins::copy_guard(self.database, &format!("d.oid = {oid}")),
                String::new(),
                format!("usename = ANY({people})"),
            ),
        };
        let active = format!("FROM pg_stat_activity WHERE datid = {oid} AND {sessions}");
        let sql = format!(
            r#"SET statement_timeout = 0;
{guard}
{reset}
REVOKE CONNECT ON DATABASE "{copy}" FROM PUBLIC;
SELECT format('REVOKE CONNECT ON DATABASE %I FROM %I', '{copy}', person) FROM unnest({people}) person \gexec
COMMIT;
{guard}
DO $close$ BEGIN
  PERFORM pg_terminate_backend(pid, 5000) {active};
  PERFORM pg_stat_clear_snapshot();
  IF EXISTS (SELECT FROM unnest({people}) person WHERE has_database_privilege(person, {oid}::oid, 'CONNECT'))
     OR EXISTS (SELECT {active}) THEN
    RAISE EXCEPTION 'The copy is still open. Check personal connections and retry.';
  END IF;
END $close$;
SET LOCAL lock_timeout = 0;
{rights}COMMIT;
\echo prepared
"#
        );
        query(self.host, copy, &sql)
    }

    pub(super) fn rename_while_closing(&self, mut closer: Child, sql: &str) -> Result<String> {
        let result = query(self.host, "postgres", sql);
        // Only a retry needs to wait for the previous helper.
        if result.is_ok() {
            let _ = std::thread::Builder::new().spawn(move || closer.wait());
        } else {
            let _ = closer.wait();
        }
        result
    }

    pub(super) fn switch_access(&self, copy: &str) -> Result<String> {
        let DatabaseIdentity { name, owner, .. } = self.database;
        let people = login_names_sql(name, owner).map_err(anyhow::Error::msg)?;
        Ok(format!(
            r#"ALTER DATABASE "{name}" RESET sokmo.preview;
ALTER DATABASE "{copy}" SET sokmo.preview = 'on';
REVOKE ALL ON DATABASE "{copy}" FROM PUBLIC;
SELECT format('GRANT CONNECT ON DATABASE %I TO %I', '{name}', person),
       format('REVOKE CONNECT ON DATABASE %I FROM %I', '{copy}', person)
 FROM unnest({people}) person \gexec
"#
        ))
    }
}
