//! Why a name has no certificate yet: what the server knows about it, and which of the usual reasons it is.
//!
//! The texts come from a certificate authority, and a part of them from whoever answers under the name. So
//! they are data from outside, on the server and in the panel: short, in one line and without links.

use std::net::IpAddr;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::agent::HELPER;
use crate::job::readable_line;
use crate::target::validate_domain;
use crate::{RemoteCommand, ValidationError};

/// Knows [`why`].
pub const CERTIFICATES_AGENT: (u64, u64, u64) = (0, 17, 0);

/// Names in one question.
pub const MOST_NAMES: usize = 50;

/// Where `sokmo-certificates` beside Nginx writes a file for each name without a certificate. Only root writes
/// there, and everybody may read it.
pub const NGINX_STATE: &str = "/var/lib/sokmo-certificates/why";

/// No such file is longer.
pub const STATE_LIMIT: usize = 4 * 1024;

/// Room for the longest sentence of Let's Encrypt with a long name in it.
const TEXT_LIMIT: usize = 600;
const WORDS: &str = "urn:ietf:params:acme:error:";

/// Asks for a [`NoCertificate`] for each of these names that the server knows something about.
pub fn why(names: &[&str]) -> Result<RemoteCommand, ValidationError> {
    for name in names {
        validate_domain(name)?;
    }
    let names = &names[..names.len().min(MOST_NAMES)];
    Ok(RemoteCommand {
        key: "certificates.why".into(),
        script: format!("{HELPER} certificates why"),
        display: "Ask why names have no certificate".into(),
        stdin: Some(serde_json::to_vec(names).map_err(|_| ValidationError::Registration)?),
        timeout: Duration::from_secs(10),
    })
}

/// What a server knows about a name without a certificate.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoCertificate {
    /// The name.
    pub name: String,
    /// The server asked for itself under this name and got no answer, so it holds the next order back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_here: bool,
    /// Cloudflare answered in place of the server, with this status. Then `not_here` is true too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloudflare: Option<u16>,
    /// There is a certificate, and its last day is over.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub expired: bool,
    /// When it last asked for a certificate, in Unix seconds.
    #[serde(default)]
    pub tried: Option<i64>,
    /// When it asks again, at the latest.
    #[serde(default)]
    pub next: Option<i64>,
    /// It tried for so long that it has stopped. Then no further try comes by itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gave_up: bool,
    /// The authority's own word for the problem, such as `caa` (RFC 8555, section 6.7).
    #[serde(default)]
    pub problem: Option<String>,
    /// What the authority said, or the program that asked it.
    #[serde(default)]
    pub said: Option<String>,
    /// The authority, when it is not Let's Encrypt.
    #[serde(default)]
    pub authority: Option<String>,
}

