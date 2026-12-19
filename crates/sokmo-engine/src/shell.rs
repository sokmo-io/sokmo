//! Shell quoting for values placed in remote commands.

/// Quotes a value as one POSIX shell word.
///
/// The value is wrapped in single quotes, and each single quote inside it becomes `'\''`. Inside
/// single quotes the shell expands nothing, so `$`, backticks, `;` and newlines stay literal.
/// Values are also validated before they get here; quoting is the second line of defence.
pub fn quote(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('\'');
    for c in value.chars() {
        if c == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(c);
        }
    }
    quoted.push('\'');
    quoted
}

#[cfg(test)]
mod tests {
    use super::quote;

    #[test]
    fn quotes_plain_and_hostile_values() {
        assert_eq!(quote("abc"), "'abc'");
        assert_eq!(quote(""), "''");
        assert_eq!(quote("it's"), "'it'\\''s'");
        assert_eq!(quote("$(id); `id`"), "'$(id); `id`'");
    }

    #[tokio::test]
    async fn round_trips_through_a_real_shell() {
        let hostile = ["it's", "$(echo pwned)", "a\nb", "`id`", "x; echo pwned", "'\"\\", "-n"];
        for value in hostile {
            let script = format!("printf '%s' {}", quote(value));
            let output = tokio::process::Command::new("sh").arg("-c").arg(&script).output().await;
            let output = output.unwrap_or_else(|e| panic!("sh failed: {e}"));
            assert_eq!(String::from_utf8_lossy(&output.stdout), value);
        }
    }
}
