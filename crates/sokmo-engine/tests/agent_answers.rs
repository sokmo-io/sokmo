//! What the panel does with the answers of other agents. It understands every kept answer of the older ones, in
//! `agent-answers`. Of a newer one the rest stays readable, and nothing that is unknown looks like something else.

#![allow(clippy::unwrap_used, clippy::panic, clippy::print_stdout)]

use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sokmo_engine::build::LogPart;
use sokmo_engine::certificate::NoCertificate;
use sokmo_engine::database::{DatabaseKind, DatabaseProgram};
use sokmo_engine::database_programs::{self, DatabaseAnswers, DatabaseStart};
use sokmo_engine::failures;
use sokmo_engine::job::{JobAnswer, JobState, JobStatus};
use sokmo_engine::known::{self, Known, Unread};
use sokmo_engine::look::{LoginLook, SiteLook};
use sokmo_engine::php::PhpStatus;
use sokmo_engine::php::usage::SiteUsage;
use sokmo_engine::protection::{Check, Hour, Seen, Sums};
use sokmo_engine::redis::RedisStatus;
use sokmo_engine::security::{SecurityFacts, Through};
use sokmo_engine::trial::Trial;
use sokmo_engine::updates::{SourceProblem, UpdatesState, UpdatesStatus, WaitingKind};

/// What this version does not understand of an answer. An error when it cannot read it, or takes it for something
/// else, and `None` for a command that it does not know and so never asks.
type Unknown = Result<Option<Vec<String>>, Wrong>;

#[derive(Debug, PartialEq)]
enum Wrong {
    Unread(Unread),
    /// The job is over, and this version calls it a failure whatever it was.
    UnknownEnd,
}

impl From<Unread> for Wrong {
    fn from(unread: Unread) -> Self {
        Self::Unread(unread)
    }
}

fn unknown_in(command: &str, text: &str) -> Unknown {
    fn of<T: DeserializeOwned + Serialize>(text: &str) -> Result<Vec<String>, Unread> {
        Ok(missing(text, &known::read::<T>(text)?))
    }
    fn missing(text: &str, read: &impl Serialize) -> Vec<String> {
        let mut lost = Vec::new();
        compare(
            "",
            &serde_json::from_str(text).unwrap(),
            &serde_json::to_value(read).unwrap(),
            &mut lost,
        );
        lost
    }
    Ok(Some(match command {
        "updates-status" => of::<UpdatesStatus>(text)?,
        "database-answers" => of::<DatabaseAnswers>(text)?,
        "database-exists" => of::<bool>(text)?,
        "database-start" => of::<DatabaseStart>(text)?,
        "db-failures" => of::<failures::Answer>(text)?,
        "php-status" => of::<PhpStatus>(text)?,
        "php-usage" => of::<Vec<SiteUsage>>(text)?,
        "site-removal" => of::<sokmo_engine::agent::SiteRemoval>(text)?,
        "site-look" => of::<SiteLook>(text)?,
        "site-try" => of::<Trial>(text)?,
        "protection-sums" => of::<Sums>(text)?,
        "protection-seen" => of::<Seen>(text)?,
        "security-look" => of::<SecurityFacts>(text)?,
        "build-log" => of::<LogPart>(text)?,
        "redis-status" => of::<RedisStatus>(text)?,
        "certificates-why" => of::<Vec<NoCertificate>>(text)?,
        "job-start" | "job-status" | "job-stop" | "build-start" | "build-status" | "build-stop" => {
            let answer = JobAnswer::parse(text)?;
            let over = |job: &JobStatus| job.state == JobState::Unknown && job.finished_at.is_some();
            if matches!(&answer, JobAnswer::Job(job) if over(job)) {
                return Err(Wrong::UnknownEnd);
            }
            missing(text, &answer)
        }
        // The panel reads this one twice: for the programs, and for what is only partly installed.
        "database-status" => {
            let programs: Known<DatabaseProgram> = known::read(text)?;
            let unfinished = usize::from(database_programs::parse_unfinished(text).is_some());
            if programs.skipped() == unfinished {
                Vec::new()
            } else {
                vec![format!("{} entries", programs.skipped() - unfinished)]
            }
        }
        _ => return Ok(None),
    }))
}

/// Adds the places where something of `said` is gone or another word after reading.
fn compare(place: &str, said: &Value, read: &Value, lost: &mut Vec<String>) {
    match (said, read) {
        (Value::Object(said), Value::Object(read)) => {
            for (key, said) in said {
                let place = format!("{place}/{key}");
                match read.get(key) {
                    Some(read) => compare(&place, said, read, lost),
                    // Nothing is said about it then.
                    None if said.is_null() => {}
                    None => lost.push(place),
                }
            }
        }
        (Value::Array(said), Value::Array(read)) if said.len() == read.len() => {
            for (n, (said, read)) in said.iter().zip(read).enumerate() {
                compare(&format!("{place}/{n}"), said, read, lost);
            }
        }
        _ if said == read => {}
        _ => lost.push(place.to_owned()),
    }
}

