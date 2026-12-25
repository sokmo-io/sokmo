//! Keeping a site's secrets out of logs.
//!
//! An app can print its own configuration, and a failing command can echo a connection string, so
//! every line Sokmo stores or hands to an agent passes through [`Redactor::redact`] first. It
//! replaces the values of the site's `.env` that could be secret: every Secret key's value, except a
//! short list of keys that only pick a driver or a mode. Config values are readable in the panel
//! anyway, so they stay. A password inside any URL value is always replaced.

use std::collections::HashMap;
use std::ops::Range;

use crate::actions::environments::unquote;
use crate::models::Site;

const REDACTED: &str = "[redacted]";

/// Values shorter than this are left alone: they are words like `true` or `stderr`, and replacing
/// them would blank out ordinary output.
const MIN_SECRET_LEN: usize = 6;

/// Keys whose values are settings, not secrets.
const PLAIN_KEYS: &[&str] = &[
    "APP_NAME",
    "APP_ENV",
    "APP_DEBUG",
    "APP_URL",
    "APP_LOCALE",
    "APP_TIMEZONE",
    "LOG_CHANNEL",
    "LOG_LEVEL",
    "DB_CONNECTION",
    "CACHE_STORE",
    "QUEUE_CONNECTION",
    "SESSION_DRIVER",
    "SESSION_LIFETIME",
    "BROADCAST_CONNECTION",
    "FILESYSTEM_DISK",
    "MAIL_MAILER",
    "MAIL_FROM_NAME",
    "MAIL_FROM_ADDRESS",
    "SERVER_SHUTDOWN_TIMEOUT",
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Redactor {
    secrets: Vec<String>,
}

impl Redactor {
    /// A redactor for the site's current `.env`.
    pub fn for_site(site: &Site) -> Self {
        Self::for_environment_with_config(
            site.environment.as_deref().map(String::as_str).unwrap_or_default(),
            &site.environment_config_keys,
        )
    }

    /// A redactor for a log in which several sites can appear.
    pub fn for_sites(sites: &[Site]) -> Self {
        let secrets = sites.iter().flat_map(|site| Self::for_site(site).secrets).collect();
        Self::hiding(secrets)
    }

    pub fn for_environment(environment: &str) -> Self {
        Self::for_environment_with_config(environment, &[])
    }

    pub fn for_environment_with_config(environment: &str, config: &[String]) -> Self {
        let mut secrets = Vec::new();
        let mut database_passwords = Vec::new();

        for line in environment.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.trim_start_matches("export ").split_once('=') else {
                continue;
            };
            let key = key.trim();
            let raw = value.trim();
            let value = unquote(raw);
            let readable = PLAIN_KEYS.contains(&key) || config.iter().any(|name| name == key);
            if !readable || key == "DATABASE_URL" {
                secrets.push(value.clone());
                if raw != value {
                    secrets.push(raw.trim_matches('"').to_owned());
                }
            }

            // A connection string's password also shows up on its own, such as in an error message.
            if let Ok(url) = url::Url::parse(&value)
                && let Some(password) = url.password()
            {
                let values = if key == "DATABASE_URL" {
                    &mut database_passwords
                } else {
                    &mut secrets
                };
                values.push(password.to_owned());
                if let Ok(decoded) = urlencoding_decode(password) {
                    values.push(decoded);
                }
            }
            // A log prints a value of several lines one line at a time.
            if (!readable || key == "DATABASE_URL") && value.contains('\n') {
                secrets.extend(value.lines().map(|line| line.trim().to_owned()));
            }
            // `base64:...` keys appear without their prefix too.
            if let Some(key) = value.strip_prefix("base64:") {
                secrets.push(key.to_owned());
            }
        }

        secrets.retain(|secret| secret.len() >= MIN_SECRET_LEN);
        secrets.extend(database_passwords.into_iter().filter(|password| !password.is_empty()));
        Self::hiding(secrets)
    }

    fn hiding(mut secrets: Vec<String>) -> Self {
        // Longer secrets first, so a secret that contains another is replaced whole.
        secrets.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        secrets.dedup();

        Self { secrets }
    }

    pub fn redact(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for secret in &self.secrets {
            if text.contains(secret.as_str()) {
                // A short value like "a" must not repeatedly expand previous redactions.
                text = if REDACTED.contains(secret) {
                    text.split(REDACTED)
                        .map(|part| part.replace(secret, REDACTED))
                        .collect::<Vec<_>>()
                        .join(REDACTED)
                } else {
                    text.replace(secret, REDACTED)
                };
            }
        }
        text
    }
}

