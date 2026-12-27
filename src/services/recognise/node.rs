//! Which Node.js builds a frontend. A server takes the newest release of a major version.

use serde::Serialize;
use sokmo_engine::build::frontend::{is_node_choice, is_node_version};

use super::constraint::allows;

/// A major version with long-term support.
#[derive(Serialize)]
pub struct NodeLine {
    pub version: &'static str,
    #[serde(skip)]
    major: u32,
    /// The day of its last fixes, as nodejs.org plans it.
    pub until: &'static str,
}

/// The ones that a person can choose, the newest first.
pub const NODE_LINES: [NodeLine; 3] = [
    NodeLine {
        version: "26",
        major: 26,
        until: "2029-04-30",
    },
    NodeLine {
        version: "24",
        major: 24,
        until: "2028-04-30",
    },
    NodeLine {
        version: "22",
        major: 22,
        until: "2027-04-30",
    },
];

/// For an app that asks for none.
pub const NODE: &str = NODE_LINES[0].version;

/// The names that Node.js gives to its long-term versions, as `lts/…` in `.nvmrc`.
const NAMES: [(&str, &str); 4] = [("krypton", "24"), ("jod", "22"), ("iron", "20"), ("hydrogen", "18")];

/// No range that people write is longer.
const LONGEST: usize = 64;
/// As many releases as a major version can have, and more.
const MOST_MINORS: u32 = 60;
const OTHER_MAJORS: std::ops::RangeInclusive<u32> = 12..=60;

/// The version for what a repository asks for: a number, an exact version, a range such as `>=22`, or a name. An
/// exact version stays. For a range it is the newest long-term version in it. The text comes from strangers, so
/// what nobody can read is the same as nothing.
pub fn node_for(asked: &str) -> String {
    let text = asked.trim().trim_start_matches(['v', '=']).to_ascii_lowercase();
    if text.len() > LONGEST {
        return NODE.to_owned();
    }
    if is_node_version(&text) {
        return text;
    }
    if let Some(name) = text.strip_prefix("lts/") {
        let known = NAMES.iter().find(|(known, _)| *known == name);
        return known.map_or(NODE, |(_, version)| version).to_owned();
    }
    let fits = |major: u32| {
        // A range can name one release, such as `~24.11`.
        let mut minors = (0..=MOST_MINORS).chain([u32::MAX]);
        minors.any(|minor| allows(&text, major, minor) == Some(true))
    };
    let lines = NODE_LINES.iter().map(|line| line.major);
    let major = lines.chain(OTHER_MAJORS.rev().filter(|major| *major < NODE_LINES[0].major));
    let major = major.chain(OTHER_MAJORS).find(|major| fits(*major));
    major
        .map(|major| major.to_string())
        .filter(|major| is_node_choice(major))
        .unwrap_or_else(|| NODE.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_people_write_becomes_one_version() {
        for (asked, version) in [
            ("24", "24"),
            ("v22", "22"),
            ("20", "20"),
            ("24.11.1", "24.11.1"),
            ("v22.3.0", "22.3.0"),
            ("=22.3.0", "22.3.0"),
            ("24.x", "24"),
            ("24.*", "24"),
            ("24.11", "24"),
            ("^24.1", "24"),
            ("~24.11", "24"),
            ("~22", "22"),
            (">=22", "26"),
            (">= 22.12.0", "26"),
            (">=20 <25", "24"),
            (">=18.0.0 <21", "20"),
            ("^20.19.0 || >=22.12.0", "26"),
            ("20 || 22", "22"),
            ("22 - 24", "24"),
            (">=27", "27"),
            ("*", "26"),
            ("lts/*", "26"),
            ("lts/krypton", "24"),
            ("lts/Jod", "22"),
            ("node", "26"),
            ("latest", "26"),
        ] {
            assert_eq!(node_for(asked), version, "{asked}");
        }
    }

    #[test]
    fn a_hostile_text_is_the_same_as_none() {
        for asked in [
            "",
            " ",
            "../../etc",
            "24/../../x",
            "24; rm -rf /",
            "$(id)",
            "24\n26",
            "99999999999999999999",
            "4294967296",
            "-1",
            "lts/",
            "lts/../22",
            "٢٤",
            "^",
            "||",
            ">=999",
        ] {
            assert_eq!(node_for(asked), NODE, "{asked:?}");
        }
        let long = "24 || ".repeat(20_000);
        assert_eq!(node_for(&long), NODE);
    }
}
