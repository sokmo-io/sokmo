//! A copy of a backup that stays beside the live database, ready to be switched to.
//!
//! Neither program can rename a database, so the copy has its name from the start. What it is stands on the
//! account that loads it, which has the ID of the job as its name and a right on nothing else:
//!
//! - `sokmo-plan:<owner>:<copy>`: a database with that name can be anybody's. Without one, the account goes.
//!   With one both stay, and the account is how somebody hears of it.
//! - `sokmo-restore:<owner>:<copy>`: the copy is this job's and not complete. The next clean-up removes both.
//! - `sokmo:<owner>:<copy>`: complete. Only this job's own failure still removes it.
//!
//! The account stays for as long as the copy, locked: every view, trigger, routine and event in the copy
//! works with its rights.

use anyhow::{Context, Result};
use sokmo_engine::database::{DatabaseKind, valid_owner};
use sokmo_engine::job::JobProblem;
use sokmo_engine::mysql::account_mark;
use sokmo_engine::restore::is_copy_name;

use super::super::script::Found;
use super::{Mysql, account, close, read_problem};
use crate::database::ask;
use crate::host::Host;

pub const PLANNED: &str = "sokmo-plan:";
const UNFINISHED: &str = "sokmo-restore:";
const FINISHED: &str = "sokmo:";
/// Keeps which events were on, because the copy itself has all of them off: those that it has, and apart from
/// them those that are missing in it. No site has a dash in the name of its database.
const RECORDS: &str = "sokmo-copies";
/// A dump puts rows into one statement up to about this size, and a larger row stands alone.
const GROUP: u64 = 1 << 20;

