//! What the loader of a `.env` file makes of its lines.

use std::collections::{BTreeSet, HashMap, HashSet};

use sokmo_engine::build::frontend::MAX_VALUES_SIZE;

use crate::actions::environments::unquote;
use crate::models::{Runtime, environment_key};

/// What a value with `${KEY}` in it may become: as much as all values of one build of a frontend. A value itself has at
/// most 4,096 letters.
const MAX_EXPANDED: usize = MAX_VALUES_SIZE;

fn unbraced_name(after: &str, go: bool) -> &str {
    let part = |c: char| {
        if go {
            c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'
        } else {
            c.is_alphanumeric()
        }
    };
    &after[..after.find(|c| !part(c)).unwrap_or(after.len())]
}

// phpdotenv 5.6.2 and 5.6.3 look for =" even after #. 5.7.0, 5.8.0 and 5.8.1 stop looking at #.
// All count unescaped double quotes across the whole line, even inside single quotes.
pub(crate) fn php_multiline(raw: &str) -> bool {
    if !raw.contains("=\"") {
        return false;
    }
    let mut escaped = false;
    let mut quotes = 0;
    for c in raw.chars() {
        if c == '"' && !escaped {
            quotes += 1;
        }
        escaped = c == '\\' && !escaped;
    }
    quotes < 2
}

/// How to put a decoded value on one line. Only a braced name ends at the same place in every loader.
pub(crate) fn written(value: &str, expand: bool) -> String {
    let reference = |at| expand && starts_with_reference(&value[at..]);
    let bare = !value.starts_with('`')
        && !value.char_indices().any(|(at, letter)| {
            letter.is_whitespace() || matches!(letter, '#' | '\'' | '"' | '\\') || (letter == '$' && !reference(at))
        });
    if bare {
        return value.to_owned();
    }
    let mut written = String::with_capacity(value.len() + 2);
    written.push('"');
    for (at, letter) in value.char_indices() {
        match letter {
            '\n' => written.push_str("\\n"),
            '$' if reference(at) => written.push('$'),
            '"' | '\\' | '$' => written.extend(['\\', letter]),
            _ => written.push(letter),
        }
    }
    written.push('"');
    written
}

