//! Keeping a site's secrets out of logs.
//!
//! An app can print its own configuration, and a failing command can echo a connection string, so
//! every line Sokmo stores or hands to an agent passes through [`Redactor::redact`] first. It
//! replaces the values of the site's `.env` that could be secret: every Secret key's value, except a
//! short list of keys that only pick a driver or a mode. Config values are readable in the panel
//! anyway, so they stay. A password inside any URL value is always replaced.
//!
//! This is the one place that knows in which forms a value can appear: as the file has it, as the app
//! reads it, and as JSON or an address writes it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;

use crate::actions::environments::unquote;
use crate::models::{Deployment, Site};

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

/// What a value with `${KEY}` in it may become. A value itself has at most 4,096 letters.
const MAX_EXPANDED: usize = 8 * 1024;

/// All forms of all secrets together. A `.env` of 100 KB stays far below it, and one that does not is
/// still hidden as it is written.
const MAX_FORMS: usize = 4 * 1024 * 1024;

impl Redactor {
    /// A redactor for what the site's `.env` has now, what it had, and what it gets next: the app may
    /// still use an old value, and its log keeps the lines from before.
    pub fn for_site(site: &Site) -> Self {
        Found::of(site).into_redactor()
    }

    /// The same for the log of a deploy, which can repeat the site's own commands. Only who may change those
    /// reads them.
    pub fn for_deploy(site: &Site, deployment: &Deployment) -> Self {
        let mut found = Found::of(site);
        if let Some(own) = &deployment.build_commands {
            let own = [&own.install, &own.before_live, &own.after_live];
            let lines = own.into_iter().flatten().flat_map(|command| command.lines());
            found.secrets.extend(lines.map(|line| line.trim().to_owned()));
        }
        found.into_redactor()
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
        let mut found = Found::default();
        found.read(environment, config);
        found.into_redactor()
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

/// The secrets of one or more `.env` texts, before their other forms.
#[derive(Default)]
struct Found {
    secrets: Vec<String>,
    /// Of `DATABASE_URL`. They are hidden also when they are short.
    passwords: Vec<String>,
    /// What the lines so far say, for a value that is made of others.
    known: HashMap<String, String>,
}

impl Found {
    fn of(site: &Site) -> Self {
        let text = |saved: &Option<laravel::crypt::Encrypted<String>>| saved.as_deref().cloned().unwrap_or_default();
        let config = &site.environment_config_keys;
        let environment = text(&site.environment);
        let mut found = Found::default();
        found.read(&environment, config);
        found.read(&text(&site.environment_before), config);
        found.read(&format!("DATABASE_URL={}", text(&site.pending_database_url)), config);

        // An old line can name a key that is still there.
        let mut old = Found {
            known: std::mem::take(&mut found.known),
            ..Found::default()
        };
        old.read(&text(&site.environment_retired), &[]);
        // What people can read in the panel now needs no hiding.
        let shown: HashSet<String> = readable(&environment, config).collect();
        old.secrets.retain(|secret| !shown.contains(secret));
        found.secrets.extend(old.secrets);
        found.passwords.extend(old.passwords);
        if let Some(sign_in) = site.composer_auth.as_deref() {
            found.secrets.extend(sokmo_engine::build::secrets(sign_in));
        }
        found
    }

    fn read(&mut self, environment: &str, config: &[String]) {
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
            let database = key == "DATABASE_URL";
            let hidden = database || !(PLAIN_KEYS.contains(&key) || config.iter().any(|name| name == key));
            let read = Reading::of(raw, &self.known);
            // With nothing of its own, the other key decides whether it is a secret.
            let expanded = read.expanded.iter().filter(|_| !read.only_refers);
            let mut values = vec![unquote(raw), raw.trim_matches('"').to_owned(), read.literal.clone()];
            values.extend(expanded.cloned());

            for value in &values {
                // A connection string's password also shows up on its own, such as in an error message.
                if let Ok(url) = url::Url::parse(value)
                    && let Some(password) = url.password()
                {
                    let passwords = if database {
                        &mut self.passwords
                    } else {
                        &mut self.secrets
                    };
                    passwords.push(password.to_owned());
                    passwords.extend(urlencoding_decode(password));
                }
                // A log prints a value of several lines one line at a time.
                if hidden && value.contains('\n') {
                    self.secrets.extend(value.lines().map(|line| line.trim().to_owned()));
                }
                // `base64:...` keys appear without their prefix too.
                self.secrets.extend(value.strip_prefix("base64:").map(str::to_owned));
            }
            if hidden {
                self.secrets.extend(values);
            }
            self.known.insert(key.to_owned(), read.expanded.unwrap_or(read.literal));
        }
    }

    fn into_redactor(self) -> Redactor {
        let mut secrets = self.secrets;
        secrets.retain(|secret| secret.len() >= MIN_SECRET_LEN);
        secrets.extend(self.passwords.into_iter().filter(|password| !password.is_empty()));
        secrets.sort();
        secrets.dedup();
        let mut room = MAX_FORMS.saturating_sub(secrets.iter().map(String::len).sum());
        let mut forms = Vec::new();
        for secret in &secrets {
            for form in other_forms(secret).into_iter().filter(|form| form != secret) {
                let Some(left) = room.checked_sub(form.len()) else {
                    break;
                };
                room = left;
                forms.push(form);
            }
        }
        secrets.append(&mut forms);
        Redactor::hiding(secrets)
    }
}

/// What a loader of `.env` makes of the text after the `=`.
struct Reading {
    /// Without its quotes and without a comment behind it.
    literal: String,
    /// With the values of the keys that it names, when it names one.
    expanded: Option<String>,
    /// It is made of other keys and nothing else.
    only_refers: bool,
}

impl Reading {
    fn of(raw: &str, known: &HashMap<String, String>) -> Self {
        let quote = raw.chars().next().filter(|first| matches!(first, '"' | '\'' | '`'));
        let end = quote.and_then(|quote| {
            let mut escaped = false;
            raw.char_indices().skip(1).find_map(|(at, letter)| {
                let ends = letter == quote && !escaped;
                escaped = quote == '"' && letter == '\\' && !escaped;
                ends.then_some(at)
            })
        });
        let (literal, text) = match (quote, end) {
            (Some('"'), Some(end)) => (unquote(&raw[..=end]), &raw[1..end]),
            // Everything in these stays as it is.
            (Some(_), Some(end)) => {
                return Self {
                    literal: raw[1..end].to_owned(),
                    expanded: None,
                    only_refers: false,
                };
            }
            _ => {
                let text = raw.split_once(" #").map_or(raw, |(value, _)| value.trim_end());
                (text.to_owned(), text)
            }
        };
        let (expanded, only_refers) = expand(text, end.is_some(), known).unzip();
        Self {
            literal,
            expanded,
            only_refers: only_refers.unwrap_or_default(),
        }
    }
}

/// `text` with the values of the keys it names as `${KEY}` or `$KEY`, and whether that is all there is.
/// `None` when it names no key from above.
fn expand(text: &str, escapes: bool, known: &HashMap<String, String>) -> Option<(String, bool)> {
    let mut value = String::new();
    let (mut refers, mut own) = (false, false);
    let mut rest = text;
    while let Some(letter) = rest.chars().next() {
        let after = &rest[letter.len_utf8()..];
        if letter == '$' {
            let (name, next) = match after.strip_prefix('{').and_then(|inner| inner.split_once('}')) {
                Some(found) => found,
                None => {
                    let part = |c: char| c.is_ascii_alphanumeric() || c == '_';
                    after.split_at(after.find(|c| !part(c)).unwrap_or(after.len()))
                }
            };
            if let Some(found) = known.get(name) {
                if value.len() + found.len() > MAX_EXPANDED {
                    return None;
                }
                value.push_str(found);
                refers = true;
                rest = next;
                continue;
            }
        }
        own = true;
        if letter == '\\' && escapes {
            let escaped = after.chars().next().map_or(0, char::len_utf8);
            value.push_str(&unquote(&format!("\"{letter}{}\"", &after[..escaped])));
            rest = &after[escaped..];
        } else {
            value.push(letter);
            rest = after;
        }
    }
    refers.then_some((value, !own))
}

/// The values that people can read in the panel.
fn readable<'a>(environment: &'a str, config: &'a [String]) -> impl Iterator<Item = String> + 'a {
    environment.lines().filter_map(|line| {
        let (key, value) = line.split_once('=')?;
        config
            .iter()
            .any(|name| name == key.trim())
            .then(|| unquote(value.trim()))
    })
}

/// Whether the redactor has to know this line of a `.env` after it is gone. A Config value was readable,
/// except the password in an address.
pub fn worth_hiding(line: &str, config: &[String]) -> bool {
    Redactor::for_environment_with_config(line, config) != Redactor::default()
}

/// How JSON and addresses write a secret. Most secrets look the same there.
fn other_forms(secret: &str) -> Vec<String> {
    let json = serde_json::Value::from(secret).to_string();
    let json = json[1..json.len() - 1].to_owned();
    let slashes = json.replace('/', "\\/");
    // PHP writes other letters as numbers, and Go the three that HTML knows.
    let numbers = |text: &str, chosen: fn(char) -> bool| {
        let mut written = String::with_capacity(text.len());
        for letter in text.chars() {
            if chosen(letter) {
                for unit in letter.encode_utf16(&mut [0; 2]) {
                    written.push_str(&format!("\\u{unit:04x}"));
                }
            } else {
                written.push(letter);
            }
        }
        written
    };
    let address = |plain: &str, space: &str, lower: bool| {
        let mut written = String::with_capacity(secret.len());
        for byte in secret.bytes() {
            match byte {
                _ if byte.is_ascii_alphanumeric() || plain.as_bytes().contains(&byte) => written.push(byte.into()),
                b' ' => written.push_str(space),
                _ if lower => written.push_str(&format!("%{byte:02x}")),
                _ => written.push_str(&format!("%{byte:02X}")),
            }
        }
        written
    };
    let mut forms = vec![
        numbers(&json, |letter| !letter.is_ascii()),
        numbers(&slashes, |letter| !letter.is_ascii()),
        numbers(&json, |letter| matches!(letter, '<' | '>' | '&')),
        json,
        slashes,
    ];
    for lower in [false, true] {
        for space in ["%20", "+"] {
            forms.push(address("-_.~", space, lower));
            // What JavaScript leaves alone.
            forms.push(address("-_.~!'()*", space, lower));
        }
    }
    forms.sort();
    forms.dedup();
    forms
}

/// Finds secrets that run on from the end of one line into the next: a program can write its output in
/// pieces, and the journal makes each piece a line.
///
/// Each letter is looked at once for each secret that it can belong to, however the lines are cut.
pub struct Seams {
    secrets: Vec<Pattern>,
    /// For each byte, the secrets that start with it.
    starting: Vec<Vec<usize>>,
    longest: usize,
    tails: HashMap<String, Tail>,
    clock: u64,
}

/// How many programs of one log are remembered. The pieces of a secret come right after each other, so
/// it only has to be more than write in the same moment.
const MOST_PROCESSES: usize = 64;

struct Pattern {
    bytes: Vec<u8>,
    /// For each number of letters that fit: how many still fit when the next one does not.
    back: Vec<u16>,
}

/// The last lines of one process, joined. Places count from its first letter.
#[derive(Default)]
struct Tail {
    /// The end of what was read, for a secret that becomes known later.
    text: Vec<u8>,
    end: u64,
    /// The ID of each line that a secret can still reach, and where it starts.
    lines: VecDeque<(u64, u64)>,
    /// How many letters of each secret the text ends with, and which have any.
    fits: Vec<u16>,
    begun: Vec<usize>,
    /// What belongs to a secret, in the part that a secret can still reach.
    hidden: VecDeque<Range<u64>>,
    used: u64,
}

/// What the next line of a process shows.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Seam {
    /// The parts of lines that belong to a secret, by line ID. Each letter comes once.
    pub hide: Vec<(u64, Range<usize>)>,
    /// The first line of a possible secret that the end of this line may begin.
    pub open_from: Option<u64>,
}

