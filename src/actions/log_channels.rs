//! Where an app writes its log and its mail, as its `.env` says. The Logs tab shows what reaches standard error, so
//! a site that writes to a file looks quiet there while it fails.

use std::collections::HashSet;

use laravel::time::{Dates, ToSpan};
use serde::Serialize;

use super::environments::{self, value_in};
use crate::models::{Runtime, SetupStatus, Site, SitePhpUsage};

/// The server is asked every 5 minutes. Much later, the file can have any size.
const SIZE_HOURS: i64 = 1;

/// A log that does not come to the Logs tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Away {
    /// One file that only grows.
    File,
    /// A file for each day. The app removes the old ones itself.
    Days,
    /// Such as Slack, or nowhere at all.
    Elsewhere,
    /// The app has no such channel, and does not start.
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Goes {
    ToTheLogsTab,
    Away(Away),
    /// A channel that the app itself defines, or a value made of others.
    NobodyKnows,
}

/// What becomes of the mail of an app that has no mailer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NoMail {
    Log,
    Unset,
}

/// For the Logs tab: what does not come there, and who does not get mail.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct AppOutput {
    log: Option<Away>,
    /// Bytes of the one file, when the server said it lately.
    size: Option<u64>,
    mail: Option<NoMail>,
    /// The log settings are saved, and the app does not use them yet.
    waiting: bool,
}

impl AppOutput {
    /// `None` before the setup, which writes these settings.
    pub async fn load(site: &Site) -> laravel::Result<Option<Self>> {
        if site.setup_status != SetupStatus::Ok {
            return Ok(None);
        }
        let log = match now(site) {
            Goes::Away(away) => Some(away),
            Goes::ToTheLogsTab | Goes::NobodyKnows => None,
        };
        let size = if log == Some(Away::File) {
            file_size(site).await?
        } else {
            None
        };
        Ok(Some(Self {
            log,
            size,
            mail: no_mail(site),
            waiting: site
                .environment_changes
                .0
                .iter()
                .any(|key| ["LOG_CHANNEL", "LOG_STACK"].contains(&key.as_str())),
        }))
    }
}

async fn file_size(site: &Site) -> laravel::Result<Option<u64>> {
    let usage = SitePhpUsage::query()
        .filter(SitePhpUsage::site_id.eq(site.id))
        .filter(SitePhpUsage::answered_at.gt(laravel::now().timestamp().minus(SIZE_HOURS.hours())))
        .first()
        .await?;
    Ok(usage.and_then(|usage| usage.report.log_file))
}

/// Laravel writes mail to the log until somebody chooses a mailer. An app in Go has no such rule.
fn no_mail(site: &Site) -> Option<NoMail> {
    match value_in(environments::contents(site), "MAIL_MAILER", site.runtime) {
        Some(Some(mailer)) if mailer == "log" => Some(NoMail::Log),
        Some(Some(mailer)) if !mailer.is_empty() && !(site.runtime == Runtime::Rust && is_blank(&mailer)) => None,
        Some(None) => None,
        _ => matches!(site.runtime, Runtime::Php | Runtime::Rust).then_some(NoMail::Unset),
    }
}

fn now(site: &Site) -> Goes {
    let environment = environments::contents(site);
    goes(
        site.runtime,
        value_in(environment, "LOG_CHANNEL", site.runtime),
        value_in(environment, "LOG_STACK", site.runtime),
    )
}

/// Why a pasted `key` would take the log away, or `None` when it does not. `pasted` finds a value in the same text.
pub(super) fn takes_away(site: &Site, key: &str, pasted: impl Fn(&str) -> Option<String>) -> Option<&'static str> {
    let environment = environments::contents(site);
    let with = |name: &str| {
        pasted(name)
            .map(Some)
            .or_else(|| value_in(environment, name, site.runtime))
    };
    let then = match key {
        "LOG_CHANNEL" => goes(site.runtime, with("LOG_CHANNEL"), with("LOG_STACK")),
        // It counts only for a site whose channel is a stack already: the other key has an answer of its own.
        "LOG_STACK" if !matches!(now(site), Goes::Away(_)) => goes(
            site.runtime,
            value_in(environment, "LOG_CHANNEL", site.runtime),
            with("LOG_STACK"),
        ),
        _ => return None,
    };
    match then {
        Goes::ToTheLogsTab => None,
        Goes::Away(Away::Unknown) => Some("The app does not start with this log channel."),
        Goes::Away(_) => Some("With this, errors do not show in the Logs tab."),
        Goes::NobodyKnows => Some("With this, errors may not show in the Logs tab."),
    }
}