impl NoCertificate {
    /// Reads a file of [`NGINX_STATE`]. `None` when it says nothing about the name.
    pub fn from_state(name: &str, text: &str) -> Option<Self> {
        if text.len() > STATE_LIMIT {
            return None;
        }
        let field = |key: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
                .filter(|value| !value.is_empty())
        };
        let time = |key| field(key).and_then(|value| value.parse().ok()).filter(|time| *time > 0);
        let here = field("here")?;
        let mut known = Self {
            name: name.to_owned(),
            not_here: here == "no",
            cloudflare: field("cloudflare")
                .and_then(|status| status.parse().ok())
                .filter(is_status),
            expired: field("expired") == Some("yes"),
            tried: time("tried"),
            next: time("next"),
            ..Self::default()
        };
        if known.tried.is_some() {
            known.problem = field("type").and_then(problem);
            known.said = field("said").map(safe_text).filter(|said| !said.is_empty());
            known.authority = field("by").and_then(authority);
        }
        Some(known)
    }

    /// Splits what Caddy logs for a problem: `HTTP 403 urn:ietf:params:acme:error:caa - CAA record …`.
    #[must_use]
    pub fn with_logged(mut self, error: &str, issuer: &str) -> Self {
        let (word, said) = match error.split_once(WORDS).map(|(_, rest)| rest) {
            Some(rest) => {
                let (word, said) = rest.split_once(" - ").unwrap_or((rest, ""));
                // The address of the order says nothing to a person.
                (
                    problem(word),
                    said.rsplit_once(", url: ").map_or(said, |(said, _)| said),
                )
            }
            None => (None, error),
        };
        self.problem = word;
        self.said = Some(safe_text(said)).filter(|said| !said.is_empty());
        self.authority = authority(issuer);
        self
    }

    /// The same, as if it came from a stranger. The panel does not trust what a server sends either.
    #[must_use]
    pub fn cleaned(mut self) -> Self {
        self.cloudflare = self.cloudflare.filter(is_status);
        self.problem = self.problem.as_deref().and_then(problem);
        self.said = self.said.as_deref().map(safe_text).filter(|said| !said.is_empty());
        self.authority = self
            .authority
            .as_deref()
            .map(|_| "The certificate authority".to_owned());
        self
    }

    /// Which of the usual reasons it is. `ours` knows the addresses of the server, and `cloudflare` those of
    /// Cloudflare while the name leads there.
    pub fn obstacle(&self, ours: impl Fn(IpAddr) -> bool, cloudflare: impl Fn(IpAddr) -> bool) -> Obstacle {
        // What the server sees now is newer than the last answer of the authority.
        let through = self
            .cloudflare
            .map(|status| Obstacle::Cloudflare { status: Some(status) });
        let Some(said) = self.said.as_deref() else {
            return match self.problem.as_deref() {
                Some("caa") => Obstacle::Caa { at: None },
                Some("serverInternal") => Obstacle::Away,
                _ => through.unwrap_or(match self.not_here && self.tried.is_none() {
                    true => Obstacle::NotHere,
                    false => Obstacle::Unknown,
                }),
            };
        };
        // What stands in quotes can be the answer of whoever is behind the name.
        let own = said.split('"').next().unwrap_or_default();
        let has = |words: &[&str]| words.iter().any(|word| own.contains(word));

        // certbot prints no word for an order that is refused at once. Only then the text decides alone.
        if matches!(self.problem.as_deref(), Some("rateLimited") | None) {
            let until = || until(said);
            if has(&["too many certificates"]) {
                return Obstacle::TooManyCertificates {
                    domain: quoted_name(said),
                    until: until(),
                };
            }
            if has(&["too many failed authorizations"]) {
                return Obstacle::TooManyFailures { until: until() };
            }
            if has(&["too many new orders", "too many new registrations"]) {
                return Obstacle::TooManyOrders { until: until() };
            }
            if has(&["Service busy"]) {
                return Obstacle::Away;
            }
        }
        if self.problem.as_deref() == Some("caa") || (self.problem.is_none() && has(&["prevents issuance"])) {
            let at = own
                .split_once("CAA record for ")
                .and_then(|(_, rest)| rest.split_whitespace().next())
                .filter(|name| validate_domain(name).is_ok());
            return Obstacle::Caa {
                at: at.map(str::to_owned),
            };
        }

        if let Some(through) = through {
            return through;
        }

        let address = asked_address(own);
        let visited = matches!(self.problem.as_deref(), Some("connection" | "unauthorized" | "tls"));
        if visited && let Some(address) = address.filter(|address| !ours(*address)) {
            return match cloudflare(address) {
                true => Obstacle::Cloudflare {
                    status: answered_status(own),
                },
                false => Obstacle::Elsewhere { address },
            };
        }
        match self.problem.as_deref() {
            // The rules for redirects, and an app that speaks something else on the port.
            Some("connection") if has(&["redirect", "Too many hops", "invalid host", "HTTP/2"]) => wrong_answer(own),
            Some("connection") => Obstacle::NoAnswer {
                port: match own.contains("http://") {
                    true => 80,
                    // Without a page it was the question on port 443, which only Caddy answers.
                    false => 443,
                },
                address,
            },
            Some("tls") => wrong_answer(own),
            Some("unauthorized")
                if has(&[
                    "Invalid response",
                    "key authorization",
                    "HTTP response body",
                    "ALPN",
                    "validation certificate",
                    "No certs presented",
                ]) =>
            {
                wrong_answer(own)
            }
            Some("dns") if has(&["NXDOMAIN", "no valid A records", "No valid IP addresses"]) => Obstacle::NoRecord,
            Some("dns") => Obstacle::DnsTrouble,
            Some("serverInternal") => Obstacle::Away,
            // The words of certbot and of Caddy when they do not reach the authority.
            None if has(&[
                "ConnectionError",
                "ConnectTimeout",
                "ReadTimeout",
                "Max retries exceeded",
                "SSLError",
                "performing request",
                "HTTP 50",
                "context deadline exceeded",
            ]) =>
            {
                Obstacle::Away
            }
            _ => Obstacle::Unknown,
        }
    }
}

