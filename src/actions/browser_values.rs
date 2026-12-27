//! The values of a site's environment that a build on its server writes into the JavaScript: which ones it takes, why
//! it leaves one out, and which other keys they are made of.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Serialize;
use sokmo_engine::build::frontend::{MAX_VALUES, MAX_VALUES_SIZE, VALUE_PREFIX, is_value_name};
use sokmo_mcp::EnvType;

use super::{build_frontends, environments, server_builds};
use crate::models::Site;
use crate::support::dotenv::{self, Line};

/// Why a build does not take a value for the browser.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LeftOut {
    /// Marked Secret. Everybody who opens the site could read it.
    Secret,
    /// No build takes such a name.
    Name,
    /// More than one build takes.
    Size,
}

#[derive(Default)]
pub struct BrowserValues {
    pub given: BTreeMap<String, String>,
    pub left_out: BTreeMap<String, LeftOut>,
}

impl BrowserValues {
    pub fn of(site: &Site) -> Self {
        let lines = dotenv::read(&environments::whole(site));
        Self::from(&lines, &site.environment_config_keys)
    }

    /// `config` has the names that are no secret.
    pub(super) fn from(lines: &HashMap<String, Line>, config: &[String]) -> Self {
        let mut names: Vec<&String> = lines.keys().filter(|name| name.starts_with(VALUE_PREFIX)).collect();
        names.sort_unstable();
        let mut values = Self::default();
        let mut size = 0;
        for name in names {
            let value = lines[name].value.as_ref().map(|value| value.replace('\0', ""));
            let more = value.as_ref().map(|value| size + name.len() + value.len());
            let why = if is_secret(name, config) {
                LeftOut::Secret
            } else if !is_value_name(name) {
                LeftOut::Name
            } else if let Some((value, more)) = value.zip(more)
                && values.given.len() < MAX_VALUES
                && more <= MAX_VALUES_SIZE
            {
                size = more;
                values.given.insert(name.clone(), value);
                continue;
            } else {
                LeftOut::Size
            };
            values.left_out.insert(name.clone(), why);
        }
        values
    }

    /// Which of them are not in the build, for its log. Never a value.
    pub fn said(&self) -> Option<String> {
        let named = |why: LeftOut| {
            let names = self.left_out.iter().filter(|(_, left)| **left == why);
            let names: Vec<&String> = names.map(|(name, _)| name).collect();
            (!names.is_empty()).then(|| environments::diary_keys(&names))
        };
        let said: Vec<String> = [
            named(LeftOut::Secret).map(|names| {
                format!(
                    "Not in this build, because the Environment page has it as Secret: {names}. Save it as Config there \
                     if every visitor may read it."
                )
            }),
            named(LeftOut::Name).map(|names| {
                format!(
                    "Not in this build, because a name can have at most 100 letters, digits and underscores: {names}. \
                     Give it another name on the Environment page and in your code."
                )
            }),
            named(LeftOut::Size).map(|names| {
                format!(
                    "Not in this build, because one build takes at most {MAX_VALUES} values with {} KB: {names}. Remove \
                     or shorten some VITE_ values on the Environment page.",
                    MAX_VALUES_SIZE / 1024,
                )
            }),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!said.is_empty()).then(|| said.join("\n"))
    }
}

/// What the page says about the keys that the next build does not take. Nothing when the server builds no frontend.
pub fn left_out(site: &Site) -> BTreeMap<String, LeftOut> {
    if server_builds::builds_here(site) && build_frontends::has_one(site) {
        BrowserValues::of(site).left_out
    } else {
        BTreeMap::new()
    }
}

fn is_secret(name: &str, config: &[String]) -> bool {
    environments::metadata(name.to_owned(), config).kind == EnvType::Secret
}

/// Every value that a build can take, with the other keys that it is made of: `VITE_APP_NAME="${APP_NAME}"` changes
/// with `APP_NAME`.
pub fn made_of(site: &Site) -> BTreeMap<String, BTreeSet<String>> {
    let config = &site.environment_config_keys;
    dotenv::read(&environments::whole(site))
        .into_iter()
        .filter(|(name, line)| is_value_name(name) && !line.made_of.is_empty() && !is_secret(name, config))
        .map(|(name, line)| (name, line.made_of))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(environment: &str, config: &[&str]) -> BrowserValues {
        let config: Vec<String> = config.iter().map(|name| (*name).to_owned()).collect();
        BrowserValues::from(&dotenv::read(environment), &config)
    }

    #[test]
    fn a_secret_stays_out_and_the_log_says_only_its_name() {
        let values = values(
            "VITE_APP_NAME=Shop\nVITE_API_TOKEN=not-for-visitors\nDB_PASSWORD=hidden\nNODE_OPTIONS=--require=/tmp/x.js",
            &["VITE_APP_NAME"],
        );
        assert_eq!(
            values.given.iter().collect::<Vec<_>>(),
            [(&"VITE_APP_NAME".to_owned(), &"Shop".to_owned())]
        );
        assert_eq!(values.left_out, [("VITE_API_TOKEN".to_owned(), LeftOut::Secret)].into());
        let said = values.said().unwrap();
        assert!(said.contains("VITE_API_TOKEN") && !said.contains("not-for"), "{said}");
    }

    #[test]
    fn a_build_gets_no_more_values_than_the_server_takes() {
        let names: Vec<String> = (0..MAX_VALUES + 3).map(|at| format!("VITE_KEY_{at:03}")).collect();
        let lines: Vec<String> = names.iter().map(|name| format!("{name}=1")).collect();
        let many = BrowserValues::from(&dotenv::read(&lines.join("\n")), &names);
        assert_eq!((many.given.len(), many.left_out.len()), (MAX_VALUES, 3));
        assert!(sokmo_engine::build::frontend::are_values(&many.given));

        let big = format!("VITE_BIG={}\nVITE_SMALL=1", "x".repeat(MAX_VALUES_SIZE));
        let big = values(&big, &["VITE_BIG", "VITE_SMALL"]);
        assert_eq!(big.given.keys().collect::<Vec<_>>(), ["VITE_SMALL"]);
        assert!(
            big.said()
                .is_some_and(|text| text.contains("VITE_BIG") && !text.contains("xxx"))
        );
    }
}
