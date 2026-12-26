//! Keeps answers of this agent as files, one folder for each version. Today's panel reads all of them in
//! `crates/sokmo-engine/tests/agent_answers.rs`.

use std::path::Path;

use serde::Serialize;
use serde_json::Value;

/// Compares an answer that a test made with the kept one. Numbers and IDs are others each time and count only as such.
/// With `KEEP_AGENT_ANSWERS=1` it is written, while the changelog says that this version is not published.
/// `name` is the command with `-` between its words, and after a dot what is special about this answer.
pub fn keep(name: &str, answer: &impl Serialize) {
    let text = sokmo_engine::agent::answer(answer).unwrap() + "\n";
    // The newest version stands first.
    let changelog = include_str!("../../../CHANGELOG.md");
    let newest = changelog
        .lines()
        .filter_map(|line| line.strip_prefix("### "))
        .find(|title| title.starts_with(|first: char| first.is_ascii_digit()))
        .unwrap();
    let (version, state) = newest.split_once(" — ").unwrap();
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../sokmo-engine/tests/agent-answers");
    let file = folder.join(version).join(format!("{name}.json"));
    if std::env::var_os("KEEP_AGENT_ANSWERS").is_some() {
        assert_eq!(
            state, "not published",
            "{version} is published, and its answers stay as they are. Begin the next version in CHANGELOG.md."
        );
        std::fs::create_dir_all(folder.join(version)).unwrap();
        std::fs::write(&file, &text).unwrap();
    }
    let kept = std::fs::read_to_string(&file).unwrap_or_default();
    let read = |text: &str| serde_json::from_str::<Value>(text).unwrap_or_default();
    assert!(
        alike(&read(&kept), &read(&text)),
        "The answer {name} is not the kept one of {version} any more. docs/architecture.md says what may change. When \
         it is meant, run the tests of the agent with KEEP_AGENT_ANSWERS=1.\nKept: {kept}\nNow: {text}"
    );
}

fn alike(kept: &Value, now: &Value) -> bool {
    let number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let id = |text: &str| text.len() >= 32 && text.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    match (kept, now) {
        (Value::Number(_), Value::Number(_)) => true,
        (Value::String(kept), Value::String(now)) => kept == now || (id(kept) && id(now)),
        (Value::Array(kept), Value::Array(now)) => {
            kept.len() == now.len() && kept.iter().zip(now).all(|(kept, now)| alike(kept, now))
        }
        (Value::Object(kept), Value::Object(now)) => {
            kept.len() == now.len()
                && kept.iter().zip(now).all(|((name, kept), (new, now))| {
                    (name == new || (number(name) && number(new))) && alike(kept, now)
                })
        }
        _ => kept == now,
    }
}
