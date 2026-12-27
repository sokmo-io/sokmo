//! What Composer and Node.js have in common: when a build looks for a newer version, and how it asks the
//! address where the program is published.

use serde::{Deserialize, Serialize};

/// A build is never further behind the newest version than this.
const LOOK_AFTER: u64 = 24 * 60 * 60;
/// After a look that failed. Many builds in an hour then lose the time only once.
const TRY_AFTER: u64 = 60 * 60;

/// How long the requests may take, in seconds.
pub struct Patience {
    pub tries: &'static str,
    /// For the list of versions and for the SHA-256, which are both tiny.
    pub text: &'static str,
    pub program: &'static str,
}

/// The last time that a build looked for a newer version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
    pub at: u64,
    pub worked: bool,
}

/// Whether a build looks now. `damaged`: the version that should build cannot.
pub fn looks(last: Option<Look>, now: u64, chosen: bool, damaged: bool) -> bool {
    if chosen && !damaged {
        return false;
    }
    last.is_none_or(|Look { at, worked }| {
        let pause = if worked { LOOK_AFTER } else { TRY_AFTER };
        // The clock was set back when the last look is still to come.
        (worked && damaged) || at > now || now - at >= pause
    })
}

pub fn request(patience: &Patience, seconds: &'static str) -> [&'static str; 15] {
    [
        "--disable",
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--retry",
        patience.tries,
        "--connect-timeout",
        "15",
        "--max-time",
        seconds,
    ]
}