/// Finds secrets that run on from the end of one line into the next: a program can write its output in
/// pieces, and the journal makes each piece a line.
#[derive(Default)]
pub struct Seams {
    tails: HashMap<String, Tail>,
}

/// The last lines of one process, joined.
#[derive(Default)]
struct Tail {
    text: String,
    /// The ID of each line in `text` and where it starts there.
    lines: Vec<(u64, usize)>,
}

/// What the next line of a process shows.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Seam {
    /// The parts of lines that belong to a secret in several pieces, by line ID.
    pub hide: Vec<(u64, Range<usize>)>,
    /// The first line of a possible secret that the end of this line may begin.
    pub open_from: Option<u64>,
}

/// A line that ends with fewer letters of a secret than this says nothing about it.
const TELLING_START: usize = 3;

impl Seams {
    pub fn next(&mut self, process: &str, id: u64, line: &str, redactor: &Redactor) -> Seam {
        if !self.tails.contains_key(process) {
            self.tails.insert(process.to_owned(), Tail::default());
        }
        let tail = self.tails.get_mut(process).expect("it was just added");
        let secrets = || {
            let whole = |secret: &&String| secret.len() >= MIN_SECRET_LEN && !secret.contains('\n');
            redactor.secrets.iter().filter(whole)
        };
        let seam = tail.text.len();
        tail.lines.push((id, seam));
        tail.text.push_str(line);

        let mut found = Seam::default();
        let mut open = 0;
        for secret in secrets() {
            let from = tail.text.floor_char_boundary(seam.saturating_sub(secret.len() - 1));
            let to = tail
                .text
                .ceil_char_boundary((seam + secret.len() - 1).min(tail.text.len()));
            for (at, _) in tail.text[from..to].match_indices(secret.as_str()) {
                found.hide.extend(tail.parts(from + at..from + at + secret.len()));
            }
            let text = tail.text.as_bytes();
            let starts = (TELLING_START..secret.len()).rev();
            open = open.max(
                starts
                    .take_while(|length| *length > open)
                    .find(|length| text.ends_with(&secret.as_bytes()[..*length]))
                    .unwrap_or(0),
            );
        }
        if open > 0 {
            let start = tail.text.len() - open;
            found.open_from = tail.lines.iter().rfind(|(_, at)| *at <= start).map(|(id, _)| *id);
        }
        tail.forget(secrets().map(String::len).max().unwrap_or(0));
        found
    }
}

impl Tail {
    fn parts(&self, secret: Range<usize>) -> Vec<(u64, Range<usize>)> {
        let ends = self.lines.iter().skip(1).map(|(_, start)| *start);
        self.lines
            .iter()
            .zip(ends.chain([self.text.len()]))
            .filter_map(|((id, start), end)| {
                let part = secret.start.max(*start)..secret.end.min(end);
                (!part.is_empty()).then(|| (*id, part.start - start..part.end - start))
            })
            .collect()
    }

    /// Drops the lines that no secret can reach any more.
    fn forget(&mut self, longest: usize) {
        while let [_, (_, next), ..] = self.lines[..]
            && self.text.len() - next >= longest
        {
            self.text.drain(..next);
            self.lines.remove(0);
            for (_, start) in &mut self.lines {
                *start -= next;
            }
        }
    }
}

/// `line` without the parts that [`Seams`] found.
pub fn hide(line: &str, mut parts: Vec<Range<usize>>) -> String {
    parts.sort_by_key(|part| part.start);
    let mut shown = String::with_capacity(line.len());
    let mut at = 0;
    for part in parts {
        if part.start >= at {
            shown.push_str(&line[at..part.start]);
            shown.push_str(REDACTED);
        }
        at = at.max(part.end);
    }
    shown.push_str(&line[at..]);
    shown
}

