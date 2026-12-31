//! Diagnostics in the redacted output of a failed build or deploy.

use std::sync::LazyLock;

use regex::{Regex, RegexSet};

static ERRORS: LazyLock<RegexSet> = LazyLock::new(|| {
    RegexSet::new([
        r"^(?:- |Root ).* requires .* (?:-> |but it |which |your php version |could not be found)",
        r"^- .* (?:is not present in the lock file|does not satisfy your constraint)",
        r"^(?:Script .* returned with error code|Your Composer dependencies require )",
        r"^(?:PHP )?(?:Fatal error:|Parse error:|Uncaught |Error: |[A-Za-z_\\]+Exception: )",
        r"This release needs PHP extensions .* on this server does not have: ",
        r"^(?:.*(?:Exception: |Error: ))?SQLSTATE\[[A-Z0-9]{5}\]",
        r"^npm (?:ERR!|error) (?:code E|Missing script:|E[A-Z]+ |404 |Cannot |Invalid |[0-9]+ Not Found)",
        r"^error(?:\[E[0-9]+\])?: ",
        r"^\S+\.go:[0-9]+:(?:[0-9]+:)? |^go: (?:errors? |.*: (?:reading |unknown revision|no such file))",
        r"\b[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+\b\s+(?i:is required|(?:is )?(?:not set|missing|undefined|empty)|isn[’']t set)\b",
        r"(?i:\b(?:missing|undefined)\b).*\b[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+\b",
        r"(?i:\bno space left on device\b)",
    ])
    .unwrap()
});

pub(crate) fn is_error(line: &str) -> bool {
    let line = line.trim();
    if [
        "error: aborting due to ",
        "error: could not compile ",
        "Stack trace:",
        "A migration of the new release failed.",
        "php artisan optimize failed.",
        "php artisan storage:link failed.",
        "#",
        "`",
    ]
    .iter()
    .any(|prefix| line.starts_with(prefix))
    {
        return false;
    }
    // A check can name a key and find it.
    let went_well = ["ok", "done", "passed", "✓"]
        .iter()
        .any(|word| line.trim_end_matches('.').to_lowercase().ends_with(word));
    !went_well && !line.contains("-> satisfiable by") && ERRORS.is_match(line)
}

pub(crate) fn extensions(line: &str) -> Vec<String> {
    static COMPOSER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\brequires (?:PHP extension )?ext-([a-z0-9_-]{1,32}) .*missing from your system").unwrap()
    });
    if let Some(found) = COMPOSER.captures(line) {
        return vec![found[1].to_owned()];
    }
    sokmo_engine::laravel_php::missing(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_is_not_a_missing_key() {
        assert!(!is_error("Checking required environment variable MAIL_HOST ... OK"));
        assert!(!is_error("Checking for missing MAIL_HOST ... OK"));
        assert!(is_error("MAIL_HOST is required"));
        assert!(is_error("Missing MAIL_HOST"));
        assert!(is_error("MAIL_HOST isn't set"));
    }

    #[test]
    fn the_first_diagnostic_names_the_missing_extensions() {
        let composer = include_str!("../../tests/fixtures/step-errors/composer.txt");
        let first = composer.lines().find(|line| is_error(line)).unwrap();
        assert_eq!(extensions(first), ["example"]);
        let check = "This release needs PHP extensions that PHP 8.5 on this server does not have: gmp, imagick.";
        assert!(is_error(check));
        assert_eq!(extensions(check), ["gmp", "imagick"]);
    }
}
