/// One line of text that somebody outside the team wrote, such as a commit message: without signs that
/// hide or turn text around, and cut to `most` letters.
pub fn one_line(text: &str, most: usize) -> String {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("");
    let clean: String = line
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| {
            !c.is_control()
                && !matches!(c,
                    '\u{61C}' | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
        })
        .collect();
    let clean = clean.trim();
    if clean.chars().count() <= most {
        return clean.to_owned();
    }
    let cut: String = clean.chars().take(most - 1).collect();
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use super::one_line;

    #[test]
    fn takes_the_first_line_and_drops_signs_that_deceive() {
        assert_eq!(one_line("\n  Ship\tgift cards \r\n\nMore", 40), "Ship gift cards");
        assert_eq!(one_line("a\u{202E}b\u{200B}c\u{7}d\u{1b}[31m", 40), "abcd[31m");
        assert_eq!(one_line("ééééé", 4), "ééé…");
        assert_eq!(one_line("", 4), "");
    }
}
