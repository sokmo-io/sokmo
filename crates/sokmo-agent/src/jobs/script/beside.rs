//! What a copy that stays needs to know of its backup. Its events come in switched off, because the live
//! database has the same ones and runs them.

use super::quoted;

/// How an event begins after its account was taken away.
const EVENT: &[u8] = b"/*!50106 CREATE*/ /*!50117 */ /*!50106 EVENT ";
const COMPLETION: &[u8] = b" ON COMPLETION ";
/// The longer one first.
const STATES: [&[u8]; 4] = [b"ENABLE", b"DISABLE ON SLAVE", b"DISABLE ON REPLICA", b"DISABLE"];

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// The names of the events that were on.
    pub events_on: Vec<String>,
    /// An event had a form that nobody knows, and may be on.
    pub unread_event: bool,
    /// In MariaDB, a column takes its default from a sequence.
    pub sequence: bool,
    /// The bytes of the longest line so far. A row stands on one.
    pub longest: usize,
}

impl Found {
    /// Writes `DISABLE` in the place of the state of an event.
    pub(super) fn switch_off(&mut self, line: &mut Vec<u8>) {
        match state(line) {
            Some((name, at, state)) => {
                line.splice(at..at + state.len(), *b"DISABLE");
                if state == b"ENABLE" {
                    self.events_on.push(name);
                }
            }
            None => self.unread_event = true,
        }
    }

    /// Looks at a line outside a block. Only one of a column begins like this.
    pub(super) fn look(&mut self, line: &[u8]) {
        self.sequence |= line.starts_with(b"  `") && find(line, b" DEFAULT nextval(").is_some();
    }
}

fn find(line: &[u8], what: &[u8]) -> Option<usize> {
    line.windows(what.len()).position(|part| part == what)
}

/// The name of an event, where its state begins, and the state. The server writes all in front of the body
/// itself and in one order, so the state is the first thing after `ON COMPLETION`.
fn state(line: &[u8]) -> Option<(String, usize, &'static [u8])> {
    let event = line.strip_prefix(EVENT)?;
    let end = quoted(event)?;
    let name = std::str::from_utf8(&event[1..end - 1]).ok()?.replace("``", "`");
    let rest = &event[end..];
    let rest = &rest[find(rest, COMPLETION)? + COMPLETION.len()..];
    let rest = rest.strip_prefix(b"NOT ").unwrap_or(rest).strip_prefix(b"PRESERVE ")?;
    let state = STATES
        .into_iter()
        .find(|state| rest.strip_prefix(*state).is_some_and(|after| after.starts_with(b" ")))?;
    Some((name, line.len() - rest.len(), state))
}

#[cfg(test)]
mod tests;