/// A line that ends with fewer letters of a secret than this says nothing about it.
const TELLING_START: usize = 3;

impl Pattern {
    fn new(secret: &str) -> Self {
        let bytes = secret.as_bytes().to_vec();
        let mut back = vec![0; bytes.len()];
        let mut fits = 0usize;
        for at in 1..bytes.len() {
            while fits > 0 && bytes[at] != bytes[fits] {
                fits = usize::from(back[fits - 1]);
            }
            fits += usize::from(bytes[at] == bytes[fits]);
            back[at] = fits as u16;
        }
        Self { bytes, back }
    }

    /// How many letters fit after `byte`, when `fits` did before it.
    fn after(&self, mut fits: usize, byte: u8) -> usize {
        if fits == self.bytes.len() {
            fits = self.back[fits - 1].into();
        }
        while fits > 0 && self.bytes[fits] != byte {
            fits = self.back[fits - 1].into();
        }
        fits + usize::from(self.bytes[fits] == byte)
    }
}

impl Seams {
    pub fn new(redactor: &Redactor) -> Self {
        let mut seams = Self {
            secrets: Vec::new(),
            starting: Vec::new(),
            longest: 0,
            tails: HashMap::new(),
            clock: 0,
        };
        seams.look_for(redactor);
        seams
    }

