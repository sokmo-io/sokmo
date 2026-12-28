//! The lines of an environment: what a change writes, what stood there before, and how that goes back.

use serde::{Deserialize, Serialize};

use super::super::environments;
use super::settings::Setting;
use crate::models::{SiteRedisChange, environment_key};

/// The environment with these settings.
pub(super) fn written(environment: &str, settings: &[Setting]) -> String {
    let mut text = environment.to_owned();
    for Setting { key, new, .. } in settings {
        text = match new {
            Some(value) => environments::with_key(&text, key, value),
            None => environments::without_key(&text, key),
        };
    }
    text
}

/// The environment before a change, and the keys that the change is about. A line can use one above it, so the whole
/// text is kept, with the order of its lines.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Before {
    pub keys: Vec<String>,
    text: String,
}

impl Before {
    pub fn new(environment: &str, settings: &[Setting]) -> Self {
        Self {
            keys: settings.iter().map(|set| set.key.to_owned()).collect(),
            text: environment.to_owned(),
        }
    }

    /// As it was saved with a change. Without one there is nothing to put back.
    pub fn of(change: &SiteRedisChange) -> laravel::Result<Self> {
        let saved = change.before.as_deref().map(|text| serde_json::from_str(text));
        Ok(saved.transpose()?.unwrap_or_default())
    }

    /// The environment with the old lines of these keys, each where it stood. Another key that got a new value since,
    /// such as the `APP_KEY` of the server, keeps that.
    pub fn put_back(&self, environment: &str) -> String {
        if self.keys.is_empty() {
            return environment.to_owned();
        }
        let ours = |key: &str| self.keys.iter().any(|name| name == key);
        let of = |text: &'_ str, key: &str| -> Vec<String> {
            text.lines()
                .filter(|line| environment_key(line) == Some(key))
                .map(ToOwned::to_owned)
                .collect()
        };
        let mut lines: Vec<String> = Vec::new();
        let mut told: Vec<&str> = Vec::new();
        for line in self.text.lines() {
            let Some(key) = environment_key(line).filter(|key| !ours(key)) else {
                lines.push(line.to_owned());
                continue;
            };
            let now = of(environment, key);
            if now == of(&self.text, key) {
                lines.push(line.to_owned());
            } else if !told.contains(&key) {
                lines.extend(now);
            }
            told.push(key);
        }
        let new = environment
            .lines()
            .filter(|line| environment_key(line).is_some_and(|key| !ours(key) && !told.contains(&key)));
        lines.extend(new.map(ToOwned::to_owned));
        lines.into_iter().map(|line| line + "\n").collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINES: &str =
        "APP_ENV=production\nCACHE_STORE=file\nREDIS_HOST=127.0.0.1\n\n# The shop\nAPP_URL=https://example.com\n";

    fn set(key: &'static str, new: Option<&str>) -> Setting {
        Setting {
            key,
            now: None,
            hidden: false,
            new: new.map(str::to_owned),
            new_hidden: false,
            why: None,
        }
    }

    #[test]
    fn what_a_change_wrote_goes_back_line_by_line() {
        let settings = [
            set("REDIS_HOST", Some("/run/shop-redis/redis.sock")),
            set("REDIS_PORT", Some("0")),
            set("CACHE_STORE", Some("redis")),
        ];
        let after = written(LINES, &settings);
        assert!(after.contains("REDIS_HOST=/run/shop-redis/redis.sock\n"));
        assert!(after.contains("REDIS_PORT=0\n"));
        assert!(after.contains("CACHE_STORE=redis\n"));

        let before = Before::new(LINES, &settings);
        assert_eq!(before.keys, ["REDIS_HOST", "REDIS_PORT", "CACHE_STORE"]);
        assert_eq!(before.put_back(&after), LINES);
    }

    #[test]
    fn a_line_that_was_taken_out_comes_back_above_the_one_that_uses_it() {
        let text = "REDIS_URL=redis://127.0.0.1\nREPORTS_CACHE=\"${REDIS_URL}\"\n";
        let settings = [set("REDIS_URL", None)];
        let after = written(text, &settings);
        assert!(!after.contains("REDIS_URL=redis"));
        assert_eq!(Before::new(text, &settings).put_back(&after), text);
    }

    #[test]
    fn what_changed_beside_it_stays() {
        let text = "APP_KEY=old\nREDIS_PASSWORD=not-real\nLEFT=1\n";
        let before = Before::new(text, &[set("REDIS_PASSWORD", None)]);
        assert_eq!(
            before.put_back("APP_KEY=from-the-server\nMAIL=smtp\n"),
            "APP_KEY=from-the-server\nREDIS_PASSWORD=not-real\nMAIL=smtp\n"
        );
        assert_eq!(Before::default().put_back("A=1\n"), "A=1\n");
    }
}
