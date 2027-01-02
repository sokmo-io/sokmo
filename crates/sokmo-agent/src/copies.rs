//! Says which copies of a site's database there are, and guards them when the site goes. See
//! [`sokmo_engine::copies`].
//!
//! Everything here first asks whose the role with the site's name is. Without the mark of this site there is no
//! answer at all, so a panel hears nothing about the site of another one.

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use sokmo_engine::agent::DatabaseIdentity;
use sokmo_engine::copies::{
    AgreedCopy, AskCopies, COPIES_NOT_CONFIRMED, DatabaseCopies, DatabaseCopy, NO_SUCH_DATABASE, OTHERS_OF_ROLE,
    unfinished_mark, valid_copies,
};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::job::{job_id_time, plain_line};
use sokmo_engine::restore::is_copy_name;

use crate::database::{ask_for, sites};
use crate::host::Host;
use crate::jobs::{self, temporary};
use crate::remote_db::{query, query_for};

/// How long the program may think, in seconds. A page waits for this.
const LOOK: &str = "12";
/// The sizes come from the files of each database, which can be many. The names matter more.
const SIZES: &str = "8";

/// `d` is a database, and `r` the role that owns it.
const OWNED: &str = "FROM pg_database d JOIN pg_roles r ON r.oid = d.datdba";

#[derive(Deserialize)]
struct Look {
    known: bool,
    live: bool,
    logins: Vec<String>,
    copies: Vec<Marked>,
    unmarked: Vec<String>,
    unfinished: Vec<String>,
    others: Vec<String>,
    working: bool,
}

#[derive(Deserialize)]
struct Marked {
    name: String,
    job: String,
}

#[derive(Deserialize)]
struct Size {
    name: String,
    bytes: u64,
}

#[derive(Deserialize)]
struct Owned {
    name: String,
    /// What follows the mark of the site. `None`: it has no mark of a finished copy.
    job: Option<String>,
}

pub fn execute(host: &impl Host, data: &[u8]) -> Result<DatabaseCopies> {
    let ask: AskCopies = serde_json::from_slice(data).map_err(|_| anyhow::anyhow!("Invalid request"))?;
    ensure!(ask.valid(), "Invalid request");
    look(host, &ask)
}

fn look(host: &impl Host, ask: &AskCopies) -> Result<DatabaseCopies> {
    if ask.database.kind != DatabaseKind::Postgresql {
        return look_elsewhere(host, ask);
    }
    let DatabaseIdentity { name, owner, .. } = &ask.database;
    let job = ask.job.as_deref().map(temporary).unwrap_or_default();
    let marked = format!("r.rolname = '{name}' AND {}", marked(owner));
    let unfinished = Unfinished::of(&ask.database);
    let named = format!("(starts_with(d.datname, '{name}_restored_') OR starts_with(d.datname, '{name}_before_'))");
    let answer = query_for(
        host,
        LOOK,
        "postgres",
        &format!(
            "SELECT json_build_object(
    'known', EXISTS (SELECT FROM pg_roles WHERE rolname = '{name}'
        AND shobj_description(oid, 'pg_authid') = 'sokmo:{owner}'),
    'live', EXISTS (SELECT {OWNED} WHERE d.datname = '{name}' AND r.rolname = '{name}'),
    'logins', {logins},
    'copies', (SELECT coalesce(json_agg(json_build_object('name', d.datname,
            'job', {job_of_mark}) ORDER BY d.datname), '[]')
        {OWNED} WHERE {marked}),
    'unmarked', (SELECT coalesce(json_agg(d.datname ORDER BY d.datname), '[]')
        {OWNED} WHERE {named} AND NOT ({marked})),
    'unfinished', (SELECT coalesce(json_agg(name ORDER BY name), '[]') FROM (
        SELECT d.datname AS name {OWNED} WHERE {database}
        UNION
        SELECT login.rolname FROM pg_roles login WHERE {login}) AS left_over),
    'others', (SELECT coalesce(json_agg(d.datname ORDER BY d.datname), '[]') {OWNED}
        WHERE r.rolname = '{name}' AND d.datname <> '{name}' AND NOT ({marked}) AND NOT {database}),
    'working', {sessions});",
            logins = sokmo_engine::database::login_names_sql(name, owner).map_err(anyhow::Error::msg)?,
            job_of_mark = after_mark(owner),
            database = unfinished.database,
            login = unfinished.login,
            sessions = working_sql(&job),
        ),
    )?;
    let look: Look = serde_json::from_str(answer.trim()).context("Unexpected answer of PostgreSQL")?;
    ensure!(look.known, NO_SUCH_DATABASE);
    let sizes = format!(
        "SELECT json_build_object('name', d.datname, 'bytes', pg_database_size(d.oid)) {OWNED} WHERE {marked};"
    );
    let sizes = if look.copies.is_empty() {
        String::new()
    } else {
        query_for(host, SIZES, "postgres", &sizes).unwrap_or_default()
    };
    let sizes: Vec<Size> = sizes
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let copies = look.copies.into_iter().map(|copy| DatabaseCopy {
        bytes: sizes.iter().find(|size| size.name == copy.name).map(|size| size.bytes),
        job: copy.job,
        name: copy.name,
    });
    let unit = match &ask.job {
        Some(job) => jobs::works(host, job)?,
        None => false,
    };
    Ok(DatabaseCopies {
        live: look.live,
        logins: Some(look.logins),
        copies: Some(copies.collect()),
        unmarked: look
            .unmarked
            .into_iter()
            .filter(|copy| is_copy_name(copy, name))
            .collect(),
        unfinished: look.unfinished.iter().filter_map(|name| job_of(name)).collect(),
        others: look.others.iter().map(|name| plain_line(name)).collect(),
        working: look.working || unit,
        promoted: ask.job.as_deref().and_then(|id| {
            let stamp = "[0-9]{8}_[0-9]{6}";
            let condition = format!(
                "job = '{id}' AND owner = '{owner}' AND restored ~ '^{name}_restored_{stamp}$' \
                 AND previous ~ '^{name}_before_{stamp}$'"
            );
            switch_proved(host, "3", "SELECT 0 AS count", &condition).ok()
        }),
    })
}