fn starts_with_reference(text: &str) -> bool {
    text.strip_prefix("${")
        .and_then(|rest| rest.split_once('}'))
        .is_some_and(|(name, _)| {
            name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
}

/// A pair of single quotes asks the loader to take the inside literally. Double quotes are part of the input.
pub(crate) fn quote(value: &str) -> String {
    match single_quoted(value) {
        // The loaders of Rust and Go take its last quote for an escaped one.
        Some(inside) if inside.ends_with('\\') => written(inside, false),
        Some(_) => value.to_owned(),
        None => written(value, true),
    }
}

pub(crate) fn single_quoted(value: &str) -> Option<&str> {
    value
        .strip_prefix('\'')?
        .strip_suffix('\'')
        .filter(|inner| !inner.contains('\''))
}

pub(crate) fn for_php(line: String) -> String {
    match single_quoted(&line) {
        Some(literal) if php_multiline(&line) => written(literal, false),
        _ => line,
    }
}

/// The same value for Laravel for Go, which takes the `\` before a closing quote for an escape and then refuses the
/// whole file, and drops a `"` there. No form of such a value is right for every loader. `None` when Go reads none.
pub(crate) fn for_go(value: &str, written: String) -> Option<String> {
    if !written.ends_with(r#"\\""#) && !written.ends_with(r#"\"""#) {
        return Some(written);
    }
    let bare = value.trim_start() == value
        && !value.starts_with(['\'', '"'])
        && !value.contains(['#', '\n'])
        && !written.contains(r"\$");
    let single = !value.ends_with('\\') && !value.contains(['\'', '\n']) && !value.contains("${");
    if bare {
        Some(value.to_owned())
    } else {
        single.then(|| format!("'{value}'"))
    }
}

pub(crate) fn literal_reference(raw: &str, value: &str) -> bool {
    value.contains("${") && written(value, false) == raw && written(value, true) != raw
}

/// What somebody types to get this line again. A `${NAME}` that is no reference shows the quotes that keep it so.
pub(crate) fn shown(raw: &str) -> String {
    let value = unquote(raw);
    if !value.contains('\'') && literal_reference(raw, &value) {
        format!("'{value}'")
    } else {
        value
    }
}

/// Whether a bare text was written for the loader: with a `\` that it takes off, or with the `$NAME` of a key above.
/// Laravel for PHP knows neither. A text that the loader cuts or refuses is none.
pub(crate) fn is_for_loader(raw: &str, runtime: Runtime, above: impl Fn(&str) -> bool) -> bool {
    let go = runtime == Runtime::Go;
    if runtime == Runtime::Php || raw.starts_with(['\'', '"']) {
        return false;
    }
    let mut found = false;
    let mut rest = raw;
    while let Some(at) = rest.find(['\\', '$', '\'', '"']) {
        let here = &rest[at..];
        let (mark, after) = here.split_at(1);
        let escapes = if go { &['$'][..] } else { &['\\', '\'', '"', '$', 'n'] };
        rest = after;
        match mark {
            "\\" if after.starts_with(escapes) => {
                found = true;
                rest = &after[1..];
            }
            "$" if !starts_with_reference(here) => {
                let name = unbraced_name(after, go);
                if above(name) {
                    found = true;
                } else if !go || !name.is_empty() {
                    return false;
                }
            }
            "$" => {}
            _ if go => {}
            _ => return false,
        }
    }
    found
}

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
    fn laravel_for_go_gets_a_form_that_it_reads_or_none() {
        for (value, line) in [
            (r"C:\dir", Some(r#""C:\\dir""#)),
            (r"a\", Some(r"a\")),
            (r"my pa\", Some(r"my pa\")),
            (r"${DIR}\", Some(r"${DIR}\")),
            (r#"it's "x""#, Some(r#"it's "x""#)),
            (r#""quoted""#, Some(r#"'"quoted"'"#)),
            (r##"#a""##, Some(r##"'#a"'"##)),
            (r#"pa$x""#, Some(r#"'pa$x"'"#)),
            (r#" a""#, Some(r#"' a"'"#)),
            (r"pa$x\", None),
            (r"a # b\", None),
            (r"'a\", None),
            (r#"'a""#, None),
            (r#"$5 ${DIR}""#, None),
            ("{\n\"", None),
        ] {
            assert_eq!(for_go(value, written(value, true)).as_deref(), line, "{value}");
        }
    }

    #[test]
    fn only_a_text_that_the_loader_reads_as_another_whole_one_is_for_it() {
        for (raw, rust, go) in [
            (r"pa\$word", true, true),
            (r"\${NAME}", true, true),
            ("x$NAME/y", true, true),
            ("$MY_HOST", false, true),
            (r"a\\b", true, false),
            (r"my\'s", true, false),
            (r"a\nb", true, false),
            // They need the repair, or mean what they say.
            ("pa$word", false, false),
            (r"\$5 or $6", false, false),
            (r"\$5 or $x", false, true),
            (r"\$a\", false, true),
            (r"\$it's", false, true),
            ("${NAME}", false, false),
            ("$OTHER", false, false),
            ("plain", false, false),
            (r"'pa\$word'", false, false),
        ] {
            let read = |runtime| is_for_loader(raw, runtime, |name| ["NAME", "MY_HOST"].contains(&name));
            assert_eq!(
                (read(Runtime::Rust), read(Runtime::Go), read(Runtime::Php)),
                (rust, go, false),
                "{raw}"
            );
        }
    }

    #[test]
    fn a_name_that_is_no_reference_shows_its_quotes() {
        assert_eq!(shown(r#""\${NAME}""#), "'${NAME}'");
        for (raw, text) in [
            ("${NAME}", "${NAME}"),
            (r#""a ${NAME}""#, "a ${NAME}"),
            (r#""pa\$word""#, "pa$word"),
            (r#""my pa$s""#, "my pa$s"),
            (r#""it's \${NAME}""#, "it's ${NAME}"),
        ] {
            assert_eq!(shown(raw), text);
        }
    }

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
    fn duplicate_keys_for_a_build_keep_the_selected_lines_dependencies() {
        let known = read("A=one\nB=two\nVITE_TITLE=${A}\nVITE_TITLE=${B}\n");
        assert_eq!(known["VITE_TITLE"].made_of, BTreeSet::from(["B".to_owned()]));
        assert_eq!(known["VITE_TITLE"].value, known["B"].value);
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
