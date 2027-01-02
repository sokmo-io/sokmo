//! Which databases there are beside a site's own, and what a restore that was cut off left.
//!
//! Every finished copy in PostgreSQL has a comment with the site and the job that made it, written in the
//! same transaction as its name. What a restore that is not finished made has another comment
//! ([`unfinished_mark`]) from its first moment on. A name alone never proves anything: anybody can give it.
//! MySQL and MariaDB have no comment on a database. There the mark is on the account of the copy, and this
//! does not read it yet.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::agent::{DatabaseIdentity, HELPER};
use crate::job::job_id_time;
use crate::{RemoteCommand, ValidationError};

/// The first sokmo-agent with [`AskCopies`] and [`ClearJob`]. It deletes a database only with the list of its
/// copies ([`DropDatabase`], and `copies` in [`crate::agent::RemoteDatabase::Revoke`]), and it knows `job` in
/// [`crate::job::JobWork::RemoveCopy`]. An older one refuses each of them.
pub const COPIES_AGENT: (u64, u64, u64) = (0, 17, 0);

/// The first agent to include enabled personal roles in a PostgreSQL inventory.
pub const LOGIN_INVENTORY_AGENT: (u64, u64, u64) = (0, 21, 0);

/// The first agent that can check a name after the site and its login are gone.
pub const DATABASE_EXISTS_AGENT: (u64, u64, u64) = (0, 21, 0);

/// What `database exists` reads. The answer is a boolean.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseName {
    /// The program that held the database.
    pub kind: crate::database::DatabaseKind,
    /// The site's own name or that of a restore copy.
    pub name: String,
}

impl DatabaseName {
    /// A restore's name can be longer than a site's.
    pub fn valid(&self) -> bool {
        crate::database::is_identifier(&self.name)
            || ["_restored_", "_before_"].iter().any(|prefix| {
                self.name
                    .rsplit_once(prefix)
                    .is_some_and(|(database, _)| crate::restore::is_copy_name(&self.name, database))
            })
    }

    /// Ask about this name only, without opening the database.
    pub fn command(&self) -> Result<RemoteCommand, ValidationError> {
        request(
            "database exists",
            "Check whether the database exists",
            self,
            self.valid(),
            12,
        )
    }
}

/// How the agent refuses to delete a site's database when it has a copy that is not in the list. The names follow
/// after a colon.
pub const COPIES_NOT_CONFIRMED: &str = "Nobody confirmed these copies of the database";

/// The same for databases that belong to the role of the site and are no copies. The role cannot go before them.
pub const OTHERS_OF_ROLE: &str = "The database user of the site also owns these databases";

/// How the agent answers about a database without the mark of the site that the panel names. It says no more, so
/// that nobody learns of the site of another panel.
pub const NO_SUCH_DATABASE: &str = "This server has no such site database";

/// How the agent refuses to delete a database after the record of its site went. The name went with it, and the
/// agent must not say that the database is gone.
pub const RECORD_GONE: &str = "The record of this site is gone, so the agent cannot tell whether its database is \
                               still here. Repeat without --drop-database, then check the databases.";

/// The database and the login of a restore that is not complete.
pub fn temporary_name(job: &str) -> String {
    format!("sokmo_restore_{}", job.replace('-', ""))
}

/// The comment on the database and the login of [`temporary_name`] while this restore is not complete.
pub fn unfinished_mark(owner: &str, job: &str) -> String {
    format!("sokmo-restore:{owner}:{}", job.replace('-', ""))
}

/// The names that the agent refused to go on with, and whether they are copies. `None` for any other error.
pub fn refused_names(error: &str) -> Option<(bool, &str)> {
    [(true, COPIES_NOT_CONFIRMED), (false, OTHERS_OF_ROLE)]
        .into_iter()
        .find_map(|(copies, words)| Some((copies, error.split_once(words)?.1.strip_prefix(": ")?.trim())))
}

/// What `db copies` reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AskCopies {
    /// The site's database on this server.
    pub database: DatabaseIdentity,
    /// The job that [`DatabaseCopies::working`] and [`DatabaseCopies::promoted`] are about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
}

impl AskCopies {
    /// Checks everything that becomes part of a statement or a unit.
    pub fn valid(&self) -> bool {
        self.database.valid() && self.job.as_ref().is_none_or(|job| job_id_time(job).is_some())
    }

    /// Asks the agent. It only reads.
    pub fn command(&self) -> Result<RemoteCommand, ValidationError> {
        request("db copies", "Look for copies of the database", self, self.valid(), 30)
    }
}