// The maintenance database stays outside site dumps. Text keys give neither the role nor the
// database a dependency, and a later switch cannot copy or overwrite this job's proof.
pub(crate) fn switch_proved(host: &impl Host, seconds: &str, old: &str, condition: &str) -> Result<bool> {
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
    match query_for(host, seconds, "postgres", &sql)?.trim() {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => bail!("Unexpected switch count from PostgreSQL"),
    }
}

/// In MySQL and MariaDB the mark of a copy is on its account, and nothing here reads it yet. So nobody knows.
fn look_elsewhere(host: &impl Host, ask: &AskCopies) -> Result<DatabaseCopies> {
    sites::known(host, &ask.database).context(NO_SUCH_DATABASE)?;
    let name = &ask.database.name;
    let sql = format!("SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name = '{name}';");
    Ok(DatabaseCopies {
        live: ask_for(host, &sql, LOOK)?.trim() == "1",
        working: match &ask.job {
            Some(job) => jobs::works(host, job)?,
            None => false,
        },
        ..DatabaseCopies::default()
    })
}

/// The comment of the database `d`.
const COMMENT: &str = "coalesce(shobj_description(d.oid, 'pg_database'), '')";
/// The ID of a job as Sokmo writes it, like [`job_id_time`].
const JOB: &str = "^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$";
/// A name of [`temporary`]. It proves nothing.
const TEMPORARY: &str = "^sokmo_restore_[0-9a-f]{32}$";
/// Whether the database `d` has the mark of a finished copy, of any site and any job. It gets the mark together
/// with its name, and keeps it when somebody renames it.
pub const FINISHED: &str = "(coalesce(shobj_description(d.oid, 'pg_database'), '') LIKE 'sokmo:%:%')";

/// What stands after the mark of the site in the comment of `d`: the job, for a finished copy.
fn after_mark(owner: &str) -> String {
    format!("substr({COMMENT}, {})", format!("sokmo:{owner}:").len() + 1)
}

/// Whether `d` has the whole mark of a finished copy of the site with this owner.
pub(crate) fn marked(owner: &str) -> String {
    format!(
        "(starts_with({COMMENT}, 'sokmo:{owner}:') AND {} ~ '{JOB}')",
        after_mark(owner)
    )
}

/// How PostgreSQL proves that something is what a restore of this site has not finished. A name is no proof: the
/// restore writes [`unfinished_mark`] on both.
pub struct Unfinished {
    /// About the database `d` of the role `r`. For a moment it still belongs to the superuser, and for another one
    /// only the login beside it has the mark.
    pub database: String,
    /// About the role `login`, which has the rights of the site.
    pub login: String,
}