/// Every kept answer in a folder: its name, and what this version does not understand of it.
fn read_all(folder: &Path) -> Vec<(String, Unknown)> {
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .unwrap_or_else(|error| panic!("{}: {error}", folder.display()))
        .map(|file| file.unwrap().path())
        .filter(|file| file.extension().is_some_and(|end| end == "json"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "{} has no answers", folder.display());
    let one = |file: std::path::PathBuf| {
        let name = file.file_stem().unwrap().to_str().unwrap().to_owned();
        let command = name.split('.').next().unwrap();
        let read = unknown_in(command, &std::fs::read_to_string(&file).unwrap());
        (name, read)
    };
    files.into_iter().map(one).collect()
}

#[test]
fn every_kept_answer_of_an_agent_is_understood_whole() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/agent-answers");
    let mut versions = 0;
    for version in std::fs::read_dir(folder).unwrap() {
        let version = version.unwrap().path();
        if version.is_dir() {
            versions += 1;
            for (name, read) in read_all(&version) {
                assert_eq!(read, Ok(Some(Vec::new())), "{}: {name}", version.display());
            }
        }
    }
    assert!(versions >= 2, "{versions}");
}

/// `scripts/check-panel-reads-agent.sh` runs this with the code of an older panel. There something may be unknown,
/// but the answer must be readable, and an end of a job one that it knows.
#[test]
fn the_answers_of_a_newer_agent_can_be_read() {
    let Some(folder) = std::env::var_os("AGENT_ANSWERS") else {
        return;
    };
    let mut wrong = Vec::new();
    for (name, read) in read_all(folder.as_ref()) {
        match read {
            Ok(Some(lost)) if lost.is_empty() => println!("{name}: understood whole"),
            Ok(Some(lost)) => println!("{name}: readable, without {}", lost.join(", ")),
            Ok(None) => println!("{name}: this panel does not know the command, so it never asks"),
            Err(why) => {
                println!("{name}: NOT UNDERSTOOD ({why:?})");
                wrong.push(name);
            }
        }
    }
    assert!(wrong.is_empty(), "not understood: {wrong:?}");
}

/// A panel reads it, and calls work that is done a failure. Only a new command or a word in the request may bring one.
#[test]
fn a_new_end_of_a_job_does_not_pass_as_readable() {
    let kept = include_str!("agent-answers/0.17.0/job-status.failed.json");
    let mut answer: Value = serde_json::from_str(kept).unwrap();
    answer["weather"] = "fine".into();
    for command in ["job-status", "job-stop", "build-status"] {
        assert_eq!(
            unknown_in(command, &answer.to_string()),
            Ok(Some(vec!["/weather".into()]))
        );
    }
    answer["state"] = "merged".into();
    for command in ["job-status", "job-stop", "build-status"] {
        assert_eq!(unknown_in(command, &answer.to_string()), Err(Wrong::UnknownEnd));
    }
    // It goes on, and the panel waits for its end.
    answer["finished_at"] = Value::Null;
    assert!(unknown_in("job-status", &answer.to_string()).is_ok());
}

fn read<T: DeserializeOwned>(answer: &Value) -> T {
    serde_json::from_value(answer.clone()).unwrap_or_else(|error| panic!("{error}: {answer}"))
}

#[test]
fn a_look_at_a_site_loses_only_the_part_with_the_new_word() {
    let look: SiteLook = read(&json!({
        "web_server": { "state": "sleeping", "since": 1 }, "app": { "state": "running", "since": 2 }, "answer": 200,
        "postgres": null, "database": { "kind": "sqlite", "version": "3", "runs": true, "connections": null },
        "login": "expired_password", "log_read": true, "error": null, "weather": "fine"
    }));
    assert_eq!((look.web_server, look.database), (None, None));
    assert!(look.app.is_some());
    assert_eq!((look.answer, look.login), (Some(200), Some(LoginLook::Unknown)));
}

#[test]
fn a_new_word_about_updates_is_never_up_to_date_and_promises_nothing() {
    let answer = |problem: Value, waiting: Value| -> UpdatesStatus {
        read(&json!({
            "now": 9, "waiting": waiting, "old_files": [],
            "sources": [
                { "kind": "weather", "name": "example.com", "read_at": 9, "problem": problem },
                { "kind": "ubuntu", "name": "security.ubuntu.com", "read_at": 9, "problem": null }
            ]
        }))
    };
    assert_eq!(answer(Value::Null, json!([])).state(0), UpdatesState::UpToDate);
    let moved = answer(json!("moved"), json!([]));
    assert_eq!(moved.sources[0].problem, Some(SourceProblem::Unreadable));
    assert_eq!(moved.state(0), UpdatesState::Unknown);
    let waits = answer(Value::Null, json!([{ "kind": "weather", "packages": 2 }]));
    let update = &waits.waiting.as_ref().unwrap()[0];
    assert_eq!((update.kind, update.installer()), (WaitingKind::Unknown, None));
    assert_ne!(waits.state(0), UpdatesState::UpToDate);
}