/// The agent's answer to [`AskCopies`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatabaseCopies {
    /// Whether the database with the site's own name is there.
    pub live: bool,
    /// Personal PostgreSQL roles. Older agents give no list, even when there are logins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logins: Option<Vec<String>>,
    /// The copies that Sokmo made for this site. `None`: the program has no mark that proves it.
    pub copies: Option<Vec<DatabaseCopy>>,
    /// Databases with a name that a copy of this one has, without the mark of this site.
    #[serde(default)]
    pub unmarked: Vec<String>,
    /// The jobs of this site whose temporary database or login is still there, by [`unfinished_mark`]. One of
    /// them can still work.
    #[serde(default)]
    pub unfinished: Vec<String>,
    /// What else the database user of the site owns. Nothing proves that Sokmo made it, and the user cannot go
    /// before it.
    #[serde(default)]
    pub others: Vec<String>,
    /// Whether something still works on [`AskCopies::job`].
    #[serde(default)]
    pub working: bool,
    /// Proof that this job promoted a copy of this database. Older agents and failed reads give no answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promoted: Option<bool>,
}

/// One copy of a site's database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatabaseCopy {
    /// Its name now.
    pub name: String,
    /// The restore or the switch that gave it this name. A switch writes it together with the names, so it
    /// proves that this one happened.
    pub job: String,
    /// Its size on disk. `None` when PostgreSQL did not say it in time.
    pub bytes: Option<u64>,
}

impl DatabaseCopy {
    /// Whether a person agreed to delete this one, and not another copy that had its name.
    pub fn is_among(&self, agreed: &[AgreedCopy]) -> bool {
        agreed.iter().any(|copy| copy.name == self.name && copy.job == self.job)
    }
}

/// A copy that a person saw and agreed to delete. Another one can get its name later, so the job that made it is
/// a part of that.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgreedCopy {
    /// Its name.
    pub name: String,
    /// [`DatabaseCopy::job`].
    pub job: String,
}

impl DatabaseCopies {
    /// Reads the agent's output.
    pub fn parse(output: &str) -> Option<Self> {
        serde_json::from_str(output.trim()).ok()
    }

    /// Only a complete PostgreSQL inventory can confirm that a login is absent.
    pub fn logins_for(self, database: &str) -> Option<Vec<String>> {
        use crate::database::{MAX_LOGINS, is_login};

        let names = self.logins?;
        let valid = names.len() <= MAX_LOGINS
            && names
                .iter()
                .enumerate()
                .all(|(i, name)| is_login(database, name) && !names[..i].contains(name));
        (self.live && self.copies.is_some() && valid).then_some(names)
    }

    /// The copy with this name.
    pub fn find(&self, name: &str) -> Option<&DatabaseCopy> {
        self.copies.iter().flatten().find(|copy| copy.name == name)
    }
}

/// What `job clear` reads: remove the temporary database and login of this restore. Its finished copy and the
/// site's own database always stay, and nothing that still works is ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClearJob {
    /// The job.
    pub id: String,
    /// The database it worked for.
    pub database: DatabaseIdentity,
}

impl ClearJob {
    /// Checks everything that becomes part of a statement or a unit.
    pub fn valid(&self) -> bool {
        self.database.valid() && job_id_time(&self.id).is_some()
    }

    /// Asks the agent to do it. Safe to send again.
    pub fn command(&self) -> Result<RemoteCommand, ValidationError> {
        request("job clear", "Clean up after a job", self, self.valid(), 90)
    }
}

/// The agent's answer to [`ClearJob`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobCleared {
    /// What is there now.
    pub state: Cleared,
}

impl JobCleared {
    /// Reads the agent's output.
    pub fn parse(output: &str) -> Option<Self> {
        serde_json::from_str(output.trim()).ok()
    }
}

/// What is left of a job after [`ClearJob`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cleared {
    /// Nothing, now or already before.
    Gone,
    /// The job or its database program still works, or somebody is in the database, so that stays.
    Working,
    /// Something with the name of this job, and no proof that it is of this site. It was not touched.
    Unproven,
    /// A word from a newer agent.
    #[serde(other)]
    Unknown,
}

/// What `site remove <id> --drop-database` reads: the copies that a person saw and agreed to delete too. An empty
/// list says that there is no other copy. Without a list nothing is removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DropDatabase {
    /// Each with the job that made it.
    pub copies: Vec<AgreedCopy>,
}

/// What `site remove <id> --drop-database` and [`crate::agent::RemoteDatabase::Revoke`] answer after they deleted
/// databases of PostgreSQL. MySQL and MariaDB have only the one of the site, and answer nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemovedDatabases {
    /// The names of those that this command deleted. One that was gone before, or that is there with another
    /// owner, is not one of them.
    pub databases: Vec<String>,
}

impl RemovedDatabases {
    /// Finds the answer in the output, which can have other lines. `None`: there is none.
    pub fn parse(output: &[String]) -> Option<Self> {
        let from = output.iter().position(|line| line.starts_with('{'))?;
        let text = output[from..].join("\n");
        serde_json::Deserializer::from_str(&text).into_iter().next()?.ok()
    }
}

