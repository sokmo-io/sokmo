//! PHP values that few apps need, for whoever looks for one by its name. This list is the only one: the
//! agent takes nothing else, and the panel shows what stands here.
//!
//! Each of them works from PHP-FPM's pool file, tried with PHP 8.3 to 8.6. The defaults are the ones of
//! the `php.ini` that the packages bring.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ValidationError;

/// One value that a person can choose.
#[derive(Debug, Serialize)]
pub struct MoreSetting {
    /// As PHP calls it, also in a record.
    pub ini: &'static str,
    /// In plain words.
    pub name: &'static str,
    /// When somebody needs it.
    pub about: &'static str,
    /// What the number counts, such as `s`. Can be empty.
    pub unit: &'static str,
    /// 0 is off and 1 is on.
    pub switch: bool,
    /// The lowest number.
    pub least: u32,
    /// The highest number.
    pub most: u32,
    /// Between two numbers of − and +.
    pub step: u32,
    /// What applies while nobody chose a value.
    pub usual: u32,
    /// Set when 0 turns it off, to the number that comes first after that.
    pub from_off: Option<u32>,
    #[serde(skip)]
    form: Form,
}

/// How a number stands in the pool file.
#[derive(Debug)]
enum Form {
    /// The app can still change it.
    Php,
    PhpKilobytes,
    /// The app cannot change it.
    Fixed,
    /// A value of PHP-FPM itself.
    Pool,
    /// The template has a place for it.
    Template,
}

const NUMBER: MoreSetting = MoreSetting {
    ini: "",
    name: "",
    about: "",
    unit: "",
    switch: false,
    least: 0,
    most: 1,
    step: 1,
    usual: 0,
    from_off: None,
    form: Form::Php,
};
const MAX_REQUESTS: &str = "pm.max_requests";
const COUNT: usize = 8;

/// Every value, in the order of the page.
pub static MORE: [MoreSetting; COUNT] = [
    MoreSetting {
        ini: "default_socket_timeout",
        name: "Wait for another server",
        about: "How long PHP waits for an answer, such as from a mail server. Laravel’s HTTP client has its own limit.",
        unit: "s",
        least: 1,
        most: 600,
        step: 10,
        usual: 60,
        ..NUMBER
    },
    MoreSetting {
        ini: "max_file_uploads",
        name: "Files in one upload",
        about: "PHP drops the files above this number, and the visitor sees no error.",
        least: 1,
        most: 500,
        step: 10,
        usual: 20,
        ..NUMBER
    },
    MoreSetting {
        ini: "request_terminate_timeout",
        name: "End a request after",
        about: "This also counts waiting, for example for the database. The visitor gets an error page.",
        unit: "s",
        // Caddy repeats a request that ends within its first 10 seconds.
        least: 30,
        most: 3600,
        step: 30,
        from_off: Some(300),
        form: Form::Pool,
        ..NUMBER
    },
    MoreSetting {
        ini: MAX_REQUESTS,
        name: "Requests for one process",
        about: "Then it starts fresh, which gives back memory that an app or an extension leaks.",
        least: 50,
        most: 100_000,
        step: 500,
        usual: 1000,
        form: Form::Template,
        ..NUMBER
    },
    MoreSetting {
        ini: "output_buffering",
        name: "Collect output before sending",
        about: "A page that sends its answer in small pieces can need it off.",
        unit: "KB",
        least: 4,
        most: 64,
        step: 4,
        usual: 4,
        from_off: Some(4),
        form: Form::PhpKilobytes,
        ..NUMBER
    },
    MoreSetting {
        ini: "pcre.backtrack_limit",
        name: "Steps for one text search",
        about: "Long texts can need more, such as a large PDF that is made from HTML.",
        least: 100_000,
        most: 10_000_000,
        step: 1_000_000,
        usual: 1_000_000,
        ..NUMBER
    },
    MoreSetting {
        ini: "allow_url_fopen",
        name: "Open web addresses like files",
        about: "Some older packages need it. Laravel’s HTTP client does not.",
        switch: true,
        usual: 1,
        form: Form::Fixed,
        ..NUMBER
    },
    MoreSetting {
        ini: "zend.exception_ignore_args",
        name: "Keep arguments out of errors",
        about: "When it is off, an error report shows what each function got. That can be personal data.",
        switch: true,
        usual: 1,
        ..NUMBER
    },
];

impl MoreSetting {
    /// Whether a person can choose this number.
    pub fn takes(&self, value: u32) -> bool {
        (self.least..=self.most).contains(&value) || (value == 0 && self.from_off.is_some())
    }

