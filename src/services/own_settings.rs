//! Which settings of the panel somebody made themselves. A new server has only the ones that `ops/install.sh`
//! writes, so the recovery file names all others.

use std::io::ErrorKind;
use std::path::PathBuf;

use laravel::container::singleton;

/// Each installation has values of its own here. The installer writes them, or the recovery file has them.
const OF_EACH_PANEL: [&str; 5] = ["APP_KEY", "APP_PREVIOUS_KEYS", "APP_CIPHER", "APP_URL", "DATABASE_URL"];

/// What every new installation has, from `write_env` in `ops/install.sh`.
const OF_A_NEW_PANEL: [(&str, &str); 9] = [
    ("APP_NAME", "Sokmo"),
    ("APP_ENV", "production"),
    ("APP_DEBUG", "false"),
    ("LOG_CHANNEL", "stderr"),
    ("LOG_LEVEL", "info"),
    ("DB_CONNECTION", "postgres"),
    ("CACHE_STORE", "database"),
    ("QUEUE_CONNECTION", "database"),
    ("SESSION_DRIVER", "database"),
];

/// The panel's own `.env`. The environment of the process has the same names, but among those of systemd.
#[derive(Clone)]
pub struct SettingsFile(PathBuf);

#[singleton]
async fn settings_file() -> laravel::Result<SettingsFile> {
    // Where the framework reads it.
    Ok(SettingsFile::at(".env"))
}

impl SettingsFile {
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    /// The names of the settings that a new installation does not have like this, sorted. `None` when the file
    /// cannot be read. The values never leave this function.
    pub async fn own_names(&self) -> Option<Vec<String>> {
        match tokio::fs::read_to_string(&self.0).await {
            Ok(text) => own_names(&text),
            Err(error) if error.kind() == ErrorKind::NotFound => Some(Vec::new()),
            Err(_) => None,
        }
    }
}

fn own_names(text: &str) -> Option<Vec<String>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // systemd can join the next line to a value that dotenvy ends here.
    if text.lines().any(|line| line.ends_with('\\')) {
        return None;
    }
    // The framework reads the file with this too. Its error can hold a value, so nobody gets it.
    let lines: Vec<(String, String)> = dotenvy::from_read_iter(text.as_bytes())
        .collect::<Result<_, _>>()
        .ok()?;
    let mut names: Vec<_> = lines
        .into_iter()
        .filter(|(name, value)| is_own(name, value))
        .map(|(name, _)| name)
        .collect();
    names.sort_unstable();
    names.dedup();
    Some(names)
}

fn is_own(name: &str, value: &str) -> bool {
    if OF_EACH_PANEL.contains(&name) {
        return false;
    }
    match OF_A_NEW_PANEL.iter().find(|(known, _)| *known == name) {
        Some((_, new)) => value != *new,
        // An empty one counts as not set.
        None => !value.trim().is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The file of a new installation, with the values that differ for each one.
    fn new_file() -> String {
        let installer = include_str!("../../ops/install.sh");
        let (_, rest) = installer
            .split_once("as_sokmo tee \"$tmp\" >/dev/null <<EOF\n")
            .unwrap();
        let (file, _) = rest.split_once("\nEOF\n").unwrap();
        assert!(file.starts_with("APP_NAME="), "{file}");
        file.replace("$key", "base64:QkJC")
            .replace("$domain", "panel.example.com")
            .replace("$password", "0123abcd")
            .replace("$db", "sokmo")
    }

    #[test]
    fn a_new_installation_has_no_settings_of_its_own() {
        assert_eq!(own_names(&new_file()), Some(Vec::new()));
        let moved = "APP_URL=https://other.example.com\nAPP_PREVIOUS_KEYS=base64:QUFB\nAPP_CIPHER=AES-256-GCM\n";
        assert_eq!(own_names(&format!("{moved}{}\n", new_file())), Some(Vec::new()));
    }

    #[test]
    fn what_somebody_added_or_changed_is_named_once() {
        let file = new_file().replace("LOG_LEVEL=info", "LOG_LEVEL=debug");
        let added =
            "export RESEND_API_KEY=re_made_up\n# SMS_FROM=1\nMAIL_FROM_NAME=\"A B\"\nMAIL_FROM_NAME=C\nSMS_SENDER=\n";
        let names = own_names(&format!("{file}\n{added}")).unwrap();
        assert_eq!(names, ["LOG_LEVEL", "MAIL_FROM_NAME", "RESEND_API_KEY"]);
    }

    /// A line of a long value can look like a setting, and then a part of a secret would be its name.
    #[test]
    fn no_part_of_a_value_is_a_name() {
        let names = own_names("PRIVATE=\"-----BEGIN\nc2VjcmV0=\n-----END\"\nAFTER=1\n");
        assert_eq!(names.unwrap(), ["AFTER", "PRIVATE"]);
        assert!(own_names("PRIVATE=first\\\nsecret=last\n").is_none());
        assert_eq!(own_names("MAIL_PASSWORD made up=x\n"), None);
    }

    #[tokio::test]
    async fn a_file_that_cannot_be_read_is_unknown_and_none_is_empty() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(SettingsFile::at(folder.path()).own_names().await, None);
        let missing = SettingsFile::at(folder.path().join(".env"));
        assert_eq!(missing.own_names().await, Some(Vec::new()));
    }
}
