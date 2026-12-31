//! What an SSH error means. The alert and the page of the server both ask here, and each has its own words for it.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionProblem {
    /// The server showed another host key than the one Sokmo trusts, or Sokmo trusts none.
    HostKey,
    /// The server answers and does not take Sokmo's key.
    KeyRefused,
    /// Something at that address refuses the port.
    Refused,
    /// Nothing answered.
    Silent,
    Unknown,
}

impl ConnectionProblem {
    /// Reads the words of ssh or of the engine, also those that an older version saved.
    pub fn of(error: &str) -> Self {
        let error = error.to_ascii_lowercase();
        let has = |parts: &[&str]| parts.iter().any(|part| error.contains(part));
        // "no matching host key type" comes before any key is shown, and "connect to host" before the sign-in.
        if has(&[
            "ssh host key",
            "host key verification failed",
            "host key is known for",
            "host identification has changed",
        ]) {
            Self::HostKey
        } else if (has(&["permission denied"]) && has(&["publickey"])) || has(&["too many authentication failures"]) {
            // A file that the panel may not read says "Permission denied" too, without the ways to sign in.
            Self::KeyRefused
        } else if has(&["connection refused"]) {
            Self::Refused
        } else if has(&["timed out", "timeout", "no route", "unreachable"]) {
            Self::Silent
        } else {
            Self::Unknown
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ConnectionProblem;

    #[test]
    fn only_a_refused_key_counts_as_refused() {
        for error in [
            "Permission denied (publickey).",
            "sokmo@203.0.113.10: Permission denied (publickey).",
            "Received disconnect from 203.0.113.10 port 22:2: Too many authentication failures",
        ] {
            assert_eq!(ConnectionProblem::of(error), ConnectionProblem::KeyRefused, "{error}");
        }
        for error in [
            "ssh: connect to host 203.0.113.10 port 22: Connection refused",
            "ssh: connect to host 203.0.113.10 port 22: Connection timed out",
            "SECURITY: the SSH host key of 203.0.113.10 is not the one Sokmo trusts",
            "Host key verification failed.",
            "Permission denied (os error 13)",
            "",
        ] {
            assert_ne!(ConnectionProblem::of(error), ConnectionProblem::KeyRefused, "{error}");
        }
    }
}