/// `Some(None)` is a value that only the app's own loader can read.
fn goes(runtime: Runtime, channel: Option<Option<String>>, stack: Option<Option<String>>) -> Goes {
    let channel = match channel {
        Some(None) => return Goes::NobodyKnows,
        channel => channel.flatten(),
    };
    match runtime {
        Runtime::Unknown => Goes::NobodyKnows,
        Runtime::Php => match (channel.as_deref(), stack) {
            // The stack is read only when it is the channel.
            (None | Some("stack"), Some(None)) => Goes::NobodyKnows,
            (channel, stack) => php(channel, stack.flatten().as_deref()),
        },
        Runtime::Rust => rust(channel.as_deref()),
        // The name means what the app makes of it.
        Runtime::Go => match channel.as_deref() {
            None | Some("stderr") => Goes::ToTheLogsTab,
            Some(_) => Goes::NobodyKnows,
        },
    }
}

fn names(list: &str) -> Vec<&str> {
    list.split(',').map(str::trim).filter(|name| !name.is_empty()).collect()
}

/// The channels in `config/logging.php` of a new Laravel app.
fn php(channel: Option<&str>, stack: Option<&str>) -> Goes {
    let channels = match channel {
        None | Some("stack") => names(stack.unwrap_or("single")),
        Some(channel) => vec![channel],
    };
    // PHP's own errors go to the journal, and Sokmo sets that for each site. The channel "null" ends a stack: what
    // stands behind it gets nothing.
    let mut heard = channels.iter().take_while(|name| **name != "null");
    if heard.any(|name| ["stderr", "errorlog"].contains(name)) {
        return Goes::ToTheLogsTab;
    }
    let known = [
        "single",
        "daily",
        "monthly",
        "slack",
        "papertrail",
        "syslog",
        "null",
        "emergency",
        "",
    ];
    if channels
        .iter()
        .any(|name| !known.contains(name) && !["stderr", "errorlog"].contains(name))
    {
        return Goes::NobodyKnows;
    }
    // Without a channel that works, Laravel writes to the same file.
    if channels.is_empty() || channels.iter().any(|name| ["single", "emergency", ""].contains(name)) {
        Goes::Away(Away::File)
    } else if channels.iter().any(|name| ["daily", "monthly"].contains(name)) {
        Goes::Away(Away::Days)
    } else {
        Goes::Away(Away::Elsewhere)
    }
}

/// Laravel for Rust reads these words as no value.
fn is_blank(value: &str) -> bool {
    ["", "null", "(null)", "empty", "(empty)"]
        .iter()
        .any(|word| value.eq_ignore_ascii_case(word))
}

/// Laravel for Rust takes a list of its own four, and does not start with another name or with one of them twice.
fn rust(channel: Option<&str>) -> Goes {
    let channel = channel.filter(|value| !is_blank(value));
    let channels: Vec<String> = channel.map_or_else(Vec::new, |list| {
        names(list).into_iter().map(str::to_ascii_lowercase).collect()
    });
    let any = |name: &str| channels.iter().any(|channel| channel == name);
    let known = ["stderr", "stdout", "daily", "laravel-cloud-socket"];
    let twice = channels.iter().collect::<HashSet<_>>().len() < channels.len();
    if twice || channels.iter().any(|name| !known.contains(&name.as_str())) {
        Goes::Away(Away::Unknown)
    } else if channel.is_none() || any("stderr") || any("stdout") {
        Goes::ToTheLogsTab
    } else if any("daily") {
        Goes::Away(Away::Days)
    } else {
        Goes::Away(Away::Elsewhere)
    }
}
