//! What the loader of a `.env` file makes of its lines.

use std::collections::{BTreeSet, HashMap, HashSet};

use sokmo_engine::build::frontend::MAX_VALUES_SIZE;

use crate::actions::environments::unquote;
use crate::models::environment_key;

/// What a value with `${KEY}` in it may become: as much as all values of one build of a frontend. A value itself has at
/// most 4,096 letters.
const MAX_EXPANDED: usize = MAX_VALUES_SIZE;

/// How a value names another key.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Names {
    /// Only `${KEY}`, as Laravel for PHP reads it.
    InBraces,
    /// `$KEY` too, as other loaders do.
    Both,
}

/// What the lines above say about a key.
pub enum Above<'a> {
    Value(&'a str),
    TooLong,
}

/// The last line of a key.
pub struct Line {
    /// `None` when it is longer than anything takes.
    pub value: Option<String>,
    /// The keys that its value changes with, also through another one. A name that nobody has counts too.
    pub made_of: BTreeSet<String>,
}

/// Every key as Laravel for PHP reads it. The last line of a key counts, and `${KEY}` is the value from above. A name
/// that is not there stays as it is written.
pub fn read(environment: &str) -> HashMap<String, Line> {
    let all: HashSet<&str> = environment.lines().filter_map(environment_key).collect();
    let mut known: HashMap<String, Line> = HashMap::new();
    for line in environment.lines() {
        let Some((key, (_, raw))) = environment_key(line).zip(line.split_once('=')) else {
            continue;
        };
        let above = |name: &str| {
            let line = known.get(name)?;
            Some(line.value.as_deref().map_or(Above::TooLong, Above::Value))
        };
        let read = Reading::of(raw.trim(), above, Names::InBraces);
        let mut made_of = BTreeSet::new();
        for name in read.names {
            match known.get(&name) {
                Some(line) => made_of.extend(line.made_of.iter().cloned()),
                // It stands further down, so its value never gets here.
                None if all.contains(name.as_str()) => continue,
                None => {}
            }
            made_of.insert(name);
        }
        let value = (!read.too_long).then(|| read.expanded.unwrap_or(read.literal));
        known.insert(key.to_owned(), Line { value, made_of });
    }
    known
}

/// What a loader of `.env` makes of the text after the `=`.
pub struct Reading {
    /// Without its quotes and without a comment behind it.
    pub literal: String,
    /// With the values of the keys that it names, when it names one.
    pub expanded: Option<String>,
    /// It is made of other keys and nothing else.
    pub only_refers: bool,
    /// With the values of the keys that it names, it has more than [`MAX_EXPANDED`]. Then `expanded` is `None`.
    pub too_long: bool,
    /// The keys that it names, also the ones that are not there.
    names: Vec<String>,
}

impl Reading {
    /// `above` knows the keys of the lines before.
    pub fn of<'a>(raw: &str, above: impl Fn(&str) -> Option<Above<'a>>, names: Names) -> Self {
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
                    too_long: false,
                    names: Vec::new(),
                };
            }
            _ => {
                let text = raw.split_once(" #").map_or(raw, |(value, _)| value.trim_end());
                (text.to_owned(), text)
            }
        };
        let Expansion {
            value,
            refers,
            own,
            too_long,
            names,
        } = expand(text, end.is_some(), above, names);
        Self {
            literal,
            expanded: (refers && !too_long).then_some(value),
            only_refers: refers && !own && !too_long,
            too_long,
            names,
        }
    }
}

#[derive(Default)]
struct Expansion {
    value: String,
    /// It names a key from above.
    refers: bool,
    /// It has something beside the keys that it names.
    own: bool,
    too_long: bool,
    names: Vec<String>,
}

