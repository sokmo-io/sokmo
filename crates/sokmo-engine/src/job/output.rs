//! What a job prints, as far as a person sees it: a few short lines, whatever the program does.

use serde::{Deserialize, Serialize};

/// The most lines of [`JobOutput`]. PHP with its extensions takes about 50.
pub const MAX_OUTPUT_LINES: usize = 100;

/// The longest line of [`JobOutput`], in characters. All of them are ASCII.
pub const MAX_OUTPUT_LINE: usize = 160;

/// The last lines a program printed. It never grows beyond [`MAX_OUTPUT_LINES`] short lines, so a
/// status stays small whatever the program prints.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct JobOutput {
    /// How many lines came before these and are gone.
    pub before: u32,
    /// The lines, the newest last.
    pub lines: Vec<String>,
}

impl JobOutput {
    /// Whether nothing was printed.
    pub fn is_empty(&self) -> bool {
        self.before == 0 && self.lines.is_empty()
    }

    /// Adds a line, without colours and control characters. Returns `false` for an empty line and one
    /// that is there already: apt says some things once for the download and again for the work.
    pub fn push(&mut self, line: &str) -> bool {
        let line = plain_line(line);
        if line.is_empty() || self.lines.contains(&line) {
            return false;
        }
        if self.lines.len() >= MAX_OUTPUT_LINES {
            self.lines.remove(0);
            self.before = self.before.saturating_add(1);
        }
        self.lines.push(line);
        true
    }

    /// The lines after the first `seen`, and how many there were by now, to ask with the next time.
    /// The limits hold here too, whatever the server sent.
    pub fn after(&self, seen: u32) -> (Vec<String>, u32) {
        let count = u32::try_from(self.lines.len()).unwrap_or(u32::MAX);
        let skip = usize::try_from(seen.saturating_sub(self.before)).unwrap_or(usize::MAX);
        let skip = skip.max(self.lines.len().saturating_sub(MAX_OUTPUT_LINES));
        let lines = self.lines.iter().skip(skip).map(|line| plain_line(line)).collect();
        (lines, self.before.saturating_add(count).max(seen))
    }
}

/// A line as a person reads it: without escape sequences and control characters, in ASCII, so nothing
/// in it can hide or turn text around, and at most [`MAX_OUTPUT_LINE`] long.
pub fn plain_line(line: &str) -> String {
    let mut plain = without_escapes(line, |char| if matches!(char, ' '..='~') { char } else { '?' });
    // Every character is one byte now.
    if plain.len() > MAX_OUTPUT_LINE {
        plain.truncate(MAX_OUTPUT_LINE - 3);
        plain.push_str("...");
    }
    plain
}

/// The same for the log of a build, which can be in any language: only what hides or turns text around is
/// replaced, and nothing is cut.
pub fn readable_line(line: &str) -> String {
    without_escapes(line, |char| match char {
        '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' => '?',
        char => char,
    })
}

fn without_escapes(line: &str, keep: impl Fn(char) -> char) -> String {
    let mut plain = String::new();
    let mut rest = line.chars();
    while let Some(char) = rest.next() {
        match char {
            '\u{1b}' => match rest.next() {
                // Colours and moves of the cursor end with a letter or one of a few signs.
                Some('[') => {
                    rest.by_ref().find(|char| ('@'..='~').contains(char));
                }
                // A title or a link ends with a bell or with `ESC \`.
                Some(']') => {
                    let mut before = ' ';
                    for char in rest.by_ref() {
                        if char == '\u{7}' || (before == '\u{1b}' && char == '\\') {
                            break;
                        }
                        before = char;
                    }
                }
                _ => {}
            },
            '\t' => plain.push(' '),
            char if char.is_control() => {}
            char => plain.push(keep(char)),
        }
    }
    plain.truncate(plain.trim_end().len());
    plain
}
