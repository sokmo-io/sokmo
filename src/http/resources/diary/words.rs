//! How an entry reads: the words after the name of who did it. One module for each area.

mod backups;
mod databases;
mod deploys;
mod environment;
mod people;
mod phrases;
mod projects;
mod protection;
mod servers;
mod sites;
mod tools;

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::models::{ActorType, AuditLog, TeamRole, short_sha};

/// Each knows the actions of its own area. The table of phrases comes last, for what the others leave.
const AREAS: [fn(&Told) -> Option<String>; 11] = [
    deploys::words,
    servers::words,
    sites::words,
    protection::words,
    databases::words,
    environment::words,
    backups::words,
    projects::words,
    people::words,
    tools::words,
    phrases::words,
];

/// What the actor did, as the words after their name: "Sokmo rolled shop.example.com back..."
pub(super) fn describe(entry: &AuditLog, may_manage: bool) -> String {
    let told = Told::new(entry, may_manage);
    AREAS
        .iter()
        .find_map(|words| words(&told))
        .unwrap_or_else(|| format!("{} {} ({}).", told.action, told.target, told.result))
}

/// An entry, with short ways to what its sentence needs.
struct Told<'a> {
    entry: &'a AuditLog,
    action: &'a str,
    result: &'a str,
    target: &'a str,
    /// Said after what an agent did.
    over_mcp: &'static str,
    may_manage: bool,
}

impl<'a> Told<'a> {
    fn new(entry: &'a AuditLog, may_manage: bool) -> Self {
        Self {
            entry,
            action: &entry.action,
            result: &entry.result,
            target: entry.shown_target(),
            over_mcp: if entry.actor_type == ActorType::Agent {
                " over MCP"
            } else {
                ""
            },
            may_manage,
        }
    }

    fn get(&self, key: &str) -> Option<&'a Value> {
        self.entry.meta.as_ref()?.get(key)
    }

    fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    fn is<T>(&self, key: &str, value: T) -> bool
    where
        Value: PartialEq<T>,
    {
        self.get(key).is_some_and(|found| *found == value)
    }

    fn text(&self, key: &str) -> Option<&'a str> {
        self.get(key)?.as_str()
    }

    fn number(&self, key: &str) -> Option<u64> {
        self.get(key)?.as_u64()
    }

    fn list(&self, key: &str) -> Vec<&'a str> {
        let items = self.get(key).and_then(Value::as_array).into_iter().flatten();
        items.filter_map(Value::as_str).collect()
    }

    fn read<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        serde_json::from_value(self.get(key)?.clone()).ok()
    }

    fn role(&self, key: &str) -> Option<TeamRole> {
        self.read(key).filter(|role| *role != TeamRole::Unknown)
    }

    fn sha(&self) -> &'a str {
        self.text("sha").map_or("a release", short_sha)
    }
}
