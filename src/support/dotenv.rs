//! What the loader of a `.env` file makes of its lines.

use std::collections::HashMap;

use crate::actions::environments::unquote;
use crate::models::environment_key;

/// What a value with `${KEY}` in it may become. A value itself has at most 4,096 letters.
const MAX_EXPANDED: usize = 8 * 1024;

/// How a value names another key.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Names {
    /// Only `${KEY}`, as Laravel for PHP reads it.
    InBraces,
    /// `$KEY` too, as other loaders do.
    Both,
}

/// Every key with the value that Laravel for PHP reads. The last line of a key counts, and `${KEY}` is the value from
/// above. A name that is not there stays as it is written.
pub fn read(environment: &str) -> HashMap<String, String> {
    let mut known = HashMap::new();
    for line in environment.lines() {
        let Some((key, (_, raw))) = environment_key(line).zip(line.split_once('=')) else {
            continue;
        };
        let read = Reading::of(raw.trim(), &known, Names::InBraces);
        known.insert(key.to_owned(), read.expanded.unwrap_or(read.literal));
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
}

impl Reading {
    pub fn of(raw: &str, known: &HashMap<String, String>, names: Names) -> Self {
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
        let (expanded, only_refers) = expand(text, end.is_some(), known, names).unzip();
        Self {
            literal,
            expanded,
            only_refers: only_refers.unwrap_or_default(),
        }
    }
}

/// `text` with the values of the keys it names, and whether that is all there is.
/// `None` when it names no key from above.
fn expand(text: &str, escapes: bool, known: &HashMap<String, String>, names: Names) -> Option<(String, bool)> {
    let mut value = String::new();
    let (mut refers, mut own) = (false, false);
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
            assert_eq!(known.get(key).map(String::as_str), Some(value), "{key}");
        }
        assert!(!known.contains_key("VITE_OFF"));
    }

    #[test]
    fn a_value_that_grows_without_end_stays_small() {
        let mut text = format!("A0={}\n", "x".repeat(4000));
        for step in 1..40 {
            text.push_str(&format!("A{step}=${{A{0}}}${{A{0}}}\n", step - 1));
        }
        assert!(read(&text).values().all(|value| value.len() <= MAX_EXPANDED));
    }
}