#[test]
fn a_silent_database_counts_also_when_its_state_is_new() {
    let answers: DatabaseAnswers = read(&json!({
        "uptime": 9, "programs": [{ "kind": "mysql", "answers": false, "state": "sleeping", "since": 3 }]
    }));
    let program = answers.programs[0];
    assert_eq!((program.kind, program.answers), (DatabaseKind::Mysql, false));
    assert_eq!((program.state, program.since), (None, Some(3)));
}

#[test]
fn a_new_check_does_not_hide_the_numbers_of_the_others() {
    let sums: Sums = read(&json!({ "read_at": 9, "sites": [{ "site": 1, "hours": { "3600": {
        "through": 5, "refused": { "site": 3, "robots": 7 }, "visitors": { "robots": 2, "site": 1 }
    } } }] }));
    let hour = &sums.sites[0].hours[&3600];
    assert_eq!(hour.through, Some(5));
    assert_eq!(hour.refused, [(Check::Site, 3)].into());
    assert_eq!(hour.visitors, [(Check::Site, 1)].into());
    // The page says so instead of "nobody", also after the panel kept the hour.
    assert!(hour.unknown);
    let kept: Hour = read(&json!(hour));
    assert_eq!(&kept, hour);
    let known: Hour = read(&json!({ "refused": { "site": 3 } }));
    assert!(!known.unknown);

    let row = |check: &str| json!({ "at": 1, "check": check, "path": "/", "address": "203.0.113.7/32", "count": 1, "most": 1 });
    let file =
        |why: &str| json!({ "at": 1, "why": why, "says": "php", "size": 1, "path": "/", "address": "203.0.113.7/32" });
    let seen: Seen = read(&json!({
        "read_at": 9, "cut": false, "rows": [row("robots"), row("site")], "files": [file("too_new"), file("script")]
    }));
    assert_eq!((seen.rows.len(), seen.files.len()), (1, 1));
}

#[test]
fn a_new_way_to_full_rights_still_names_the_user() {
    let facts: SecurityFacts = read(&json!({ "now": 9, "automatic_updates": true, "full_rights": [
        { "user": "root", "through": ["user_id"] },
        { "user": "alex", "through": [{ "badge": "gold" }, "luck", { "group": "sudo" }] }
    ] }));
    assert_eq!(facts.automatic_updates, Some(true));
    let users = facts.full_rights.unwrap();
    assert_eq!(users[1].user, "alex");
    assert_eq!(users[1].through.len(), 3);
    assert_eq!(users[1].through[2], Through::Group("sudo".into()));
}

#[test]
fn a_pending_restore_explains_the_refusal_and_a_future_reason_stays_readable() {
    let mut answer: Value = serde_json::from_str(include_str!("agent-answers/0.21.0/job-status.failed.json")).unwrap();
    for (word, program) in [
        ("restore_cleanup", DatabaseKind::Postgresql),
        ("restore_cleanup", DatabaseKind::Mysql),
        ("restore_cleanup", DatabaseKind::Mariadb),
        ("switch_pending", DatabaseKind::Postgresql),
        ("future_problem", DatabaseKind::Postgresql),
    ] {
        answer["problem"] = word.into();
        answer["database"] = program.key().into();
        let JobAnswer::Job(status) = JobAnswer::parse(&answer.to_string()).unwrap() else {
            panic!("missing job");
        };
        assert_eq!(status.state, JobState::Failed);
        let problem = status.problem.unwrap();
        if word == "future_problem" {
            assert_eq!(problem, sokmo_engine::job::JobProblem::Unknown);
        } else {
            let message = problem.message_for(status.database);
            assert!(
                message.contains(program.name()) && message.contains("try again"),
                "{message}"
            );
        }
    }
}

#[test]
fn an_omission_from_a_published_database_answer_has_no_new_meaning() {
    let mut old: Value = serde_json::from_str(include_str!("agent-answers/0.21.0/database-answers.json")).unwrap();
    old["programs"].as_array_mut().unwrap().pop();
    let old_read = serde_json::to_value(read::<DatabaseAnswers>(&old)).unwrap();
    assert!(old_read["unchecked"].is_null());
    old["unchecked"] = json!([]);
    let new_read = serde_json::to_value(read::<DatabaseAnswers>(&old)).unwrap();
    assert_eq!(new_read["unchecked"], json!([]));
    assert_eq!(old_read["programs"], new_read["programs"]);
}

#[test]
fn a_database_check_only_carries_known_reasons() {
    let answer = json!({"uptime":400,"programs":[],"unchecked":[
        {"kind":"mysql","reason":"missing"},
        {"kind":"postgresql","reason":"private details"}
    ]});
    let wire = serde_json::to_value(read::<DatabaseAnswers>(&answer)).unwrap();
    assert_eq!(wire["programs"], json!([]));
    assert_eq!(wire["unchecked"][0], answer["unchecked"][0]);
    assert!(!wire.to_string().contains("private details"));
}