    /// The secrets changed. One that began before that is still found.
    pub fn look_for(&mut self, redactor: &Redactor) {
        let whole = |secret: &&String| {
            (MIN_SECRET_LEN..=usize::from(u16::MAX)).contains(&secret.len()) && !secret.contains('\n')
        };
        self.secrets = redactor
            .secrets
            .iter()
            .filter(whole)
            .map(|secret| Pattern::new(secret))
            .collect();
        self.longest = self.secrets.iter().map(|secret| secret.bytes.len()).max().unwrap_or(0);
        self.starting = vec![Vec::new(); 256];
        for (at, secret) in self.secrets.iter().enumerate() {
            self.starting[usize::from(secret.bytes[0])].push(at);
        }
        for tail in self.tails.values_mut() {
            tail.fits = vec![0; self.secrets.len()];
            tail.begun.clear();
            for byte in std::mem::take(&mut tail.text) {
                tail.read(byte, &self.secrets, &self.starting);
                tail.text.push(byte);
            }
        }
    }

    pub fn next(&mut self, process: &str, id: u64, line: &str) -> Seam {
        self.clock += 1;
        if !self.tails.contains_key(process) {
            if self.tails.len() >= MOST_PROCESSES
                && let Some(oldest) = self.tails.iter().min_by_key(|(_, tail)| tail.used)
            {
                let oldest = oldest.0.clone();
                self.tails.remove(&oldest);
            }
            let tail = Tail {
                fits: vec![0; self.secrets.len()],
                ..Tail::default()
            };
            self.tails.insert(process.to_owned(), tail);
        }
        let tail = self.tails.get_mut(process).expect("it was just added");
        tail.used = self.clock;

        let mut found = Seam::default();
        if !line.is_empty() {
            tail.lines.push_back((id, tail.end));
        }
        for byte in line.bytes() {
            let secret = tail.read(byte, &self.secrets, &self.starting);
            tail.end += 1;
            if secret > 0 {
                tail.hide(secret, &mut found.hide);
            }
        }
        let open = tail.begun.iter().map(|secret| usize::from(tail.fits[*secret])).max();
        if let Some(open) = open.filter(|open| *open >= TELLING_START) {
            found.open_from = tail.line_at(tail.end - open as u64).map(|line| tail.lines[line].0);
        }
        tail.text.extend_from_slice(line.as_bytes());
        tail.forget(self.longest);
        found
    }
}

