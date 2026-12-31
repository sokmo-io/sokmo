pub(crate) mod app_key;
pub mod connection_problem;
pub mod dotenv;
pub mod first_run;
pub mod fonts;
pub mod look;
pub mod mail;
pub mod outside;
pub mod redact;
pub(crate) mod site_name;
pub mod status;
pub mod status_assets;
pub mod toml;
pub mod user_agent;
pub mod version;
pub(crate) mod writes;

/// "1 second", "20 seconds".
pub fn seconds(count: u64) -> String {
    format!("{count} second{}", if count == 1 { "" } else { "s" })
}

/// "1 site", "3 sites".
pub fn counted(count: u64, word: &str) -> String {
    format!("{count} {word}{}", if count == 1 { "" } else { "s" })
}
