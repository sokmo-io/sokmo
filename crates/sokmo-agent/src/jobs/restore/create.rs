use super::*;

/// The end of a `CREATE DATABASE` for `\gexec`: like the database in the row `d` of `pg_database`, whatever the cluster
/// has. The names of two columns depend on the version (`daticulocale` until 16, `daticurules` from 16), so they are
/// read as JSON. `ops/restore.sh` has the same.
const LIKE_THIS_ONE: &str = "format(' TEMPLATE template0 ENCODING %L LC_COLLATE %L LC_CTYPE %L', \
    pg_encoding_to_char(encoding), datcollate, datctype) || CASE datlocprovider \
    WHEN 'i' THEN ' LOCALE_PROVIDER icu ICU_LOCALE ' \
    || quote_literal(coalesce(to_jsonb(d)->>'datlocale', to_jsonb(d)->>'daticulocale')) \
    || coalesce(' ICU_RULES ' || quote_literal(to_jsonb(d)->>'daticurules'), '') \
    WHEN 'b' THEN ' LOCALE_PROVIDER builtin BUILTIN_LOCALE ' || quote_literal(to_jsonb(d)->>'datlocale') \
    ELSE ' LOCALE_PROVIDER libc' END";

pub(super) enum Source {
    Live,
    Backup { login: u32, locale: locale::Locale },
}

impl Source {
    // Lock the same login and its mark until membership, ownership or the final rename commits.
    pub(super) fn guard(&self, database: &DatabaseIdentity) -> String {
        let Self::Backup { login, .. } = self else {
            return String::new();
        };
        Self::missing_guard(database, *login)
    }

    pub(super) fn missing_guard(database: &DatabaseIdentity, login: u32) -> String {
        let DatabaseIdentity { name, owner, .. } = database;
        format!(
            r#"SELECT NOT EXISTS (SELECT FROM pg_database WHERE datname = '{name}')
 AND EXISTS (SELECT FROM pg_authid r JOIN pg_shdescription m
 ON m.objoid = r.oid AND m.classoid = 'pg_authid'::regclass
 WHERE r.oid = {login} AND r.rolname = '{name}' AND r.rolcanlogin
 AND m.description = 'sokmo:{owner}' FOR SHARE) AS owned \gset
\if :owned
\else
\echo changed
\quit
\endif
"#
        )
    }

    fn statement(&self, name: &str, site: &str) -> String {
        match self {
            Self::Live => format!(
                r#"SELECT 'CREATE DATABASE "{name}"' || {LIKE_THIS_ONE} FROM pg_database d WHERE datname = '{site}' \gexec"#
            ),
            Self::Backup { locale, .. } => format!(
                r#"\set ON_ERROR_STOP off
CREATE DATABASE "{name}" {};
\if :ERROR
\echo :SQLSTATE
\quit
\endif
\set ON_ERROR_STOP on"#,
                locale.sql()
            ),
        }
    }

    pub(super) fn check(&self, answer: &str) -> Result<()> {
        if matches!(self, Self::Live) {
            return Ok(());
        }
        match answer.trim() {
            "" => Ok(()),
            "changed" => Err(JobProblem::DatabaseNotOwned.into()),
            "22023" | "42809" | "0A000" | "42P17" => Err(JobProblem::DatabaseLocaleUnavailable.into()),
            _ => Err(JobProblem::DatabaseSetupFailed.into()),
        }
    }
}

impl<H: Host> Restore<'_, H> {
    /// Makes the empty database, and a login that has the rights of the site's role and no more.
    /// With a superuser's login, SQL inside a dump could become superuser too. The rows of the site's own tables that
    /// it hides from itself still count.
    ///
    /// It takes the place of the site's database, so it has the encoding and the locale of that one and not of the
    /// server. A database that never checked its text can hold some that is not UTF-8, and its backup still has to come
    /// back.
    pub(super) fn create(&self, special: &[String], source: &Source) -> Result<String> {
        const SETUP_SECONDS: &str = "60";
        let setup = JobProblem::DatabaseSetupFailed;
        clean(self.host, self.id, Cleanup::Work).context(setup)?;
        let password = random().context(setup)?;
        let (name, site) = (temporary(self.id), &self.database.name);
        let sql = format!(
            r#"{}BEGIN;
{guard}CREATE ROLE "{name}" LOGIN PASSWORD '{password}' CONNECTION LIMIT 5 BYPASSRLS IN ROLE "{site}";
ALTER ROLE "{name}" SET lc_messages = 'C';
COMMENT ON ROLE "{name}" IS '{mark}';
COMMIT;
{create}
COMMENT ON DATABASE "{name}" IS '{mark}';
REVOKE ALL ON DATABASE "{name}" FROM PUBLIC;
"#,
            named(self.id),
            guard = source.guard(self.database),
            create = source.statement(&name, site),
            mark = unfinished_mark(&self.database.owner, self.id),
        );
        let answer = query_for(self.host, SETUP_SECONDS, "postgres", &sql).context(setup)?;
        source.check(&answer)?;
        // The superuser adds these, so the site gets the database only after them. They go where `CREATE EXTENSION`
        // puts one that has no place of its own.
        let special: String = special
            .iter()
            .map(|extension| format!("CREATE EXTENSION \"{extension}\";\n"))
            .collect();
        let sql = format!(
            "SET search_path = public;\n{special}RESET search_path;\n\
             ALTER DATABASE \"{name}\" OWNER TO \"{site}\";\nGRANT ALL ON DATABASE \"{name}\" TO \"{site}\";\n"
        );
        let sql = match source {
            Source::Live => sql,
            Source::Backup { .. } => format!("BEGIN;\n{}{sql}COMMIT;\n", source.guard(self.database)),
        };
        let answer = query_for(self.host, SETUP_SECONDS, &name, &sql).context(setup)?;
        source.check(&answer)?;
        let login = signed_in(self.programs.port, &name, &name, &password);
        query_for(self.host, BUSY, "postgres", &format!("{login}SELECT 1;")).context(setup)?;
        Ok(password)
    }
}