/// `text` with the values of the keys it names.
fn expand<'a>(text: &str, escapes: bool, above: impl Fn(&str) -> Option<Above<'a>>, names: Names) -> Expansion {
    let mut made = Expansion::default();
    let mut rest = text;
    while let Some(letter) = rest.chars().next() {
        let after = &rest[letter.len_utf8()..];
        if letter == '$' {
            let (name, next) = match after.strip_prefix('{').and_then(|inner| inner.split_once('}')) {
                Some(found) => found,
                None if names == Names::InBraces => ("", after),
                None => {
                    let part = |c: char| c.is_ascii_alphanumeric() || c == '_';
                    after.split_at(after.find(|c| !part(c)).unwrap_or(after.len()))
                }
            };
            if !name.is_empty() {
                made.names.push(name.to_owned());
            }
            if let Some(found) = above(name) {
                made.refers = true;
                match found {
                    Above::Value(value) if made.value.len() + value.len() <= MAX_EXPANDED => made.value.push_str(value),
                    // The rest is still read for the keys that it names.
                    _ => made.too_long = true,
                }
                rest = next;
                continue;
            }
        }
        made.own = true;
        if letter == '\\' && escapes {
            let escaped = after.chars().next().map_or(0, char::len_utf8);
            made.value
                .push_str(&unquote(&format!("\"{letter}{}\"", &after[..escaped])));
            rest = &after[escaped..];
        } else {
            made.value.push(letter);
            rest = after;
        }
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_what_the_app_reads() {
        let known = read(
            "APP_NAME=\"My Shop\"\nREVERB_APP_KEY=abc # from the page\n# VITE_OFF=1\nVITE_APP_NAME=\"${APP_NAME}\"\n\
             VITE_KEY=${REVERB_APP_KEY}\nVITE_BOTH=\"${APP_NAME}: ${REVERB_APP_KEY}\"\nVITE_RAW='${APP_NAME}'\n\
             VITE_LATER=${BELOW}\nBELOW=x\nVITE_PRICE=\"$5 or $APP_NAME\"\nVITE_ESCAPED=\"\\${APP_NAME}\"\n\
             VITE_TWICE=1\nVITE_TWICE=2\nVITE_EMPTY=\nVITE_OPEN=${APP_NAME",
        );
        for (key, value) in [
            ("VITE_APP_NAME", "My Shop"),
            ("VITE_KEY", "abc"),
            ("VITE_BOTH", "My Shop: abc"),
            ("VITE_RAW", "${APP_NAME}"),
            ("VITE_LATER", "${BELOW}"),
            ("VITE_PRICE", "$5 or $APP_NAME"),
            ("VITE_ESCAPED", "${APP_NAME}"),
            ("VITE_TWICE", "2"),
            ("VITE_EMPTY", ""),
            ("VITE_OPEN", "${APP_NAME"),
        ] {
            assert_eq!(known[key].value.as_deref(), Some(value), "{key}");
        }
        assert!(!known.contains_key("VITE_OFF"));
    }

    #[test]
    fn a_value_that_grows_without_end_stays_small() {
        let mut text = format!("A0={}\n", "x".repeat(4000));
        for step in 1..40 {
            text.push_str(&format!("A{step}=${{A{0}}}${{A{0}}}\n", step - 1));
        }
        text.push_str("LAST=\"now ${A39}\"\n");
        let known = read(&text);
        // 4,000 letters, twice as many in each line.
        for (key, letters) in [
            ("A1", Some(8000)),
            ("A3", Some(32_000)),
            ("A4", None),
            ("A39", None),
            ("LAST", None),
        ] {
            assert_eq!(known[key].value.as_ref().map(String::len), letters, "{key}");
        }
    }

    #[test]
    fn a_value_is_made_of_every_key_that_changes_it() {
        let known = read(
            "SHORT=Shop\nAPP_NAME=\"My ${SHORT}\"\nVITE_BOTH=\"${APP_NAME} ${OLD}\"\nVITE_RAW='${SHORT}'\n\
             VITE_LATER=${BELOW}\nBELOW=x\nVITE_ESCAPED=\"\\${SHORT}\"",
        );
        let of = |key: &str| known[key].made_of.iter().map(String::as_str).collect::<Vec<_>>();
        // Somebody can have removed the last one just now.
        assert_eq!(of("VITE_BOTH"), ["APP_NAME", "OLD", "SHORT"]);
        for alone in ["SHORT", "VITE_RAW", "VITE_LATER", "VITE_ESCAPED"] {
            assert!(of(alone).is_empty(), "{alone}");
        }
    }
}