impl Unfinished {
    pub fn of(site: &DatabaseIdentity) -> Self {
        let name = &site.name;
        let mark = unfinished_mark(&site.owner, "");
        let id = |of: &str| format!("substr({of}, {})", temporary("").len() + 1);
        let login = format!(
            "(login.rolname ~ '{TEMPORARY}'
        AND coalesce(shobj_description(login.oid, 'pg_authid'), '') = '{mark}' || {}
        AND EXISTS (SELECT FROM pg_auth_members m JOIN pg_roles s ON s.oid = m.roleid
            WHERE m.member = login.oid AND s.rolname = '{name}'))",
            id("login.rolname")
        );
        let database = format!(
            "(d.datname ~ '{TEMPORARY}' AND NOT {FINISHED} AND (r.rolname = '{name}' OR r.rolsuper)
        AND ({COMMENT} = '{mark}' || {}
            OR EXISTS (SELECT FROM pg_roles login WHERE login.rolname = d.datname AND {login})))",
            id("d.datname")
        );
        Self { database, login }
    }
}

/// Whether PostgreSQL still does something for the job with this name. Everybody chooses the name of their own
/// session, so one that only has the name counts when it is of a superuser.
pub fn working_sql(temporary: &str) -> String {
    format!(
        "EXISTS (SELECT FROM pg_stat_activity a JOIN pg_roles s ON s.oid = a.usesysid
        WHERE '{temporary}' <> '' AND (s.rolname = '{temporary}'
            OR (s.rolsuper AND a.application_name = '{temporary}')))"
    )
}

/// `sokmo_restore_` and an ID without its dashes, as the ID.
fn job_of(name: &str) -> Option<String> {
    let id = name.strip_prefix(&temporary(""))?;
    let id = [
        id.get(..8)?,
        id.get(8..12)?,
        id.get(12..16)?,
        id.get(16..20)?,
        id.get(20..)?,
    ]
    .join("-");
    job_id_time(&id).map(|_| id)
}

/// Refuses to delete the database of a site while its role has another one that nobody agreed to delete. Nothing
/// has to be there: a removal that was cut off comes here again. A role of another site is refused by what
/// closes it, without a word about its databases.
pub fn confirmed(host: &impl Host, site: &DatabaseIdentity, copies: &[AgreedCopy]) -> Result<()> {
    ensure!(
        site.valid() && valid_copies(copies, &site.name),
        "Invalid list of copies"
    );
    if site.kind != DatabaseKind::Postgresql {
        return Ok(());
    }
    let DatabaseIdentity { name, owner, .. } = site;
    let sql = format!(
        "SELECT json_build_object('name', d.datname, 'job', CASE WHEN {} THEN {} END)
{OWNED} WHERE r.rolname = '{name}' AND shobj_description(r.oid, 'pg_authid') = 'sokmo:{owner}'
    AND d.datname <> '{name}' ORDER BY d.datname;",
        marked(owner),
        after_mark(owner),
    );
    let (mut unseen, mut others) = (Vec::new(), Vec::new());
    for line in query(host, "postgres", &sql)?
        .lines()
        .filter(|line| !line.trim().is_empty())
    {
        let database: Owned = serde_json::from_str(line).context("Unexpected answer of PostgreSQL")?;
        let name = plain_line(&database.name);
        let Some(job) = database.job else {
            others.push(name);
            continue;
        };
        let copy = DatabaseCopy {
            name: database.name,
            job,
            bytes: None,
        };
        if !copy.is_among(copies) {
            unseen.push(name);
        }
    }
    if !unseen.is_empty() {
        bail!("{COPIES_NOT_CONFIRMED}: {}", unseen.join(", "));
    }
    if !others.is_empty() {
        bail!("{OTHERS_OF_ROLE}: {}", others.join(", "));
    }
    Ok(())
}

