//! Which `APP_KEY` a line of `.env` gives the app. Laravel PHP, Rust and Go have a loader each, and those do not
//! agree about every line. Only what all of them read alike counts as certain.

/// Never printed, because it can hold a key.
pub enum Given {
    Key(String),
    Nothing,
    /// The loaders differ, or the app would not start with it.
    Unsure,
}

/// The name in a line of `.env` and what stands behind its `=`, also after `export`. `None` for a comment.
pub fn assignment(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    let line = match line.strip_prefix("export") {
        Some(rest) if rest.starts_with([' ', '\t']) => rest.trim_start(),
        _ => line,
    };
    let (name, value) = line.split_once('=').filter(|_| !line.starts_with('#'))?;
    Some((name.trim_end(), value))
}

/// What stands behind `APP_KEY =`.
pub fn assigned(line: &str) -> Option<&str> {
    assignment(line)
        .filter(|(name, _)| *name == "APP_KEY")
        .map(|(_, value)| value)
}

/// A key has a letter or a number, as on the server.
pub fn is_key(text: &str) -> bool {
    text.bytes().any(|byte| byte.is_ascii_alphanumeric())
}

/// Reads what [`assigned`] found.
pub fn read(raw: &str) -> Given {
    let value = raw.trim_start();
    let quote = value.chars().next().filter(|first| matches!(first, '"' | '\''));
    let (text, rest) = match quote {
        Some(quote) => match value[1..].split_once(quote) {
            Some(parts) => parts,
            None => return Given::Unsure,
        },
        // Only a comment, and no value.
        None if value.starts_with('#') && value.len() < raw.len() => ("", raw),
        None => value.split_at(value.find(char::is_whitespace).unwrap_or(value.len())),
    };
    let comment = rest.starts_with(char::is_whitespace) && rest.trim_start().starts_with('#');
    if !comment && !rest.trim().is_empty() {
        return Given::Unsure;
    }
    let plain = |letter: char| match letter {
        '"' | '\'' | '`' | '$' | '\\' => false,
        ' ' | '#' => quote.is_some(),
        _ => letter.is_ascii_graphic(),
    };
    if !text.chars().all(plain) {
        Given::Unsure
    } else if is_key(text) {
        Given::Key(text.to_owned())
    } else {
        Given::Nothing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_gives_a_key_only_when_every_loader_reads_the_same_one() {
        for (line, given) in [
            ("APP_KEY=base64:aB3+/=", Some("base64:aB3+/=")),
            ("export APP_KEY=a1", Some("a1")),
            ("\t export\t APP_KEY = a1 ", Some("a1")),
            ("APP_KEY=a1 # b", Some("a1")),
            ("APP_KEY=a1\t#b", Some("a1")),
            ("APP_KEY=\"a1\" # b", Some("a1")),
            ("APP_KEY='a # 1'", Some("a # 1")),
            ("APP_KEY=", Some("")),
            ("APP_KEY=\"\"", Some("")),
            ("APP_KEY= # run key:generate", Some("")),
            ("APP_KEY=#a1", None),
            ("APP_KEY=a1#b", None),
            ("APP_KEY=\"a1\"#b", None),
            ("APP_KEY=\"a1\" b", None),
            ("APP_KEY=a1 b", None),
            ("APP_KEY=\"a1", None),
            ("APP_KEY=a1\"", None),
            ("APP_KEY=${A}", None),
            ("APP_KEY=\"a\\\"1\"", None),
            ("APP_KEY=a\\1", None),
            ("APP_KEY=ä1", None),
            ("APP_KEY=`a1`", None),
            ("exportAPP_KEY=a1", None),
            ("\"APP_KEY\"=a1", None),
            ("APP_KEY: a1", None),
            ("APP_KEY", None),
        ] {
            let read = match assigned(line).map(read) {
                Some(Given::Key(key)) => Some(key),
                Some(Given::Nothing) => Some(String::new()),
                Some(Given::Unsure) | None => None,
            };
            assert_eq!(read.as_deref(), given, "{line}");
        }
    }
}
