//! The PHP values a person can choose for the web pages of a site.

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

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
}

impl PhpSettings {
    /// Whether nobody chose anything.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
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
            && within(self.fields, &FIELDS);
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

    /// Megabytes of the largest upload, for PHP and for the web server.
    pub fn upload(&self) -> u16 {
        self.upload.unwrap_or(DEFAULT_UPLOAD)
    }

    /// The lines of PHP-FPM's pool file that a choice adds. The app can still raise these limits while
    /// it runs, as many packages for exports do.
    pub fn directives(&self) -> String {
        let lines = [
            self.memory.map(|megabytes| format!("memory_limit] = {megabytes}M")),
            self.seconds.map(|seconds| format!("max_execution_time] = {seconds}")),
            self.fields.map(|fields| format!("max_input_vars] = {fields}")),
        ];
        let lines: Vec<_> = lines
            .into_iter()
            .flatten()
            .map(|line| format!("php_value[{line}\n"))
            .collect();
        if lines.is_empty() {
            return String::new();
        }
        format!("; Chosen on the PHP page of the site.\n{}", lines.concat())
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
        assert_eq!((none.pool(usual), none.upload(), &*none.directives()), (usual, 64, ""));
        assert_eq!(
            ALL.pool(usual),
            PhpPool {
                processes: 12,
                ready: false
            }
        );
        assert_eq!(
            ALL.directives(),
            "; Chosen on the PHP page of the site.\nphp_value[memory_limit] = 256M\n\
             php_value[max_execution_time] = 120\nphp_value[max_input_vars] = 5000\n"
        );
        let text = serde_json::to_string(&ALL).unwrap();
        assert_eq!(serde_json::from_str::<PhpSettings>(&text).unwrap(), ALL);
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
        ];
        for settings in bad {
            assert_eq!(settings.validate(), Err(ValidationError::PhpSettings), "{settings:?}");
        }
        for text in [r#"{"memory":"1G"}"#, r#"{"memory":-1}"#, r#"{"auto_prepend_file":1}"#] {
            assert!(serde_json::from_str::<PhpSettings>(text).is_err(), "{text}");
        }
    }
}