    fn directive(&self, value: u32) -> Option<String> {
        let Self { ini, .. } = self;
        Some(match self.form {
            Form::Php => format!("php_value[{ini}] = {value}\n"),
            Form::PhpKilobytes => format!("php_value[{ini}] = {}\n", value * 1024),
            Form::Fixed => format!("php_admin_value[{ini}] = {value}\n"),
            Form::Pool => format!("{ini} = {value}\n"),
            Form::Template => return None,
        })
    }
}

/// What somebody chose from [`MORE`], by the names of PHP.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "BTreeMap<String, u32>", into = "BTreeMap<&'static str, u32>")]
pub struct PhpMore([Option<u32>; COUNT]);

impl PhpMore {
    /// Nothing chosen.
    pub const fn empty() -> Self {
        Self([None; COUNT])
    }

    /// Whether nobody chose anything.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Every value of the list, with the choice for it.
    pub fn all(self) -> impl Iterator<Item = (&'static MoreSetting, Option<u32>)> {
        MORE.iter().zip(self.0)
    }

    pub(super) fn valid(self) -> bool {
        self.all()
            .all(|(setting, chosen)| chosen.is_none_or(|value| setting.takes(value)))
    }

    pub(super) fn directives(self) -> String {
        self.all()
            .filter_map(|(setting, chosen)| setting.directive(chosen?))
            .collect()
    }

    /// After how many requests a process starts fresh.
    pub fn max_requests(self) -> u32 {
        self.all()
            .find(|(setting, _)| setting.ini == MAX_REQUESTS)
            .map_or(0, |(setting, chosen)| chosen.unwrap_or(setting.usual))
    }
}

impl TryFrom<BTreeMap<String, u32>> for PhpMore {
    type Error = ValidationError;

    fn try_from(chosen: BTreeMap<String, u32>) -> Result<Self, ValidationError> {
        let mut more = Self::default();
        for (ini, value) in chosen {
            let at = MORE
                .iter()
                .position(|setting| setting.ini == ini)
                .ok_or(ValidationError::PhpSettings)?;
            more.0[at] = Some(value);
        }
        Ok(more)
    }
}

impl From<PhpMore> for BTreeMap<&'static str, u32> {
    fn from(more: PhpMore) -> Self {
        more.all()
            .filter_map(|(setting, chosen)| Some((setting.ini, chosen?)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn more(text: &str) -> PhpMore {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn the_list_can_be_chosen_from() {
        for setting in &MORE {
            let MoreSetting { ini, name, about, .. } = setting;
            assert!(setting.takes(setting.usual), "{ini}");
            assert!(setting.from_off.is_none_or(|first| setting.takes(first)), "{ini}");
            assert!(
                setting.least < setting.most && !setting.takes(setting.most + 1),
                "{ini}"
            );
            assert!(!name.is_empty() && about.ends_with('.'), "{ini}");
            assert!(!setting.switch || (setting.least, setting.most) == (0, 1), "{ini}");
        }
    }

    #[test]
    fn each_has_its_own_line() {
        let all = more(
            r#"{"default_socket_timeout":120,"max_file_uploads":50,"request_terminate_timeout":300,"pm.max_requests":500,
                "output_buffering":8,"pcre.backtrack_limit":5000000,"allow_url_fopen":0,"zend.exception_ignore_args":0}"#,
        );
        assert!(all.valid());
        assert_eq!(all.max_requests(), 500);
        assert_eq!(
            all.directives(),
            "php_value[default_socket_timeout] = 120\nphp_value[max_file_uploads] = 50\n\
             request_terminate_timeout = 300\nphp_value[output_buffering] = 8192\n\
             php_value[pcre.backtrack_limit] = 5000000\nphp_admin_value[allow_url_fopen] = 0\n\
             php_value[zend.exception_ignore_args] = 0\n"
        );
        let none = PhpMore::default();
        assert_eq!((none.max_requests(), none.directives().as_str()), (1000, ""));
        assert_eq!(
            serde_json::to_string(&more(r#"{"output_buffering":0}"#)).unwrap(),
            r#"{"output_buffering":0}"#
        );
    }

    #[test]
    fn nothing_else_gets_in() {
        for text in [
            r#"{"error_log":1}"#,
            r#"{"open_basedir":0}"#,
            r#"{"opcache.jit":1}"#,
            r#"{"max_file_uploads":"9"}"#,
            r#"{"max_file_uploads":-1}"#,
        ] {
            assert!(serde_json::from_str::<PhpMore>(text).is_err(), "{text}");
        }
        for text in [
            r#"{"max_file_uploads":0}"#,
            r#"{"max_file_uploads":501}"#,
            r#"{"request_terminate_timeout":29}"#,
            r#"{"allow_url_fopen":2}"#,
        ] {
            assert!(!more(text).valid(), "{text}");
        }
    }
}
