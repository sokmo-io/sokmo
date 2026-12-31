use sokmo_engine::database::{login_names_sql, login_rights_sql};

use super::*;

// The maintenance database stays outside site dumps. Text keys give neither the role nor the
// database a dependency, and a later switch cannot copy or overwrite this job's proof.
pub(super) fn proved(host: &impl Host, cleanup: Cleanup, old: &str, condition: &str) -> Result<bool> {
    let sql = format!(
        r"{old} \gset old_
SELECT to_regclass('sokmo.missing_switches') IS NOT NULL AS recorded \gset
\if :recorded
SELECT :old_count + EXISTS (SELECT FROM sokmo.missing_switches WHERE {condition})::int;
\else
SELECT :old_count;
\endif
"
    );
    match query_for(host, &cleanup.seconds()?, "postgres", &sql)?.trim() {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => anyhow::bail!("Unexpected switch count from PostgreSQL"),
    }
}

impl<H: Host> Restore<'_, H> {
    pub(super) fn absent(&self, copy: &str, job: Option<&str>) -> Result<Option<JobProblem>> {
        let DatabaseIdentity { name, owner, .. } = self.database;
        if !copy.starts_with(&format!("{name}_before_")) {
            return Ok(None);
        }
        let mut condition = format!("owner = '{owner}' AND previous = '{copy}'");
        if let Some(job) = job {
            condition.push_str(&format!(" AND job = '{job}'"));
        }
        Ok(
            proved(self.host, Cleanup::Unit, "SELECT 0 AS count", &condition)?
                .then_some(JobProblem::NoPreviousDatabase),
        )
    }

    pub fn change(&self, copy: &str, keep_as: &str, allow_missing: bool) -> Result<Option<JobProblem>> {
        if !allow_missing {
            return self.switch(copy, keep_as);
        }
        let source = || super::super::sweep::source(self.host, self.database, true);
        let login = check!(source());
        let condition = format!(
            "job = '{}' AND owner = '{}' AND restored = '{copy}' AND previous = '{keep_as}'",
            self.id, self.database.owner
        );
        if proved(self.host, Cleanup::Unit, "SELECT 0 AS count", &condition)? {
            return Ok(None);
        }
        let Some(login) = login else {
            return Ok(Some(JobProblem::DatabaseAppeared));
        };
        let answer = self.promote(copy, keep_as, login);
        let failure = match answer.as_deref().map(str::trim) {
            Ok("switched") => return Ok(None),
            Ok("missing") => return Ok(Some(JobProblem::CopyMissing)),
            Ok("changed") => JobProblem::DatabaseNotOwned,
            _ if switch_happened(self.host, self.id, Cleanup::Unit)? => return Ok(None),
            _ => JobProblem::SwitchFailed,
        };
        // The name can be taken even between the guard and PostgreSQL's own rename check.
        Ok(Some(match check!(source()) {
            None => JobProblem::DatabaseAppeared,
            Some(_) => failure,
        }))
    }

    fn promote(&self, copy: &str, keep_as: &str, login: u32) -> Result<String> {
        let DatabaseIdentity { name, owner, .. } = self.database;
        let target = format!(
            "d.datname = '{copy}' AND d.datdba = {login} AND {}",
            crate::copies::marked(owner)
        );
        let lookup = format!("SELECT d.oid FROM pg_database d WHERE {target};");
        let answer = query(self.host, "postgres", &lookup)?;
        if answer.trim().is_empty() {
            return Ok("missing".into());
        }
        let oid: u32 = answer.trim().parse()?;
        let guard = format!(
            r"{}BEGIN;
SET LOCAL lock_timeout = '10s';
{}SELECT EXISTS (SELECT FROM pg_database d JOIN pg_shdescription m
 ON m.objoid = d.oid AND m.classoid = 'pg_database'::regclass
 WHERE {target} AND d.oid = {oid} FOR SHARE) AS ours \gset
\if :ours
\else
\echo missing
\quit
\endif
",
            named(self.id),
            Source::missing_guard(self.database, login),
        );

        // Somebody can hold a lock in the copy, and the rights below would wait for it.
        let close = format!(
            "SELECT count(pg_terminate_backend(a.pid)) FROM pg_stat_activity a JOIN pg_database d ON d.oid = a.datid
 WHERE d.oid = {oid} AND {target};"
        );
        query(self.host, "postgres", &close)?;

        // PostgreSQL cannot rename the connected database. Commit the local rights first,
        // keeping CONNECT out of that commit even if the rename never runs.
        let people = login_names_sql(name, owner).map_err(anyhow::Error::msg)?;
        let rights = login_rights_sql(name, owner).map_err(anyhow::Error::msg)?;
        let prepare = format!(
            r"{guard}{rights}SELECT format('REVOKE CONNECT ON DATABASE %I FROM %I', current_database(), person)
 FROM unnest({people}) person \gexec
COMMIT;
\echo prepared
"
        );
        let answer = query(self.host, copy, &prepare)?;
        if answer.trim() != "prepared" {
            return Ok(answer);
        }
        let sql = format!(
            r#"{guard}ALTER DATABASE "{copy}" RENAME TO "{name}";
COMMENT ON DATABASE "{name}" IS NULL;
REVOKE ALL ON DATABASE "{name}" FROM PUBLIC;
GRANT ALL ON DATABASE "{name}" TO "{name}";
SELECT format('GRANT CONNECT ON DATABASE %I TO %I', '{name}', person)
 FROM unnest({people}) person \gexec
CREATE SCHEMA IF NOT EXISTS sokmo;
CREATE TABLE IF NOT EXISTS sokmo.missing_switches (
 job uuid PRIMARY KEY, owner text NOT NULL, restored text NOT NULL, previous text NOT NULL
);
INSERT INTO sokmo.missing_switches VALUES ('{}', '{owner}', '{copy}', '{keep_as}');
COMMIT;
\echo switched
"#,
            self.id
        );
        let mut closer = self.close_while_named(copy, oid, None)?;
        let answer = query(self.host, "postgres", &sql);
        closer.wait()?;
        answer
    }
}