/// What the mark of an account says about a copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark<'a> {
    Planned(&'a str),
    Unfinished(&'a str),
    Finished(&'a str),
}

impl<'a> Mark<'a> {
    pub fn read(mark: &'a str) -> Option<Self> {
        let (kind, rest) = mark.split_once(':')?;
        let (owner, copy) = rest.split_once(':')?;
        let (database, _) = copy.rsplit_once("_restored_")?;
        if !valid_owner(owner) || !is_copy_name(copy, database) {
            return None;
        }
        match kind {
            "sokmo-plan" => Some(Self::Planned(copy)),
            "sokmo-restore" => Some(Self::Unfinished(copy)),
            "sokmo" => Some(Self::Finished(copy)),
            _ => None,
        }
    }
}

/// The letters of HEX() in both programs.
pub fn hex(text: &[u8]) -> String {
    text.iter().map(|byte| format!("{byte:02X}")).collect()
}

fn is_word(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_'))
}

/// Why the client stopped, from the number of its first error.
pub fn refusal(errors: &str) -> JobProblem {
    let code = errors
        .lines()
        .find_map(|line| line.strip_prefix("ERROR ")?.split(' ').next());
    match code {
        // A server that gets too much can also hang up at once.
        Some("1153" | "2006" | "2013") => JobProblem::RowTooLarge,
        // The account has a right only on the copy.
        Some("1142" | "1370") => JobProblem::UsesOtherDatabase,
        _ => JobProblem::RestoreFailed,
    }
}

/// The panel reads any other reason of a test as one that says nothing about the backup.
pub fn why_of_a_test(problem: JobProblem) -> JobProblem {
    match problem {
        JobProblem::RowTooLarge | JobProblem::UsesOtherDatabase => JobProblem::RestoreFailed,
        other => other,
    }
}

impl<H: Host> Mysql<'_, H> {
    fn mark(&self, kind: &str, copy: &str) -> String {
        format!("{kind}{}:{copy}", self.database.owner)
    }

    /// Whether this name is taken, or the site has a complete copy already. An account whose copy somebody
    /// removed by hand is none.
    pub(super) fn has_copy(&self, name: &str) -> Result<bool> {
        let (table, mark) = account_mark(self.database.kind);
        let there = ask(
            self.host,
            &format!(
                "SELECT 'copy', schema_name FROM information_schema.schemata
    WHERE schema_name LIKE '{}\\_restored\\_%';
SELECT 'mark', {mark} FROM {table} WHERE host = 'localhost' AND {mark} LIKE '{}%';
",
                self.database.name.replace('_', "\\_"),
                self.mark(FINISHED, "")
            ),
        )
        .context(JobProblem::DatabaseUnavailable)?;
        let of = |kind: &str| -> Vec<&str> {
            let lines = there.lines().filter_map(|line| line.split_once('\t'));
            lines.filter(|(is, _)| *is == kind).map(|(_, what)| what).collect()
        };
        let copies = of("copy");
        let complete = |mark: &str| matches!(Mark::read(mark), Some(Mark::Finished(copy)) if copies.contains(&copy));
        Ok(copies.contains(&name) || of("mark").into_iter().any(complete))
    }

    /// What a text in the live database is when nothing says so, such as a parameter of a routine or a column of
    /// a new table. A backup does not have it. This same server knows both words.
    fn defaults(&self) -> Result<String> {
        let sql = format!(
            "SELECT default_character_set_name, default_collation_name FROM information_schema.schemata
    WHERE schema_name = '{}';\n",
            self.database.name
        );
        let said = ask(self.host, &sql).unwrap_or_default();
        said.trim()
            .split_once('\t')
            .filter(|(set, collation)| is_word(set) && is_word(collation))
            .map(|(set, collation)| format!("CHARACTER SET {set} COLLATE {collation}"))
            .with_context(|| read_problem(self.host, self.database))
    }

    /// The account, the empty copy, and then the mark that says so. The other way round, a clean-up could
    /// remove a database that somebody else made in between.
    pub(super) fn make_kept(&self, name: &str) -> Result<()> {
        let create = format!(
            "CREATE DATABASE `{name}` {};
ALTER USER '{}'@'localhost' {};
",
            self.defaults()?,
            account(self.id),
            self.identity(&self.mark(UNFINISHED, name))
        );
        self.make(name, &self.mark(PLANNED, name), ", EVENT", &create)
    }

    /// Why a backup did not load, with what stood in it.
    pub(super) fn why(&self, problem: JobProblem, found: &Found) -> Result<JobProblem> {
        Ok(match problem {
            JobProblem::UsesOtherDatabase if found.sequence => JobProblem::UsesSequence,
            JobProblem::RowTooLarge => {
                let most: u64 = ask(self.host, "SELECT @@GLOBAL.max_allowed_packet;")
                    .and_then(|most| Ok(most.trim().parse()?))
                    .context(JobProblem::DatabaseUnavailable)?;
                // The server can also have stopped for another reason.
                if found.longest as u64 + GROUP >= most {
                    problem
                } else {
                    JobProblem::DatabaseUnavailable
                }
            }
            other => other,
        })
    }

    /// Closes the complete copy and marks it. The mark comes last, so until then the copy can be removed.
    pub(super) fn keep(&self, name: &str, events_on: &[String]) -> Result<Result<(), JobProblem>> {
        let unavailable = JobProblem::DatabaseUnavailable;
        let (account, program) = (account(self.id), self.database.kind);
        close(self.host, program, &[&account], |sql| ask(self.host, sql)).context(unavailable)?;
        let events = format!(
            "SELECT IF(status = 'DISABLED', 'off', 'on'), HEX(event_name) FROM information_schema.events
    WHERE event_schema = '{name}';\n"
        );
        let events = ask(self.host, &events).context(unavailable)?;
        let mut off = Vec::new();
        for line in events.lines() {
            match line.split_once('\t') {
                Some(("off", event)) => off.push(event),
                _ => return Ok(Err(JobProblem::EventsOn)),
            }
        }
        // An event for a moment that passed does not come back, and a name can come back with other letters.
        let (there, missing): (Vec<_>, Vec<_>) = events_on
            .iter()
            .partition(|event| off.contains(&hex(event.as_bytes()).as_str()));
        // As digits, a name cannot end the text that it stands in.
        let list = |names: &[&String]| -> Result<String> {
            Ok(format!(
                "CONVERT(X'{}' USING utf8mb4)",
                hex(&serde_json::to_vec(names)?)
            ))
        };
        let (names, missing) = (list(&there)?, list(&missing)?);
        let mark = self.mark(FINISHED, name);
        let marked = if program == DatabaseKind::Mariadb {
            format!("IDENTIFIED VIA unix_socket AS '{mark}' ACCOUNT LOCK")
        } else {
            format!("ACCOUNT LOCK COMMENT '{mark}'")
        };
        let sql = format!(
            "CREATE DATABASE IF NOT EXISTS `{RECORDS}` CHARACTER SET utf8mb4;
CREATE TABLE IF NOT EXISTS `{RECORDS}`.events_on (job CHAR(32) PRIMARY KEY, names LONGTEXT NOT NULL,
    missing LONGTEXT NOT NULL) ENGINE = InnoDB;
REPLACE INTO `{RECORDS}`.events_on (job, names, missing) VALUES ('{account}', {names}, {missing});
ALTER USER '{account}'@'localhost' {marked};
"
        );
        ask(self.host, &sql).context(unavailable)?;
        Ok(Ok(()))
    }
}
