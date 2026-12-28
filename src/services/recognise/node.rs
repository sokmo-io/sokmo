//! Which Node.js builds a frontend. For a major version, a server takes the newest release of it.

use serde::Serialize;
use sokmo_engine::build::frontend::is_node_version;

use super::node_range::{Span, Version, spans};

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
pub const LONGEST: usize = 128;
/// What a range can name beside [`NODE_LINES`]. Even ones got long-term support, so they come first.
const OTHER_MAJORS: std::ops::RangeInclusive<u32> = 4..=60;

/// The Node.js for a build.
#[derive(Debug, PartialEq, Eq)]
pub struct Wanted {
    /// A major version, of which the server takes the newest release, or an exact one.
    pub version: String,
    /// The oldest release of that major version that will do.
    pub least: Option<String>,
}

impl Wanted {
    fn only(version: impl Into<String>) -> Self {
        Self {
            version: version.into(),
            least: None,
        }
    }

    /// For an app that asks for none, or for something that no version is.
    pub fn newest() -> Self {
        Self::only(NODE)
    }
}

/// The version for what a repository asks for: a number, an exact version, a range such as `>=22`, or a name. An
/// exact version stays. For a range it is the newest long-term version, when its newest release is surely in it. Or
/// else it is one release that surely is. `None` when no version is what this asks for. The text comes from strangers.
pub fn node_for(asked: &str) -> Option<Wanted> {
    let text = asked.trim().to_ascii_lowercase();
    if text.is_empty() || text.len() > LONGEST {
        return None;
    }
    let exact = text.trim_start_matches(['v', '=']);
    if is_node_version(exact) {
        return Some(Wanted::only(exact));
    }
    if matches!(
        text.as_str(),
        "node" | "latest" | "current" | "stable" | "lts" | "lts/*"
    ) {
        return Some(Wanted::newest());
    }
    if let Some(name) = text.strip_prefix("lts/") {
        let (_, version) = NAMES.iter().find(|(known, _)| *known == name)?;
        return Some(Wanted::only(*version));
    }
    let spans = spans(&text)?;
    let written = |[major, minor, patch]: Version| format!("{major}.{minor}.{patch}");
    let lines = NODE_LINES.iter().map(|line| line.major);
    let older = OTHER_MAJORS.rev().filter(|major| *major < NODE_LINES[0].major);
    let (even, odd): (Vec<_>, Vec<_>) = older.partition(|major| major.is_multiple_of(2));
    for major in lines.chain(even).chain(odd).chain(OTHER_MAJORS) {
        // Nobody here knows its newest release, so all of them up to the next major version have to fit.
        let next = [major + 1, 0, 0];
        let whole = spans.iter().filter(|span| span.low < next && next <= span.high);
        if let Some(low) = whole.map(|span| span.low).min() {
            return Some(Wanted {
                version: major.to_string(),
                least: (low > [major, 0, 0]).then(|| written(low)),
            });
        }
    }
    let one = spans.into_iter().filter_map(Span::oldest).max()?;
    Some(Wanted::only(written(one))).filter(|wanted| is_node_version(&wanted.version))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_people_write_becomes_one_version() {
        for (asked, version, least) in [
            ("24", "24", ""),
            ("v22", "22", ""),
            ("20", "20", ""),
            ("24.11.1", "24.11.1", ""),
            ("v22.3.0", "22.3.0", ""),
            ("=22.3.0", "22.3.0", ""),
            ("= v22.3.0", "22.3.0", ""),
            ("24.x", "24", ""),
            ("24.*", "24", ""),
            ("^24.1", "24", "24.1.0"),
            ("~22", "22", ""),
            (">=22", "26", ""),
            (">= 22.12.0", "26", ""),
            (">=20 <25", "24", ""),
            (">=18.0.0 <21", "20", ""),
            ("<22", "20", ""),
            ("^20.19.0 || >=22.12.0", "26", ""),
            ("^20.19.0 || ^22.12.0", "22", "22.12.0"),
            ("20 || 22", "22", ""),
            ("22 - 24", "24", ""),
            (">=27", "27", ""),
            (">26", "27", ""),
            ("*", "26", ""),
            ("lts/*", "26", ""),
            ("lts/krypton", "24", ""),
            ("lts/Jod", "22", ""),
            ("node", "26", ""),
            ("latest", "26", ""),
        ] {
            let wanted = node_for(asked).unwrap();
            let least = Some(least).filter(|least| !least.is_empty());
            assert_eq!(
                (wanted.version.as_str(), wanted.least.as_deref()),
                (version, least),
                "{asked}"
            );
        }
    }

    /// The newest release of a major version can be outside of these.
    #[test]
    fn a_narrow_range_gives_a_release_that_is_surely_in_it() {
        for (asked, version, least) in [
            ("24.11", "24.11.0", None),
            ("24.11.x", "24.11.0", None),
            ("~24.11", "24.11.0", None),
            ("~24.11.2", "24.11.2", None),
            (">=22.0.0 <22.1.0", "22.0.0", None),
            (">=24.3 <=24.8", "24.3.0", None),
            ("24.1.0 - 24.8.1", "24.1.0", None),
            (">24.11.3 <24.13", "24.12.0", None),
            ("~24.11 || ~22.3", "24.11.0", None),
            // The range names its last release itself.
            (">24.11.0 <=24.11.1", "24.11.1", None),
            (">24.11.0 <=24.11.1 <24.11.2", "24.11.1", None),
            (">24.11.0 <24.11.2 <=24.11.1", "24.11.1", None),
            (">24.11.0 <=24.11.4 <=24.11.1", "24.11.1", None),
            (">=999", "999.0.0", None),
            // The older major version is in it as a whole.
            ("<=24.8", "22", None),
            (">=22.12 <24.5", "22", Some("22.12.0")),
            ("<24.0.0-rc.1", "22", None),
            // 24.99 can be a release that is not there yet, and the server says it then.
            (">=24.99 <25", "24", Some("24.99.0")),
        ] {
            let wanted = node_for(asked).unwrap();
            assert_eq!(
                (wanted.version.as_str(), wanted.least.as_deref()),
                (version, least),
                "{asked}"
            );
        }
        assert_eq!(node_for("<=24"), Some(Wanted::only("24")));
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
            "lts/argon",
            "lts/../22",
            "٢٤",
            "^",
            "!=22",
            ">=24 <22",
            ">24.11.3 <24.12",
            // Nothing in it is named: 24.11.4 is outside.
            ">24.11.0 <=24.11.4 <24.11.3",
            "24.0.0-rc.1",
            ">999",
            "<4",
            "24.1.2.3",
            "22 -",
        ] {
            assert_eq!(node_for(asked), None, "{asked:?}");
        }
        assert_eq!(node_for(&"24 || ".repeat(20_000)), None);
    }
}