impl Tail {
    /// Takes the next byte and returns the length of the longest secret that ends with it.
    fn read(&mut self, byte: u8, secrets: &[Pattern], starting: &[Vec<usize>]) -> usize {
        let mut ended = 0;
        let fits = &mut self.fits;
        self.begun.retain(|&secret| {
            let now = secrets[secret].after(fits[secret].into(), byte);
            let length = secrets[secret].bytes.len();
            if now == length {
                ended = ended.max(length);
                // The end of a secret can be the start of the next one.
                fits[secret] = secrets[secret].back[length - 1];
            } else {
                fits[secret] = now as u16;
            }
            fits[secret] > 0
        });
        for &secret in &starting[usize::from(byte)] {
            if self.fits[secret] == 0 {
                self.fits[secret] = 1;
                self.begun.push(secret);
            }
        }
        ended
    }

    /// Notes that the last `length` letters are a secret, and adds what was not hidden before.
    fn hide(&mut self, length: usize, parts: &mut Vec<(u64, Range<usize>)>) {
        let start = self.end - length as u64;
        let (mut from, mut open_to) = (start, self.end);
        while let Some(last) = self.hidden.pop_back_if(|last| last.end >= start) {
            self.add_parts(last.end..open_to, parts);
            open_to = last.start.max(start);
            from = from.min(last.start);
        }
        self.add_parts(start..open_to, parts);
        self.hidden.push_back(from..self.end);
    }