/// A usual reason for a missing certificate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Obstacle {
    /// The server does not reach itself under the name, so it has not asked yet.
    NotHere,
    /// The DNS says which authorities may make certificates, and this one is not among them.
    Caa {
        /// The name that has the record.
        at: Option<String>,
    },
    /// The authority made too many for the domain in the last days.
    TooManyCertificates {
        /// As the authority counts, such as `example.com` for all names in it.
        domain: Option<String>,
        /// As RFC 3339.
        until: Option<String>,
    },
    /// Too many checks of the name failed in the last hour.
    TooManyFailures {
        /// As RFC 3339.
        until: Option<String>,
    },
    /// Too many orders from this server, for any names.
    TooManyOrders {
        /// As RFC 3339.
        until: Option<String>,
    },
    /// Cloudflare stands in front of the server and does not let the question through to it.
    Cloudflare {
        /// The HTTP status of its answer, when there was one.
        status: Option<u16>,
    },
    /// The authority was led to another server.
    Elsewhere {
        /// Where it came to.
        address: IpAddr,
    },
    /// Nothing answered the authority.
    NoAnswer {
        /// 80 or 443.
        port: u16,
        /// Where it asked.
        address: Option<IpAddr>,
    },
    /// Something answered, but not what the web server would.
    WrongAnswer {
        /// The HTTP status, when there was one.
        status: Option<u16>,
    },
    /// The authority finds no address for the name.
    NoRecord,
    /// The DNS of the domain gave the authority no good answer.
    DnsTrouble,
    /// The authority itself does not work, or the server does not reach it.
    Away,
    /// Something else. Then its own words are all there is.
    Unknown,
}

fn wrong_answer(said: &str) -> Obstacle {
    Obstacle::WrongAnswer {
        status: answered_status(said),
    }
}

/// `… Invalid response from http://…: 404`
fn answered_status(said: &str) -> Option<u16> {
    said.contains("Invalid response from")
        .then(|| said.rsplit_once(": ")?.1.trim_end_matches('.').parse().ok())
        .flatten()
        .filter(is_status)
}

fn is_status(status: &u16) -> bool {
    (100..600).contains(status)
}

/// `203.0.113.7: Fetching …`, maybe behind `During secondary validation: `.
fn asked_address(said: &str) -> Option<IpAddr> {
    said.split(": ").take(2).find_map(|part| part.parse().ok())
}

/// `too many certificates (50) already issued for "example.com" in the last …`
fn quoted_name(said: &str) -> Option<String> {
    let name = said.split('"').nth(1)?;
    validate_domain(name).ok().map(|()| name.to_owned())
}

/// `… retry after 2026-12-28 14:05:00 UTC …`
fn until(said: &str) -> Option<String> {
    let mut words = said.split_once("retry after ")?.1.split_whitespace();
    let (date, time, zone) = (words.next()?, words.next()?, words.next()?);
    let shaped = |text: &str, like: &str| {
        text.len() == like.len()
            && text.bytes().zip(like.bytes()).all(|(byte, like)| match like {
                b'0' => byte.is_ascii_digit(),
                _ => byte == like,
            })
    };
    (shaped(date, "0000-00-00") && shaped(time, "00:00:00") && zone.starts_with("UTC"))
        .then(|| format!("{date}T{time}Z"))
}

/// A word of the standard, such as `rateLimited`.
fn problem(word: &str) -> Option<String> {
    let word = word.trim();
    (!word.is_empty() && word.len() <= 40 && word.bytes().all(|byte| byte.is_ascii_alphanumeric()))
        .then(|| word.to_owned())
}

/// `None` for Let's Encrypt. `by` is its address, or Caddy's key for it, which begins with the host.
fn authority(by: &str) -> Option<String> {
    let host = by.strip_prefix("https://").unwrap_or(by);
    let rest = host.strip_prefix("acme-v02.api.letsencrypt.org");
    let known = rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '-']));
    (!known).then(|| "The certificate authority".to_owned())
}

/// One short line that nobody can press or that changes how the rest is read. Links lose where they lead, and
/// keep how they begin: that says which port was asked.
pub fn safe_text(text: &str) -> String {
    // Between two lines is a space, and not nothing.
    let line = readable_line(&text.replace(['\n', '\r', '\t'], " "));
    let words: Vec<_> = line.split_whitespace().map(without_link).collect();
    let line = words.join(" ");
    if line.len() <= TEXT_LIMIT {
        return line;
    }
    // Whole words, with room for the sign that something is missing.
    let room = TEXT_LIMIT - " …".len();
    match line.bytes().take(room + 1).rposition(|byte| byte == b' ') {
        Some(end) => format!("{} …", &line[..end]),
        None => "…".to_owned(),
    }
}

fn without_link(word: &str) -> std::borrow::Cow<'_, str> {
    let small = word.to_ascii_lowercase();
    let Some(at) = small.find("://") else {
        return word.into();
    };
    let begins = small[..at]
        .rfind(|char: char| !char.is_ascii_alphanumeric())
        .map_or(0, |last| last + small[last..].chars().next().map_or(1, char::len_utf8));
    // What closes the sentence around a link stays.
    let kept = word.trim_end_matches(['"', '\'', ')', ':', ',', '.', ';', '…']);
    let end = word[kept.len().max(at + 3).min(word.len())..].trim_start_matches('…');
    format!("{}{}://…{end}", &word[..begins], &small[begins..at]).into()
}

#[cfg(test)]
mod tests;