pub(crate) fn urlencoding_decode(value: &str) -> Result<String, std::string::FromUtf8Error> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let Some(hex) = value.get(index + 1..index + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            decoded.push(byte);
            index += 3;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_redaction_preserves_the_marker() {
        let redactor = Redactor::for_environment("TOKEN=apple-pie-123\nOTHER=banana-split-9");
        assert_eq!(
            redactor.redact(&redactor.redact("apple-pie-123 banana-split-9")),
            "[redacted] [redacted]"
        );
    }

    #[test]
    fn a_secret_in_pieces_is_found_across_lines_of_the_same_process() {
        let redactor = Redactor::for_environment("TOKEN=abcdef-123456");
        let mut seams = Seams::default();
        let mut next = |process, id, line| seams.next(process, id, line, &redactor);

        assert_eq!(next("web", 1, "ordinary"), Seam::default());
        assert_eq!(next("web", 2, "key abcdef").open_from, Some(2));
        // Another process writes in between.
        assert_eq!(next("worker", 3, "-123456"), Seam::default());
        let middle = next("web", 4, "-12");
        assert_eq!((middle.hide.as_slice(), middle.open_from), (&[][..], Some(2)));
        let end = next("web", 5, "3456 done");
        assert_eq!(end.hide, [(2, 4..10), (4, 0..3), (5, 0..4)]);
        assert_eq!(end.open_from, None);

        assert_eq!(hide("key abcdef", vec![end.hide[0].1.clone()]), "key [redacted]");
        assert_eq!(hide("3456 done", vec![end.hide[2].1.clone()]), "[redacted] done");
        assert_eq!(hide("abcdef", vec![2..4, 0..3]), "[redacted]ef");
    }

    #[test]
    fn a_seam_never_splits_a_letter() {
        let redactor = Redactor::for_environment("TOKEN=ключ-от-сейфа");
        let mut seams = Seams::default();
        let first = "🐈🐈 ключ-от";
        assert_eq!(seams.next("web", 1, first, &redactor).open_from, Some(1));
        let end = seams.next("web", 2, "-сейфа🐈", &redactor);
        assert_eq!(hide(first, vec![end.hide[0].1.clone()]), "🐈🐈 [redacted]");
        assert_eq!(hide("-сейфа🐈", vec![end.hide[1].1.clone()]), "[redacted]🐈");
    }

    #[test]
    fn hides_secrets_but_not_settings_or_short_words() {
        let redactor = Redactor::for_environment(
            "APP_ENV=production\nAPP_KEY=base64:c2VjcmV0LWtleS1ieXRlcw==\n\
             DATABASE_URL=postgres://shop:pa%2Fss-w0rd@127.0.0.1:5432/shop\n\
             STRIPE_SECRET=\"sk_live_123456\"\nDEBUG_FLAG=on\n# COMMENT=ignored-value\n",
        );

        let line = "env: production key=base64:c2VjcmV0LWtleS1ieXRlcw== \
                    url=postgres://shop:pa%2Fss-w0rd@127.0.0.1:5432/shop pw=pa/ss-w0rd stripe=sk_live_123456 on";

        assert_eq!(
            redactor.redact(line),
            "env: production key=[redacted] url=[redacted] pw=[redacted] stripe=[redacted] on"
        );
        assert_eq!(redactor.redact("ignored-value"), "ignored-value");
    }

    #[test]
    fn the_password_is_hidden_in_an_address_that_leads_to_a_socket() {
        for address in ["127.0.0.1:5432/shop", "%2Fvar%2Frun%2Fpostgresql/shop"] {
            let url = format!("postgres://shop:pa%2Fss-w0rd@{address}?host=/var/run/postgresql");
            for written in [url.clone(), format!("\"{url}\"")] {
                let redactor = Redactor::for_environment(&format!("DATABASE_URL={written}\n"));
                assert_eq!(
                    redactor.redact(&format!("{url} pa/ss-w0rd pa%2Fss-w0rd")),
                    "[redacted] [redacted] [redacted]"
                );
            }
        }
    }

    #[test]
    fn config_values_stay_readable_but_url_passwords_never_do() {
        let config = vec!["BUCKET".to_owned(), "CACHE_URL".to_owned()];
        let redactor = Redactor::for_environment_with_config(
            "BUCKET=orders-export-eu\nCACHE_URL=redis://cache:hunter2-long@10.0.0.5:6379\nTOKEN=tok_9876543",
            &config,
        );
        assert_eq!(
            redactor.redact("bucket=orders-export-eu pw=hunter2-long token=tok_9876543"),
            "bucket=orders-export-eu pw=[redacted] token=[redacted]"
        );
    }
}