/// Deletes the database of a site, these copies of it, and its role. The names are proved once more in the same
/// statement. Returns what is gone by that.
pub fn delete(host: &impl Host, site: &DatabaseIdentity, copies: &[AgreedCopy]) -> Result<Vec<String>> {
    let DatabaseIdentity { name, owner, .. } = site;
    let list = |of: &dyn Fn(&AgreedCopy) -> String| {
        let list: Vec<_> = copies.iter().map(|copy| format!("'{}'", of(copy))).collect();
        format!("ARRAY[{}]::text[]", list.join(", "))
    };
    let names = list(&|copy| copy.name.clone());
    let agreed = format!(
        "{OWNED} WHERE r.rolname = '{name}' AND shobj_description(r.oid, 'pg_authid') = 'sokmo:{owner}'
    AND EXISTS (SELECT FROM unnest({names}, {}) AS agreed(name, mark)
    WHERE agreed.name = d.datname AND agreed.mark = {COMMENT})",
        list(&|copy| format!("sokmo:{owner}:{}", copy.job))
    );
    // The role cannot go while it owns a copy.
    let sql = format!(
        "SELECT json_agg(d.datname ORDER BY d.datname) {agreed} OR d.datname = '{name}';
SELECT format('DROP DATABASE %I WITH (FORCE)', d.datname) {agreed} \\gexec
DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE);
DROP ROLE IF EXISTS \"{name}\";
SELECT json_agg(d.datname) FROM pg_database d WHERE d.datname = '{name}' OR d.datname = ANY ({names});
"
    );
    let said = query(host, "postgres", &sql)?;
    // They are gone already, so an answer that nobody can read is no error.
    let mut said = said
        .lines()
        .map(|line| serde_json::from_str::<Vec<String>>(line).unwrap_or_default());
    let (before, left) = (said.next().unwrap_or_default(), said.next().unwrap_or_default());
    Ok(before.into_iter().filter(|name| !left.contains(name)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_inventory_reads_only_the_promotion_of_this_job_and_database() -> Result<()> {
        const JOB: &str = "019b4d3c-7a00-7c3e-9b1a-0123456789ab";
        const OTHER: &str = "019b4d3c-7a00-7c3e-9b1a-0123456789ac";
        struct Postgres(Option<&'static str>);

        impl Host for Postgres {
            fn run(&self, _: &str, args: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
                if args.contains(&"--property=ActiveState") {
                    return Ok("inactive".into());
                }
                assert!(args.last().unwrap().starts_with("dbname=postgres "));
                let sql = std::str::from_utf8(input)?;
                assert!(sql.starts_with("SELECT ") && !sql.contains("CREATE ") && !sql.contains("ALTER "));
                if sql.contains("json_build_object") {
                    return Ok(r#"{"known":true,"live":true,"copies":[],"unmarked":[],"unfinished":[],
                        "others":[],"working":false,"logins":[]}"#
                        .into());
                }
                assert!(sql.contains("to_regclass('sokmo.missing_switches')"));
                assert!(sql.contains("owner = 'owner-1'") && sql.contains("^shop_restored_"));
                assert!(sql.contains("^shop_before_"));
                let job = self.0.context("cannot read the proof")?;
                Ok(u8::from(sql.contains(&format!("job = '{job}'"))).to_string())
            }
        }

        let ask = serde_json::json!({"database":{"name":"shop","owner":"owner-1"},"job":JOB});
        for (record, expected) in [
            (Some(JOB), Some(true)),
            (Some(""), Some(false)),
            (None, None),
            (Some(OTHER), Some(false)),
        ] {
            let answer = execute(&Postgres(record), &serde_json::to_vec(&ask)?)?;
            assert_eq!(answer.promoted, expected, "{record:?}");
        }
        Ok(())
    }

    #[test]
    fn the_name_of_a_temporary_database_has_the_id_of_its_job() {
        let id = "019b4d3c-7a00-7c3e-9b1a-0123456789ab";
        assert_eq!(job_of(&temporary(id)).as_deref(), Some(id));
        for name in [
            "",
            "sokmo_restore_",
            "sokmo_restore_019b4d3c",
            "sokmo_restore_é19b4d3c7a007c3e9b1a0123456789a",
        ] {
            assert_eq!(job_of(name), None, "{name}");
        }
    }

    #[test]
    fn a_role_left_at_nologin_is_excluded_from_the_inventory_but_can_still_be_removed() {
        use sokmo_engine::database::{close_logins_sql, drop_logins_sql, login_names_sql};

        let close = close_logins_sql("shop", "owner-1", None).unwrap();
        let list = login_names_sql("shop", "owner-1").unwrap();
        let drop = drop_logins_sql("shop", "owner-1", None).unwrap();
        assert!(close.contains("ALTER ROLE %I NOLOGIN"));
        assert!(list.contains("WHERE r.rolcanlogin AND "));
        assert!(drop.contains("DROP ROLE %I"));
        assert!(!drop.contains("rolcanlogin"));
    }

    #[test]
    fn the_inventory_includes_only_logins_of_the_site_that_can_sign_in() -> Result<()> {
        struct Postgres;
        impl Host for Postgres {
            fn run(&self, _: &str, _: &[&str], sql: &[u8], _: &[i32]) -> Result<String> {
                let sql = std::str::from_utf8(sql)?;
                assert!(sql.contains("r.rolcanlogin"));
                assert!(sql.contains("starts_with(r.rolname, 'shop_')"));
                assert!(sql.contains("'sokmo:owner-1:login:'"));
                Ok(r#"{"known":true,"live":true,"copies":[],"unmarked":[],"unfinished":[],
                    "others":[],"working":false,"logins":["shop_reports"]}"#
                    .into())
            }
        }
        let found = execute(&Postgres, br#"{"database":{"name":"shop","owner":"owner-1"}}"#)?;
        assert_eq!(
            serde_json::to_value(found)?["logins"],
            serde_json::json!(["shop_reports"])
        );
        Ok(())
    }
}
