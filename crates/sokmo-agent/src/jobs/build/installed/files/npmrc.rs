//! What `.npmrc` sets. Only settings that were looked at let packages be kept: others can choose them for another
//! computer, leave some out, or name code of the app.

/// They change where packages come from, how npm talks, or what it does in other commands.
const KNOWN: [&str; 24] = [
    "audit",
    "audit-level",
    "color",
    "engine-strict",
    "fetch-retries",
    "fetch-retry-factor",
    "fetch-retry-maxtimeout",
    "fetch-retry-mintimeout",
    "fetch-timeout",
    "fund",
    "ignore-scripts",
    "legacy-peer-deps",
    "loglevel",
    "maxsockets",
    "min-release-age",
    "prefer-offline",
    "prefer-online",
    "progress",
    "registry",
    "save-exact",
    "save-prefix",
    "strict-peer-deps",
    "strict-ssl",
    "update-notifier",
];

/// Whether every line is a setting that was looked at.
pub fn is_known(settings: &[u8]) -> bool {
    let settings = String::from_utf8_lossy(settings);
    lines(&settings).all(|(name, _)| {
        KNOWN.contains(&name) || name.starts_with("//") || (name.starts_with('@') && name.ends_with(":registry"))
    })
}

/// Whether `.npmrc` turns off every script. A line that is written in another way does not count: then the
/// scripts run through npm, which reads the file itself.
pub fn ignores_scripts(settings: &[u8]) -> bool {
    let settings = String::from_utf8_lossy(settings);
    lines(&settings)
        .filter(|(name, _)| *name == "ignore-scripts")
        .last()
        .is_some_and(|(_, value)| value == "true")
}

/// The names and values, with lines that end as npm takes it.
fn lines(settings: &str) -> impl Iterator<Item = (&str, &str)> {
    settings
        .split(['\n', '\r'])
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with([';', '#']))
        .map(|line| line.split_once('=').unwrap_or((line, "")))
        .map(|(name, value)| (name.trim(), value.trim()))
}
