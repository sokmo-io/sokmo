//! A whole `.env`, pasted in one go. The browser reads the text; the panel says what would change
//! and saves the chosen keys as one update. Neither answer holds a value.

use std::collections::HashSet;

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::Serialize;

use super::environments::{self, UpdateEnvironment};
use super::site_redis::{App, AppNeeds};
use super::{baseline, log_channels};
use crate::models::{Runtime, SetupStatus, Site, User};
use crate::support::dotenv;

#[laravel::input]
pub struct PastedKey {
    #[validate(required, max_length(128), regex(r"\A[A-Z_][A-Z0-9_]*\z").message("Use capital letters, digits and underscores, like ORDER_EXPORT_BUCKET."))]
    pub key: String,
    #[validate(required, max_length(4096), not_regex(r"[\x00\x0B\x0C\r\x{85}\x{2028}\x{2029}]").message("This value has a character that .env can’t hold."))]
    pub value: String,
    /// Whether the app fills in `${OTHER_KEY}`. Every other `$` is just a dollar sign.
    #[serde(default)]
    pub expand: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Difference {
    New,
    Changed,
    Same,
}

#[derive(Debug, Serialize)]
pub struct Comparison {
    pub key: String,
    pub state: Difference,
    /// Why the site is probably better off without this one. The person can still take it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hold: Option<&'static str>,
}

/// How Laravel PHP names its database. Any of them would lead the app away from the site's own.
const PHP_DATABASE: &[&str] = &[
    "DB_URL",
    "DB_CONNECTION",
    "DB_HOST",
    "DB_PORT",
    "DB_DATABASE",
    "DB_USERNAME",
    "DB_PASSWORD",
    "MYSQL_ATTR_SSL_CA",
];

/// Pasted values that one person compares with one site in an hour. The largest paste has 200, so this is
/// looking at it and saving it five times.
const VALUES_AN_HOUR: usize = 2_000;

/// Counts the values before anything is compared, because an answer says which ones are the current ones.
pub async fn admit(user: &User, site: &Site, pasted: &[PastedKey]) -> laravel::Result<()> {
    let mut keys = HashSet::new();
    if let Some(twice) = pasted.iter().find(|entry| !keys.insert(entry.key.as_str())) {
        invalid!(entries => format!("{} is in the list twice.", twice.key));
    }
    let count = format!("environment-values:{}:{}", user.id, site.id);
    let values = laravel::cache::increment_or_add(&count, i64::try_from(pasted.len())?, 1.hours()).await?;
    if values > i64::try_from(VALUES_AN_HOUR)? {
        return Err(laravel::abort(429));
    }
    Ok(())
}

pub fn compare(site: &Site, pasted: &[PastedKey]) -> Vec<Comparison> {
    // Setup adds these to a new site, so the paste is compared with what the site will have.
    let coming = if site.setup_status == SetupStatus::Ok {
        Vec::new()
    } else {
        baseline::values(site, None)
    };
    let backed_up = site.uses_program();
    let redis = App::of(site, AppNeeds::default());
    let pasted_value = |name: &str| {
        let entry = pasted.iter().find(|entry| entry.key == name)?;
        Some(entry.value.clone())
    };
    pasted
        .iter()
        .map(|entry| {
            let key = entry.key.as_str();
            let same = entry.matches(environments::contents(site), site.runtime).or_else(|| {
                let (_, value) = coming.iter().find(|(name, _)| *name == key)?;
                Some(*value == entry.value)
            });
            let own_database = site.database != "none"
                && (key == "DATABASE_URL" || (site.runtime == Runtime::Php && PHP_DATABASE.contains(&key)));
            // The first deploy makes this key on the server, where the panel may not have seen it.
            let own_key = key == "APP_KEY"
                && (site.current_release_id.is_some() || environments::knows_another_app_key(site, &entry.written()));
            let state = match same {
                Some(true) => Difference::Same,
                Some(false) => Difference::Changed,
                None if own_database || own_key => Difference::Changed,
                None => Difference::New,
            };
            let hold = match key {
                "SERVER_HOST" | "SERVER_PORT" => Some("Sokmo sets this itself and ignores the one in .env."),
                "LOG_CHANNEL" | "LOG_STACK" => log_channels::takes_away(site, key, pasted_value),
                // Also a key that is new: a password or an address alone would lead the app away from its Redis.
                _ if state != Difference::Same && redis.holds(key).is_some() => redis.holds(key),
                _ if state != Difference::Changed => None,
                _ if own_database && backed_up => {
                    Some("Sokmo sets this for the site’s own database, and backs up only that one.")
                }
                _ if own_database => Some("Sokmo sets this for the site’s own database."),
                "APP_KEY" => Some("With another key, the app can’t read what it encrypted before."),
                "APP_ENV" | "APP_DEBUG" | "APP_URL" => Some("The site’s own value fits a live site."),
                _ => None,
            };
            Comparison {
                key: entry.key.clone(),
                state,
                hold: hold.filter(|_| state != Difference::Same),
            }
        })
        .collect()
}

/// Saves the keys that differ, as one update with one restart. Returns how many there were.
pub async fn save(
    user: &User,
    site: &Site,
    pasted: &[PastedKey],
    restart: bool,
    replace_app_key: Option<Uuid>,
) -> laravel::Result<(Site, usize)> {
    admit(user, site, pasted).await?;
    let mut changes: Vec<UpdateEnvironment> = Vec::new();
    for (entry, comparison) in pasted.iter().zip(compare(site, pasted)) {
        // A key that setup only will add is saved too: the person chose it.
        let kept = comparison.state == Difference::Same && site.setup_status == SetupStatus::Ok;
        if !kept {
            changes.push(UpdateEnvironment {
                replace_app_key,
                ..entry.change(restart)
            });
        }
    }
    if changes.is_empty() {
        invalid!(entries => "Every key already has this value. There is nothing to save.");
    }
    let saved = Box::pin(environments::save(user, site, &changes)).await?;
    Ok((saved, changes.len()))
}

impl PastedKey {
    fn change(&self, restart: bool) -> UpdateEnvironment {
        UpdateEnvironment {
            key: self.key.clone(),
            value: Some(self.value.clone()),
            kind: None,
            remove: false,
            restart,
            replace_app_key: None,
            written: Some(self.written()),
        }
    }