/// The most copies that go with a site at once. Nobody has so many.
pub const MOST_COPIES: usize = 1_000;

/// The longest request that names them all, in bytes.
pub const REMOVAL_LIMIT: usize = 256 * 1024;

/// How the agent refuses to delete a database when the request does not say which copies there are.
pub const COPIES_NOT_SAID: &str = "Say which copies of the database go with it, also when there is none";

/// Whether these can be copies of this database. Their names need not look like one, because anybody can rename
/// a database: the mark in PostgreSQL proves what it is.
pub fn valid_copies(copies: &[AgreedCopy], database: &str) -> bool {
    let valid = |AgreedCopy { name, job }: &AgreedCopy| {
        job_id_time(job).is_some()
            && name != database
            && (1..=63).contains(&name.len())
            && !name.chars().any(|c| c.is_control() || matches!(c, '\'' | '\\'))
    };
    copies.len() <= MOST_COPIES && copies.iter().all(valid)
}

fn request(
    command: &str,
    display: &str,
    request: &impl Serialize,
    valid: bool,
    seconds: u64,
) -> Result<RemoteCommand, ValidationError> {
    if !valid {
        return Err(ValidationError::Job);
    }
    Ok(RemoteCommand {
        key: command.replace(' ', "."),
        script: format!("{HELPER} {command}"),
        display: display.into(),
        stdin: Some(serde_json::to_vec(request).map_err(|_| ValidationError::Job)?),
        timeout: Duration::from_secs(seconds),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "019b4d3c-7a00-7c3e-9b1a-0123456789ab";

    fn shop() -> DatabaseIdentity {
        DatabaseIdentity {
            name: "shop".into(),
            owner: "owner-1".into(),
            kind: Default::default(),
        }
    }

    fn agreed(name: &str) -> AgreedCopy {
        AgreedCopy {
            name: name.into(),
            job: ID.into(),
        }
    }

    #[test]
    fn the_inventory_distinguishes_an_empty_login_list_from_an_older_answer() {
        for list in [None, Some("[]"), Some(r#"["shop_reports"]"#)] {
            let mut answer = serde_json::json!({"live": true, "copies": []});
            if let Some(names) = list {
                answer["logins"] = serde_json::from_str(names).unwrap();
            }
            let found = DatabaseCopies::parse(&answer.to_string()).unwrap();
            assert_eq!(
                serde_json::to_value(found.logins_for("shop")).unwrap(),
                answer["logins"]
            );
        }
    }

    #[test]
    fn an_inconsistent_inventory_cannot_prove_that_a_login_is_gone() {
        for answer in [
            r#"{"live":true,"copies":[]}"#,
            r#"{"live":false,"copies":[],"logins":[]}"#,
            r#"{"live":true,"logins":[]}"#,
            r#"{"live":true,"copies":[],"logins":["other_jo"]}"#,
            r#"{"live":true,"copies":[],"logins":["shop_jo","shop_jo"]}"#,
            r#"{"live":true,"copies":[],"logins":["shop_a","shop_b","shop_c","shop_d","shop_e","shop_f"]}"#,
        ] {
            assert!(DatabaseCopies::parse(answer).unwrap().logins_for("shop").is_none());
        }
    }

    /// Servers keep an agent for a long time, so these words never change.
    #[test]
    fn the_requests_and_answers_keep_their_words() {
        let ask = AskCopies {
            database: shop(),
            job: Some(ID.into()),
        };
        let command = ask.command().unwrap();
        assert_eq!(command.script, "sudo -n /usr/sbin/sokmo-agent db copies");
        let sent = String::from_utf8(command.stdin.unwrap()).unwrap();
        assert_eq!(
            sent,
            format!(r#"{{"database":{{"name":"shop","owner":"owner-1"}},"job":"{ID}"}}"#)
        );
        let clear = ClearJob {
            id: ID.into(),
            database: shop(),
        };
        let command = clear.command().unwrap();
        assert_eq!(command.script, "sudo -n /usr/sbin/sokmo-agent job clear");
        let sent = String::from_utf8(command.stdin.unwrap()).unwrap();
        assert_eq!(
            sent,
            format!(r#"{{"id":"{ID}","database":{{"name":"shop","owner":"owner-1"}}}}"#)
        );
        let drop = DropDatabase {
            copies: vec![agreed("shop_before_20261226_101500")],
        };
        assert_eq!(
            serde_json::to_string(&drop).unwrap(),
            format!(r#"{{"copies":[{{"name":"shop_before_20261226_101500","job":"{ID}"}}]}}"#)
        );
        assert_eq!(
            unfinished_mark("owner-1", ID),
            "sokmo-restore:owner-1:019b4d3c7a007c3e9b1a0123456789ab"
        );
        let removed = RemovedDatabases {
            databases: vec!["shop".into(), "shop_before_20261226_101500".into()],
        };
        let said = crate::agent::answer(&removed).unwrap();
        let lines = |text: &str| text.lines().map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(RemovedDatabases::parse(&lines(&said)), Some(removed.clone()));
        let noisy = lines(&format!("a word before\n{said}\na word after"));
        assert_eq!(RemovedDatabases::parse(&noisy), Some(removed));
        assert_eq!(RemovedDatabases::parse(&lines("a word")), None);

        let said = format!(
            r#"{{"live":true,"copies":[{{"name":"shop_before_20261226_101500","job":"{ID}","bytes":123}}],
               "unmarked":["shop_restored_20261226_101500"],"unfinished":["{ID}"],"others":["shop_archive"],
               "working":false,"later":1}}"#
        );
        let copies = DatabaseCopies::parse(&said).unwrap();
        assert!(copies.live && !copies.working);
        let copy = copies.find("shop_before_20261226_101500").unwrap();
        assert_eq!((copy.job.as_str(), copy.bytes), (ID, Some(123)));
        assert!(copy.is_among(&[agreed("shop_old"), agreed(&copy.name)]));
        let another = AgreedCopy {
            job: "019b4d3c-7a00-7c3e-9b1a-0123456789ac".into(),
            ..agreed(&copy.name)
        };
        assert!(!copy.is_among(&[agreed("shop_old"), another]));
        assert_eq!(copies.find("shop_restored_20261226_101500"), None);
        assert_eq!(copies.unfinished, [ID]);
        assert_eq!(copies.others, ["shop_archive"]);
        // MySQL and MariaDB.
        let unknown = DatabaseCopies::parse(r#"{"live":true,"copies":null}"#).unwrap();
        assert_eq!(unknown.copies, None);
        for (word, state) in [
            ("gone", Cleared::Gone),
            ("working", Cleared::Working),
            ("unproven", Cleared::Unproven),
            ("resting", Cleared::Unknown),
        ] {
            let said = format!(r#"{{"state":"{word}"}}"#);
            assert_eq!(JobCleared::parse(&said), Some(JobCleared { state }));
        }
    }

    #[test]
    fn the_names_that_stop_a_removal_can_be_read() {
        for (words, copies) in [(COPIES_NOT_CONFIRMED, true), (OTHERS_OF_ROLE, false)] {
            let error = format!("Remove site failed (1): Error: {words}: shop_a, shop_b\n");
            assert_eq!(refused_names(&error), Some((copies, "shop_a, shop_b")));
        }
        assert_eq!(
            refused_names("Remove site failed (1): Error: No local PostgreSQL"),
            None
        );
        assert_eq!(temporary_name(ID), "sokmo_restore_019b4d3c7a007c3e9b1a0123456789ab");
    }

    #[test]
    fn a_name_that_could_change_a_statement_is_never_sent() {
        for (name, owner, job) in [
            ("shop'", "owner-1", ID),
            ("shop", "owner'1", ID),
            ("shop", "owner-1", "019b4d3c'"),
            ("shop", "", ID),
        ] {
            let database = DatabaseIdentity {
                name: name.into(),
                owner: owner.into(),
                kind: Default::default(),
            };
            let ask = AskCopies {
                database: database.clone(),
                job: Some(job.into()),
            };
            let clear = ClearJob {
                id: job.into(),
                database,
            };
            assert!(
                ask.command().is_err() && clear.command().is_err(),
                "{name} {owner} {job}"
            );
        }
        assert!(valid_copies(&[], "shop"));
        assert!(!valid_copies(&[agreed("shop")], "shop"));
        for name in ["", "shop_before'", "shop\\", "shop\nbefore", &"a".repeat(64)] {
            assert!(!valid_copies(&[agreed(name)], "shop"), "{name}");
        }
        let job = AgreedCopy {
            job: "019b4d3c'".into(),
            ..agreed("shop_old")
        };
        assert!(!valid_copies(&[job], "shop"));
        // The mark in PostgreSQL proves a copy, and anybody can give one another name.
        assert!(valid_copies(&[agreed("shop_old"), agreed("Shop of 2025")], "shop"));
    }

    #[test]
    fn as_many_copies_as_the_limit_fit_into_a_request() {
        let mut copies: Vec<_> = (0..MOST_COPIES).map(|n| agreed(&format!("{n:\">63}"))).collect();
        assert!(valid_copies(&copies, "shop"));
        let request = crate::agent::RemoteDatabase::Revoke {
            site: shop(),
            drop_database: true,
            copies: Some(copies.clone()),
        };
        assert!(serde_json::to_vec(&request).unwrap().len() < REMOVAL_LIMIT);
        copies.push(agreed("one_more"));
        assert!(!valid_copies(&copies, "shop"));
    }
}