    fn add_parts(&self, secret: Range<u64>, parts: &mut Vec<(u64, Range<usize>)>) {
        if secret.is_empty() {
            return;
        }
        let first = self.line_at(secret.start).unwrap_or(0);
        for (at, &(id, start)) in self.lines.iter().enumerate().skip(first) {
            if start >= secret.end {
                break;
            }
            let end = self.lines.get(at + 1).map_or(self.end, |next| next.1);
            let part = secret.start.max(start) - start..secret.end.min(end) - start;
            let part = part.start as usize..part.end as usize;
            match parts.last_mut() {
                Some((last, before)) if *last == id && before.end == part.start => before.end = part.end,
                _ => parts.push((id, part)),
            }
        }
    }

    fn line_at(&self, place: u64) -> Option<usize> {
        self.lines.partition_point(|line| line.1 <= place).checked_sub(1)
    }

    /// Drops what no secret can reach any more.
    fn forget(&mut self, longest: usize) {
        let reach = self.end.saturating_sub(longest as u64);
        while self.lines.get(1).is_some_and(|next| next.1 <= reach) {
            self.lines.pop_front();
        }
        while self.hidden.pop_front_if(|part| part.end < reach).is_some() {}
        // Not at each line, so that short lines do not move the text again and again.
        if self.text.len() > 2 * longest + 1024 {
            self.text.drain(..self.text.len() - longest);
        }
    }
}