    /// Whether the site's `.env` already gives the app this value.
    fn matches(&self, environment: &str, runtime: Runtime) -> Option<bool> {
        let raw = environments::raw_value(environment, &self.key, runtime)?;
        if runtime == Runtime::Php && environments::raw_values(environment, &self.key).any(dotenv::php_multiline) {
            return Some(false);
        }
        let go = || dotenv::for_go(&self.value, self.written());
        Some(self.is(raw) || (runtime == Runtime::Go && go().as_deref() == Some(raw)))
    }

    fn is(&self, raw: &str) -> bool {
        let raw = raw.trim();
        if let Some(literal) = dotenv::single_quoted(raw) {
            return !self.expand && literal == self.value;
        }
        let written = self.written();
        let double = raw.strip_prefix('"').and_then(|text| text.strip_suffix('"'));
        raw == written || (written == self.value && double == Some(&written))
    }

    fn written(&self) -> String {
        dotenv::written(&self.value, self.expand)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pasted(value: &str, expand: bool) -> PastedKey {
        PastedKey {
            key: "NAME".to_owned(),
            value: value.to_owned(),
            expand,
        }
    }

    #[test]
    fn a_pasted_value_stays_on_one_line_and_reads_back_whole() {
        for value in [
            "plain",
            "two words",
            "pa$$word",
            "${NOT_A_REFERENCE}",
            r#"it's "quoted" \ and \n"#,
            "a#b",
            "-----BEGIN KEY-----\nabc+/=\n-----END KEY-----",
        ] {
            let written = pasted(value, false).written();
            assert!(!written.contains('\n'), "{written}");
            assert_eq!(environments::unquote(&written), value);
        }
    }

    #[test]
    fn only_a_wanted_reference_keeps_its_dollar_sign() {
        assert_eq!(pasted("${APP_NAME} for $5", true).written(), r#""${APP_NAME} for \$5""#);
        assert_eq!(pasted("${APP_NAME}", false).written(), r#""\${APP_NAME}""#);
        assert_eq!(pasted("${", true).written(), r#""\${""#);
    }

    #[test]
    fn typing_and_pasting_write_the_same_values() {
        for value in [
            "pa$word",
            "a$",
            "it's",
            r"a\b",
            "my pa$s",
            "${NAME}",
            "a!b",
            "postgres://example.com/db?sslmode=require&x=y",
        ] {
            let typed = environments::with_key("", "NAME", value);
            let entry = pasted(value, value == "${NAME}");
            assert_eq!(format!("NAME={}\n", entry.written()), typed);
        }
        // The browser has already removed the quotes around a pasted value.
        let written = pasted("'literal'", false).written();
        assert_eq!(environments::unquote(&written), "'literal'");
        assert_ne!(written, "'literal'");
    }

    #[test]
    fn the_preview_distinguishes_references_from_their_literal_text() {
        assert!(pasted("plain", false).is(" plain "));
        assert!(pasted("plain", false).is("'plain'"));
        assert!(pasted("pa$word", false).is("'pa$word'"));
        assert!(pasted(r"a\b", false).is(r"'a\b'"));
        assert!(pasted("${TITLE}", true).is("${TITLE}"));
        assert!(pasted("${TITLE}", true).is(r#""${TITLE}""#));
        assert!(pasted("${TITLE}", false).is("'${TITLE}'"));
        assert!(!pasted("${TITLE}", true).is("'${TITLE}'"));
        assert!(!pasted("${TITLE}", false).is("${TITLE}"));
        assert!(!pasted("${TITLE}", true).is(r#""\${TITLE}""#));
        assert!(!pasted("it's", false).is("it's"));
        assert!(!pasted(r"a\b", false).is(r"a\b"));
        let written = pasted("${TITLE}", false).written();
        let file = format!("NAME={written}\n");
        assert_eq!(
            environments::value_in(&file, "NAME", Runtime::Php),
            Some(Some("${TITLE}".into()))
        );
    }

    #[test]
    fn a_php_literal_that_needs_repair_counts_as_changed() {
        let entry = pasted(r#"#a=""#, false);
        let file = r#"NAME='#a="'"#;
        assert_eq!(entry.matches(file, Runtime::Php), Some(false));
        for runtime in [Runtime::Rust, Runtime::Go] {
            assert_eq!(entry.matches(file, runtime), Some(true));
        }
        let repaired = format!("NAME={}", entry.written());
        assert_eq!(entry.matches(&repaired, Runtime::Php), Some(true));
        assert_eq!(
            pasted(r#"#a="b""#, false).matches(r#"NAME='#a="b"'"#, Runtime::Php),
            Some(true)
        );
    }

    #[test]
    fn a_value_written_another_way_is_still_the_same() {
        assert!(pasted("two words", false).is(r#""two words""#));
        assert!(pasted("a@b", false).is("a@b"));
        assert!(pasted("a!b", false).is("a!b"));
        // Unquoted, the app would read something else than a dollar sign here.
        assert!(!pasted("pa$word", false).is("pa$word"));
        assert!(!pasted("other", false).is("two"));
    }

    #[test]
    fn duplicate_keys_compare_the_value_the_app_reads() {
        let file = "NAME=first\nNAME=last\n";
        for (runtime, expected) in [(Runtime::Rust, "first"), (Runtime::Php, "last"), (Runtime::Go, "last")] {
            assert_eq!(
                pasted(expected, false).matches(file, runtime),
                Some(true),
                "{runtime:?}"
            );
        }
    }
}
