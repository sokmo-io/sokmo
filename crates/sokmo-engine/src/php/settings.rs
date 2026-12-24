//! The PHP values a person can choose for a site: for its web pages, and one for its background work.

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

use super::PhpVersion;
use super::more::PhpMore;
use super::room::PhpPool;
use crate::ValidationError;

/// Megabytes that one request may use.
pub const MEMORY: RangeInclusive<u16> = 32..=2048;
/// How many requests a site answers at once.
pub const PROCESSES: RangeInclusive<u8> = 1..=64;
/// Megabytes of one upload.
pub const UPLOAD: RangeInclusive<u16> = 1..=2048;
/// Seconds that PHP works on one request. Waiting for a database or another server does not count.
pub const SECONDS: RangeInclusive<u16> = 5..=3600;
/// Fields that PHP reads from one form.
pub const FIELDS: RangeInclusive<u32> = 100..=100_000;
/// Megabytes that an app can give one of its requests by itself. Never less than it has anyway.
pub const MAX_MEMORY: RangeInclusive<u16> = 32..=4096;
/// The first PHP that has such a limit. Without it an app can take as much as it wants.
pub const MAX_MEMORY_SINCE: PhpVersion = PhpVersion::V8_5;

/// Megabytes that one job of a worker or one scheduled command may use. The least is what PHP gives a web
/// page, so an app that runs can also start its worker.
pub const JOB_MEMORY: RangeInclusive<u16> = 128..=4096;

/// The functions of PHP that start a program on the server.
pub const COMMANDS: [&str; 7] = [
    "exec",
    "shell_exec",
    "system",
    "passthru",
    "popen",
    "proc_open",
    "pcntl_exec",
];

/// What applies while nobody chose a value. Memory, time and fields are PHP's own.
pub const DEFAULT_MEMORY: u16 = 128;
/// See [`DEFAULT_MEMORY`].
pub const DEFAULT_UPLOAD: u16 = 64;
/// See [`DEFAULT_MEMORY`].
pub const DEFAULT_SECONDS: u16 = 30;
/// See [`DEFAULT_MEMORY`].
pub const DEFAULT_FIELDS: u32 = 1000;

/// When the processes of a site run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhpStart {
    /// Always.
    Ready,
    /// They start with a visitor, and end after a quiet minute.
    Needed,
}

/// Only what somebody chose. Everything else follows Sokmo's defaults, also when those change.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PhpSettings {
    /// See [`MEMORY`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<u16>,
    /// See [`PROCESSES`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub processes: Option<u8>,
    /// See [`PhpStart`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<PhpStart>,
    /// See [`UPLOAD`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upload: Option<u16>,
    /// See [`SECONDS`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u16>,
    /// See [`FIELDS`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fields: Option<u32>,
    /// See [`MAX_MEMORY`]. It waits while the site runs a PHP before [`MAX_MEMORY_SINCE`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_memory: Option<u16>,
    /// See [`JOB_MEMORY`]. Without it, background work has no limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job_memory: Option<u16>,
    /// Web pages cannot use [`COMMANDS`].
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub block_commands: bool,
    /// See [`MORE`](super::more::MORE).
    #[serde(skip_serializing_if = "PhpMore::is_empty")]
    pub more: PhpMore,
}

impl PhpSettings {
    /// Whether nobody chose anything.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Without what only background work has. When this stays the same, no web page notices a change.
    #[must_use]
    pub fn for_pages(self) -> Self {
        Self {
            job_memory: None,
            ..self
        }
    }

    /// Checks every value against its range.
    pub fn validate(&self) -> Result<(), ValidationError> {
        fn within<T: PartialOrd>(value: Option<T>, range: &RangeInclusive<T>) -> bool {
            value.is_none_or(|value| range.contains(&value))
        }
        let valid = within(self.memory, &MEMORY)
            && within(self.processes, &PROCESSES)
            && within(self.upload, &UPLOAD)
            && within(self.seconds, &SECONDS)
            && within(self.fields, &FIELDS)
            && within(self.max_memory, &MAX_MEMORY)
            && within(self.job_memory, &JOB_MEMORY)
            && self.max_memory.is_none_or(|most| most >= self.memory())
            && self.more.valid();
        if valid {
            Ok(())
        } else {
            Err(ValidationError::PhpSettings)
        }
    }

    /// The processes of the site, where `usual` is what the server would give it.
    pub fn pool(&self, usual: PhpPool) -> PhpPool {
        PhpPool {
            processes: self.processes.unwrap_or(usual.processes),
            ready: self.start.map_or(usual.ready, |start| start == PhpStart::Ready),
        }
    }

    /// Megabytes for one request.
    pub fn memory(&self) -> u16 {
        self.memory.unwrap_or(DEFAULT_MEMORY)
    }

    /// Megabytes of the largest upload, for PHP and for the web server.
    pub fn upload(&self) -> u16 {
        self.upload.unwrap_or(DEFAULT_UPLOAD)
    }