/// `line` without the parts that [`Seams`] found.
pub fn hide(line: &str, mut parts: Vec<Range<usize>>) -> String {
    parts.sort_by_key(|part| part.start);
    let mut shown = String::with_capacity(line.len());
    let mut at = None;
    for part in parts {
        if at.is_none_or(|at| part.start > at) {
            shown.push_str(&line[at.unwrap_or(0)..part.start]);
            shown.push_str(REDACTED);
        }
        at = at.max(Some(part.end));
    }
    shown.push_str(&line[at.unwrap_or(0)..]);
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
        let mut seams = Seams::new(&redactor);
        let mut next = |process, id, line| seams.next(process, id, line);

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
        let mut seams = Seams::new(&redactor);
        let first = "🐈🐈 ключ-от";
        assert_eq!(seams.next("web", 1, first).open_from, Some(1));
        let end = seams.next("web", 2, "-сейфа🐈");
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

    /// What the redactor leaves of a line with these words.
    fn shown(environment: &str, words: &[&str]) -> String {
        Redactor::for_environment(environment).redact(&words.join(" | "))
    }

    #[test]
    fn a_value_is_hidden_as_the_app_reads_it() {
        for written in [
            "'pa$$ not-real'",
            "\"pa$$ not-real\"",
            "`pa$$ not-real`",
            "'pa$$ not-real' # note",
        ] {
            assert_eq!(
                shown(&format!("TOKEN={written}"), &["pa$$ not-real"]),
                "[redacted]",
                "{written}"
            );
        }
        assert_eq!(shown("TOKEN=not-real-1 # the old one", &["not-real-1"]), "[redacted]");
        let url = "postgres://shop:pa%2Fss@db.example.com/shop";
        assert_eq!(
            shown(&format!("DATABASE_URL='{url}'"), &[url, "pa%2Fss", "pa/ss"]),
            "[redacted] | [redacted] | [redacted]"
        );
    }

    #[test]
    fn a_value_made_of_others_is_hidden_but_not_the_others() {
        let environment = "APP_NAME=Orders\nVITE_NAME=\"${APP_NAME}\"\nPART=not-real\n\
             TOKEN=\"${APP_NAME}-${PART}-7\"\nPLAIN=$PART-8\nWHOLE='${PART}-9'\nESCAPED=\"\\${PART}-0\"";
        assert_eq!(
            shown(
                environment,
                &["Orders", "Orders-not-real-7", "not-real-8", "${PART}-9", "${PART}-0"]
            ),
            "Orders | [redacted] | [redacted] | [redacted] | [redacted]"
        );
        // One that would grow without an end is left out, and the rest still works.
        let mut grows = format!("K0={}\n", "x".repeat(4000));
        for n in 1..40 {
            grows.push_str(&format!("K{n}=\"${{K{0}}}-${{K{0}}}\"\n", n - 1));
        }
        assert_eq!(shown(&format!("{grows}LAST=not-real"), &["not-real"]), "[redacted]");
    }

    #[test]
    fn json_and_addresses_do_not_show_a_secret() {
        let secret = "no/t \"re+al\" é<&>";
        let php = r#"no\/t \"re+al\" \u00e9<&>"#;
        let go = r#"no/t \"re+al\" é\u003c\u0026\u003e"#;
        let json = serde_json::Value::from(secret).to_string();
        let addresses = [
            "no%2Ft%20%22re%2Bal%22%20%C3%A9%3C%26%3E",
            "no%2Ft+%22re%2Bal%22+%C3%A9%3C%26%3E",
            "no%2ft%20%22re%2bal%22%20%c3%a9%3c%26%3e",
        ];
        let environment = format!("TOKEN='{secret}'");
        for form in [php, go, json.trim_matches('"')].iter().chain(&addresses) {
            assert_eq!(shown(&environment, &[form]), "[redacted]", "{form}");
        }
    }

    #[test]
    fn letters_of_a_secret_are_found_once_however_the_lines_are_cut() {
        // Secrets that lie in each other, over each other and against each other.
        let secrets = ["abcabcabd", "abcabd-x", "cabcab", "zzzzzz"];
        let environment: String = secrets.iter().enumerate().map(|(n, s)| format!("K{n}={s}\n")).collect();
        let redactor = Redactor::for_environment(&environment);
        let text = "zabcabcabd-xabcabcabczzzzzzzabcab";
        let belongs = |at: usize| {
            (0..text.len()).any(|start| {
                let starts = |secret: &&&str| text[start..].starts_with(**secret) && start <= at;
                secrets.iter().filter(starts).any(|secret| at < start + secret.len())
            })
        };
        let expected: Vec<bool> = (0..text.len()).map(belongs).collect();
        let mut seams = Seams::new(&redactor);
        let parts = seams.next("web", 0, text).hide.into_iter().map(|part| part.1).collect();
        assert_eq!(hide(text, parts), "z[redacted]ab[redacted]c[redacted]abcab");
        for size in 1..text.len() {
            let mut seams = Seams::new(&redactor);
            let mut hidden = vec![false; text.len()];
            for (n, start) in (0..text.len()).step_by(size).enumerate() {
                let line = &text[start..(start + size).min(text.len())];
                // An empty line in between changes nothing.
                for (id, line) in [(2 * n, line), (2 * n + 1, "")] {
                    for (id, part) in seams.next("web", id as u64, line).hide {
                        for at in part {
                            let at = id as usize / 2 * size + at;
                            assert!(!std::mem::replace(&mut hidden[at], true), "{at} came twice");
                        }
                    }
                }
            }
            assert_eq!(hidden, expected, "in pieces of {size}");
        }
    }

    #[test]
    fn a_secret_that_becomes_known_in_the_middle_is_found() {
        let mut seams = Seams::new(&Redactor::default());
        seams.next("web", 1, "key not-a-");
        seams.look_for(&Redactor::for_environment("TOKEN=not-a-real-one"));
        assert_eq!(seams.next("web", 2, "real-one").hide, [(1, 4..10), (2, 0..8)]);
    }

    /// Counts, not times: what is kept does not grow with the number of lines or programs.
    #[test]
    fn what_is_remembered_has_an_end() {
        let mut seams = Seams::new(&Redactor::for_environment("TOKEN=not-real"));
        for id in 0..5_000 {
            let line = ["", "n", "ordinary line", "not"][id as usize % 4];
            seams.next("web", id, line);
            seams.next(&format!("program {id}"), id, "x");
        }
        assert!(seams.tails.len() <= MOST_PROCESSES);
        let tail = &seams.tails["web"];
        assert!(tail.lines.len() <= 9 && tail.hidden.len() <= 9 && tail.text.len() < 1100);
    }
}