    /// The lines of PHP-FPM's pool file that a choice adds. Background work does not read it. The app can still raise its memory, time and
    /// fields while it runs, as many packages for exports do.
    pub fn directives(&self, version: PhpVersion) -> String {
        let most = self.max_memory.filter(|_| version >= MAX_MEMORY_SINCE);
        let memory = self.memory.or(most.map(|_| self.memory()));
        let lines = [
            memory.map(|megabytes| format!("php_value[memory_limit] = {megabytes}M\n")),
            // PHP-FPM sets the last line first, and this one also moves the limit for one request. So it
            // has to stand below that.
            most.map(|megabytes| format!("php_value[max_memory_limit] = {megabytes}M\n")),
            self.seconds
                .map(|seconds| format!("php_value[max_execution_time] = {seconds}\n")),
            self.fields
                .map(|fields| format!("php_value[max_input_vars] = {fields}\n")),
            self.block_commands
                .then(|| format!("php_admin_value[disable_functions] = {}\n", COMMANDS.join(","))),
            Some(self.more.directives()),
        ];
        let lines: String = lines.into_iter().flatten().collect();
        if lines.is_empty() {
            return lines;
        }
        format!("; Chosen on the PHP page of the site.\n{lines}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: PhpSettings = PhpSettings {
        memory: Some(256),
        processes: Some(12),
        start: Some(PhpStart::Needed),
        upload: Some(200),
        seconds: Some(120),
        fields: Some(5000),
        max_memory: None,
        job_memory: Some(512),
        block_commands: false,
        more: PhpMore::empty(),
    };

    #[test]
    fn only_what_was_chosen_is_written() {
        let usual = PhpPool {
            processes: 8,
            ready: true,
        };
        let none = PhpSettings::default();
        assert!(none.is_default() && !ALL.is_default());
        assert_eq!(serde_json::to_string(&none).unwrap(), "{}");
        assert_eq!(
            (none.pool(usual), none.upload(), &*none.directives(PhpVersion::V8_5)),
            (usual, 64, "")
        );
        assert_eq!(
            ALL.pool(usual),
            PhpPool {
                processes: 12,
                ready: false
            }
        );
        assert_eq!(
            ALL.directives(PhpVersion::V8_5),
            "; Chosen on the PHP page of the site.\nphp_value[memory_limit] = 256M\n\
             php_value[max_execution_time] = 120\nphp_value[max_input_vars] = 5000\n"
        );
        let text = serde_json::to_string(&ALL).unwrap();
        assert_eq!(serde_json::from_str::<PhpSettings>(&text).unwrap(), ALL);
    }

    #[test]
    fn a_hard_limit_stands_below_the_usual_one_and_only_where_php_has_it() {
        let hard = PhpSettings {
            max_memory: Some(512),
            ..PhpSettings::default()
        };
        assert!(hard.validate().is_ok());
        let lines = "; Chosen on the PHP page of the site.\nphp_value[memory_limit] = 128M\nphp_value[max_memory_limit] = 512M\n";
        assert_eq!(hard.directives(PhpVersion::V8_5), lines);
        assert_eq!(hard.directives(PhpVersion::V8_6), lines);
        assert_eq!(hard.directives(PhpVersion::V8_4), "");
        for (memory, most, valid) in [
            (None, 127, false),
            (None, 128, true),
            (Some(512), 256, false),
            (Some(64), 64, true),
        ] {
            let settings = PhpSettings {
                memory,
                max_memory: Some(most),
                ..PhpSettings::default()
            };
            assert_eq!(settings.validate().is_ok(), valid, "{settings:?}");
        }
    }

    #[test]
    fn commands_and_more_values_are_chosen_like_the_others() {
        let text = r#"{"block_commands":true,"more":{"max_file_uploads":50}}"#;
        let settings: PhpSettings = serde_json::from_str(text).unwrap();
        assert!(settings.validate().is_ok() && !settings.is_default());
        assert_eq!(serde_json::to_string(&settings).unwrap(), text);
        assert_eq!(
            settings.directives(PhpVersion::V8_3),
            "; Chosen on the PHP page of the site.\n\
             php_admin_value[disable_functions] = exec,shell_exec,system,passthru,popen,proc_open,pcntl_exec\n\
             php_value[max_file_uploads] = 50\n"
        );
        let wrong = serde_json::from_str::<PhpSettings>(r#"{"more":{"max_file_uploads":0}}"#).unwrap();
        assert_eq!(wrong.validate(), Err(ValidationError::PhpSettings));
    }

    #[test]
    fn a_value_outside_its_range_is_refused() {
        assert!(PhpSettings::default().validate().is_ok() && ALL.validate().is_ok());
        let bad = [
            PhpSettings {
                memory: Some(31),
                ..ALL
            },
            PhpSettings {
                memory: Some(2049),
                ..ALL
            },
            PhpSettings {
                processes: Some(0),
                ..ALL
            },
            PhpSettings {
                processes: Some(65),
                ..ALL
            },
            PhpSettings { upload: Some(0), ..ALL },
            PhpSettings {
                seconds: Some(4),
                ..ALL
            },
            PhpSettings {
                fields: Some(99),
                ..ALL
            },
            PhpSettings {
                job_memory: Some(127),
                ..ALL
            },
            PhpSettings {
                job_memory: Some(4097),
                ..ALL
            },
        ];
        for settings in bad {
            assert_eq!(settings.validate(), Err(ValidationError::PhpSettings), "{settings:?}");
        }
        for text in [r#"{"memory":"1G"}"#, r#"{"memory":-1}"#, r#"{"auto_prepend_file":1}"#] {
            assert!(serde_json::from_str::<PhpSettings>(text).is_err(), "{text}");
        }
    }
}
