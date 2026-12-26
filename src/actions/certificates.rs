//! Why a domain has no certificate yet: one sentence with what to do, from what its server knows.

use std::net::IpAddr;
use std::path::PathBuf;
use std::time::Duration;

use laravel::cache;
use laravel::container::singleton;
use laravel::time::{Timestamp, ToSpan};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sokmo_engine::CloudflareNetworks;
use sokmo_engine::certificate::{self, CERTIFICATES_AGENT, NGINX_STATE, NoCertificate, Obstacle, STATE_LIMIT};
use sokmo_engine::target::validate_domain;
use tokio::fs;

use super::log_sources::has_agent;
use super::site_arrival::Behind;
use super::site_domains::{DomainCheck, Domains, Seen};
use crate::models::{Server, Site};
use crate::services::commands::capture_data;
use crate::services::dns::Addresses;
use crate::services::remote::Remote;

/// The server looks at a missing name once in a minute.
const KEPT_SECONDS: i64 = 55;
/// The lock of a question lasts longer than the question and the saving of its answer, so nobody can ask again
/// while a slow server still answers.
const LOCK_SECONDS: u64 = 20;
const ANSWER_SECONDS: u64 = 12;
const SAVE_SECONDS: u64 = 3;
const _: () = assert!(ANSWER_SECONDS + SAVE_SECONDS < LOCK_SECONDS);

/// Only Caddy stops, after many days.
const STOPPED: &str = "The server has stopped asking. To make it ask again, run `sudo systemctl restart caddy` on it.";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CertificateReason {
    /// Nothing went wrong so far: the server still waits before it asks.
    pub waits: bool,
    /// There is one, but its last day is over.
    pub expired: bool,
    /// What happened, and one thing to do.
    pub text: String,
    /// The words of the authority, when Sokmo does not know the reason.
    pub said: Option<String>,
    /// The authority makes none before.
    pub until: Option<Timestamp>,
    pub tried: Option<Timestamp>,
    /// The server asks again by itself, at the latest then.
    pub next: Option<Timestamp>,
    /// Cloudflare refuses the server because of its certificate, so everything else can be right.
    #[serde(skip)]
    refused_by_cloudflare: bool,
}

impl CertificateReason {
    /// `None` when there is nothing to say. `found` is where the DNS leads the name now.
    pub fn new(
        known: NoCertificate,
        ours: &Addresses,
        found: &[IpAddr],
        cloudflare: &CloudflareNetworks,
    ) -> Option<Self> {
        let mut known = known.cleaned();
        let through_cloudflare = found.iter().any(|address| cloudflare.contains(*address));
        if !through_cloudflare {
            // The server saw it before the record changed.
            known.cloudflare = None;
        }
        let refuses = |status| matches!(status, Some(525 | 526));
        let refused = refuses(known.cloudflare);
        let name = &known.name;
        let lets_encrypt = known.authority.is_none();
        let who = known.authority.as_deref().unwrap_or("Let's Encrypt");
        let mut until = None;
        let mut said = None;
        let nothing_to_do = match known.gave_up || refused {
            true => "",
            false => " There is nothing to do: the server asks again by itself.",
        };
        let mut possible_again = |text: Option<String>| until = text.and_then(|text| text.parse().ok());

        let turn_off = format!(
            "Cloudflare stands in front of {name}, and the question for its certificate does not reach this server. Set \
             the record at Cloudflare to \"DNS only\". When the certificate is there, turn the proxy on again."
        );
        let obstacle = known.obstacle(
            |address| !ours.is_elsewhere(&address),
            |address| through_cloudflare && cloudflare.contains(address),
        );
        let text = match &obstacle {
            Obstacle::NotHere => format!(
                "The server does not reach itself at {name} yet, so it waits before it asks for a certificate. It looks \
                 again every minute. If it takes longer, check that port 80 of the server is open."
            ),
            Obstacle::Caa { at } => {
                let at = at.as_ref().unwrap_or(name);
                let add = if lets_encrypt {
                    "Add one for letsencrypt.org there, or remove it."
                } else {
                    "Change or remove it."
                };
                format!("The CAA record of {at} does not allow {who} to make certificates. {add}")
            }
            Obstacle::TooManyCertificates { domain, until } => {
                possible_again(until.clone());
                let domain = domain.as_ref().unwrap_or(name);
                format!("{who} made too many certificates for {domain} in the last days.{nothing_to_do}")
            }
            Obstacle::TooManyFailures { until } => {
                possible_again(until.clone());
                format!(
                    "Several checks of {name} failed, so {who} takes a break. Look at its DNS, at ports 80 and 443 of the \
                     server, and at what answers there."
                )
            }
            Obstacle::TooManyOrders { until } => {
                possible_again(until.clone());
                format!("The server asked {who} for too many certificates in a short time.{nothing_to_do}")
            }
            Obstacle::Cloudflare { .. } => turn_off.clone(),
            Obstacle::Elsewhere { address } => {
                let now = match found.contains(address) {
                    true => format!("Remove this address from the DNS of {name}."),
                    false => format!("The DNS of {name} does not name it now."),
                };
                format!(
                    "{who} reached {address} at the last try, and that is not this server. {now} It can take some hours \
                     until everybody sees the change."
                )
            }
            Obstacle::NoAnswer { port, address } => {
                let place = address.map_or_else(|| "the server".to_owned(), |address| address.to_string());
                format!(
                    "{who} gets no answer from {place} on port {port}. Open the port in the firewall of the server and at \
                     its provider."
                )
            }
            Obstacle::WrongAnswer { status } => {
                let status = status.map_or_else(String::new, |status| format!(" (HTTP {status})"));
                format!(
                    "{who} got a wrong answer from {name}{status}. Often a proxy or a redirect in front of the server \
                     gives it. Turn it off until the certificate is there."
                )
            }
            Obstacle::NoRecord => format!(
                "{who} finds no DNS record for {name} yet. A new record can take some hours until everybody sees it."
            ),
            Obstacle::DnsTrouble => format!(
                "The DNS of {name} gave {who} no good answer. Check the domain at the company that runs its DNS, and its \
                 DNSSEC settings too."
            ),
            Obstacle::Away => format!("The server got no good answer from {who}.{nothing_to_do}"),
            // It was cut off before it could write down more.
            Obstacle::Unknown if known.said.is_none() && known.next.is_some() => {
                "The last try gave no certificate, and its reason is not known. The server asks again by itself."
                    .to_owned()
            }
            Obstacle::Unknown => {
                said = Some(known.said.clone()?);
                // Without the authority's own word it can be the program on the server that speaks.
                match known.problem {
                    Some(_) => format!("{who} makes no certificate for {name} and says:"),
                    None => format!("The server got no certificate for {name}. The answer was:"),
                }
            }
        };
        let text = match &obstacle {
            Obstacle::Cloudflare { .. } => text,
            // What the authority said before stops the next order too, so both have to go.
            _ if refused => format!("{text} {turn_off}"),
            _ => text,
        };
        let text = match (known.gave_up, &said) {
            (false, _) => text,
            (true, None) => format!("{text} {STOPPED}"),
            // The words of the authority come after it.
            (true, Some(_)) => format!("{STOPPED} {text}"),
        };
        let text = match known.expired {
            true => format!("The certificate of {name} has expired. {text}"),
            false => text,
        };
        let time = |seconds: Option<i64>| Timestamp::from_second(seconds?).ok();
        Some(Self {
            waits: obstacle == Obstacle::NotHere && !known.expired,
            expired: known.expired,
            // Without such a status nobody knows what Cloudflare has against the server.
            refused_by_cloudflare: refused || matches!(obstacle, Obstacle::Cloudflare { status } if refuses(status)),
            text,
            said,
            until,
            tried: time(known.tried),
            next: time(known.next),
        })
    }

    /// All of it as one text.
    pub fn sentence(&self) -> String {
        match &self.said {
            Some(said) => format!("{} \"{said}\"", self.text),
            None => self.text.clone(),
        }
    }
}

/// Adds the reason to each name that waits for its certificate. Asks the server for nothing else, and without an
/// answer the names stay as they are. Behind Cloudflare a missing certificate looks like a record that leads
/// somewhere else, and only the server can tell the two apart.
pub async fn explain(
    site: &Site,
    seen: &mut [DomainCheck],
    addresses: &Addresses,
    cloudflare: &CloudflareNetworks,
    remote: &dyn Remote,
) -> laravel::Result<()> {
    let through_cloudflare =
        |check: &DomainCheck| check.state == Seen::Elsewhere && check.behind == Some(Behind::Cloudflare);
    let asks = |check: &DomainCheck| check.state == Seen::Certificate || through_cloudflare(check);
    if !seen.iter().any(asks) {
        return Ok(());
    }
    let server = Server::find_or_fail(site.server_id).await?;
    if !has_agent(&server, CERTIFICATES_AGENT) {
        return Ok(());
    }
    let known = ask(site, &server, remote).await?;
    for check in seen.iter_mut().filter(|check| asks(check)) {
        let about = known.iter().find(|known| known.name == check.name).cloned();
        let reason = about.and_then(|about| CertificateReason::new(about, addresses, &check.addresses, cloudflare));
        if through_cloudflare(check) {
            if !reason.as_ref().is_some_and(|reason| reason.refused_by_cloudflare) {
                continue;
            }
            check.state = Seen::Certificate;
            check.advice = None;
        }
        check.certificate = reason;
    }
    Ok(())
}

/// All names of the site at once, so that ten open pages ask the server once.
async fn ask(site: &Site, server: &Server, remote: &dyn Remote) -> laravel::Result<Vec<NoCertificate>> {
    let domains = Domains::of(site);
    let mut names = vec![domains.main.clone()];
    names.extend(domains.others().into_iter().map(|(name, _)| name));
    // A name that was just added is a new question.
    let digest = hex::encode(Sha256::digest(names.join(" ")));
    let key = format!("site:certificates:{}:{digest}", site.public_id);
    if let Some(known) = cache::get(&key).await? {
        return Ok(known);
    }
    let fresh = cache::lock(&format!("{key}:asks"), i64::try_from(LOCK_SECONDS)?.seconds())?
        .block(12.seconds())
        .get(async || {
            let question = async {
                match cache::get(&key).await? {
                    Some(known) => Ok(known),
                    None => answer(server, &names, remote).await,
                }
            };
            let known = in_time(Duration::from_secs(ANSWER_SECONDS), question)
                .await
                .unwrap_or_else(|error| {
                    tracing::info!(site = site.id, %error, "the server did not say why a certificate is missing");
                    Vec::new()
                });
            let publish = async {
                if cache::add(&key, &known, KEPT_SECONDS.seconds()).await? {
                    return Ok(None);
                }
                // Somebody else was faster, after this lock was over. That answer is the newer one.
                cache::get(&key).await
            };
            let newer = in_time(Duration::from_secs(SAVE_SECONDS), publish).await?;
            Ok::<_, laravel::Error>(newer.unwrap_or(known))
        })
        .await;
    Ok(fresh.unwrap_or_default())
}

async fn in_time<T>(limit: Duration, work: impl Future<Output = laravel::Result<T>>) -> laravel::Result<T> {
    tokio::time::timeout(limit, work)
        .await
        .unwrap_or_else(|_| Err(laravel::Error::msg("it took too long")))
}

async fn answer(server: &Server, names: &[String], remote: &dyn Remote) -> laravel::Result<Vec<NoCertificate>> {
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let command = certificate::why(&names)?;
    let connection = remote.connect_for_poll(server).await?;
    let result = capture_data(&*connection.runner, &command).await?;
    if !result.succeeded {
        return Err(laravel::Error::msg(format!(
            "{} failed ({})",
            command.display, result.exit
        )));
    }
    Ok(serde_json::from_str(&result.lines.concat())?)
}

/// What `sokmo-certificates` wrote on the panel's own server, which has no agent. Only beside Nginx: there is
/// nothing to read with Caddy.
pub struct OwnServer {
    folder: PathBuf,
    /// Who has to own the files.
    owner: u32,
}

#[singleton]
async fn own_server() -> laravel::Result<OwnServer> {
    Ok(OwnServer {
        folder: NGINX_STATE.into(),
        owner: 0,
    })
}

impl OwnServer {
    pub fn fake(folder: PathBuf, owner: u32) -> Self {
        Self { folder, owner }
    }

    pub async fn why(&self, name: &str) -> Option<NoCertificate> {
        use std::os::unix::fs::MetadataExt;

        validate_domain(name).ok()?;
        let path = self.folder.join(name);
        // Nobody but the owner can put another file there between these two steps.
        for path in [&self.folder, &path] {
            let about = fs::symlink_metadata(path).await.ok()?;
            let safe = about.uid() == self.owner && about.mode() & 0o022 == 0;
            let fits = about.is_dir() || (about.is_file() && about.len() <= STATE_LIMIT as u64);
            if !safe || !fits {
                return None;
            }
        }
        NoCertificate::from_state(name, &String::from_utf8_lossy(&fs::read(&path).await.ok()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reason(problem: &str, said: &str) -> CertificateReason {
        let known = NoCertificate {
            name: "shop.example.com".into(),
            tried: Some(1_700_000_000),
            next: Some(1_700_000_900),
            problem: Some(problem.into()),
            said: Some(said.into()),
            ..NoCertificate::default()
        };
        let ours = Addresses::new(
            vec!["203.0.113.7".parse().unwrap()],
            vec!["2001:db8::7".parse().unwrap()],
        );
        let found = ["203.0.113.7".parse().unwrap()];
        CertificateReason::new(known, &ours, &found, &CloudflareNetworks::default()).unwrap()
    }

    const TURN_OFF: &str = "Cloudflare stands in front of shop.example.com, and the question for its certificate does not \
                            reach this server. Set the record at Cloudflare to \"DNS only\". When the certificate is \
                            there, turn the proxy on again.";

    /// Before, this address was called another server, with the advice to remove it from the DNS.
    #[test]
    fn an_authority_that_reached_cloudflare_reached_no_other_server() {
        let known = NoCertificate {
            name: "shop.example.com".into(),
            tried: Some(1),
            problem: Some("unauthorized".into()),
            said: Some("104.16.0.9: Invalid response from https://shop.example.com/x: 526".into()),
            ..NoCertificate::default()
        };
        let ours = Addresses::new(vec!["203.0.113.7".parse().unwrap()], Vec::new());
        let of = |found: &str| {
            let found = [found.parse().unwrap()];
            CertificateReason::new(known.clone(), &ours, &found, &CloudflareNetworks::default()).unwrap()
        };
        let through = of("104.16.0.9");
        assert_eq!((through.text.as_str(), through.waits), (TURN_OFF, false));
        assert!(through.refused_by_cloudflare);
        // The record is on "DNS only" since then.
        let since = of("203.0.113.7").text;
        assert!(since.contains("does not name it now"), "{since}");
    }

    fn behind(known: NoCertificate, found: &str) -> CertificateReason {
        let known = NoCertificate {
            name: "shop.example.com".into(),
            ..known
        };
        let ours = Addresses::new(vec!["203.0.113.7".parse().unwrap()], Vec::new());
        CertificateReason::new(known, &ours, &[found.parse().unwrap()], &CloudflareNetworks::default()).unwrap()
    }

    #[test]
    fn an_older_reason_does_not_hide_that_cloudflare_refuses_the_server() {
        let known = |cloudflare, problem: &str, said: &str| NoCertificate {
            not_here: true,
            expired: true,
            cloudflare: Some(cloudflare),
            tried: Some(1),
            problem: Some(problem.into()),
            said: Some(said.into()),
            ..NoCertificate::default()
        };
        let begin = "The certificate of shop.example.com has expired. ";
        let caa = "The CAA record of example.com does not allow Let's Encrypt to make certificates. Add one for \
                   letsencrypt.org there, or remove it.";
        let sentence = "CAA record for example.com prevents issuance";
        for status in [525, 526] {
            let both = behind(known(status, "caa", sentence), "104.16.0.9");
            assert_eq!(both.text, format!("{begin}{caa} {TURN_OFF}"));
            assert!(both.refused_by_cloudflare, "{status}");
        }
        let other = behind(known(522, "caa", sentence), "104.16.0.9");
        assert_eq!(other.text, format!("{begin}{caa}"));
        assert!(!other.refused_by_cloudflare);

        let limit = behind(
            known(
                526,
                "rateLimited",
                "too many new orders, retry after 2026-12-28 14:05:00 UTC",
            ),
            "104.16.0.9",
        );
        assert!(limit.text.ends_with(TURN_OFF) && limit.until.is_some(), "{limit:?}");
        assert!(!limit.text.contains("nothing to do"), "{}", limit.text);
    }

    /// Whoever stands at that address can be slow for many reasons.
    #[test]
    fn a_timeout_at_cloudflare_does_not_speak_about_the_certificate() {
        for said in [
            "104.16.0.9: Fetching http://shop.example.com/x: Timeout during connect (likely firewall problem)",
            "104.16.0.9: Invalid response from http://shop.example.com/x: 522",
        ] {
            let known = NoCertificate {
                tried: Some(1),
                problem: Some("connection".into()),
                said: Some(said.into()),
                ..NoCertificate::default()
            };
            assert!(!behind(known, "104.16.0.9").refused_by_cloudflare, "{said}");
        }
    }

    /// The server looked a minute ago, and the DNS was asked just now.
    #[test]
    fn nobody_turns_off_a_proxy_that_is_off() {
        let known = NoCertificate {
            not_here: true,
            expired: true,
            cloudflare: Some(526),
            ..NoCertificate::default()
        };
        let since = behind(known, "203.0.113.7");
        assert!(
            since
                .text
                .starts_with("The certificate of shop.example.com has expired. The server does not reach itself"),
            "{}",
            since.text
        );
        assert!(!since.text.contains("Cloudflare") && !since.refused_by_cloudflare);
        assert!(since.expired);
    }

    #[test]
    fn an_expired_certificate_is_said_first() {
        let known = NoCertificate {
            name: "shop.example.com".into(),
            not_here: true,
            expired: true,
            ..NoCertificate::default()
        };
        let of =
            |known| CertificateReason::new(known, &Addresses::default(), &[], &CloudflareNetworks::default()).unwrap();
        let elsewhere = of(known.clone());
        let begin = "The certificate of shop.example.com has expired. ";
        assert!(
            elsewhere.text.starts_with(&format!("{begin}The server does not reach")),
            "{}",
            elsewhere.text
        );
        assert!(elsewhere.expired && !elsewhere.waits, "visitors see an error now");
        let through = behind(
            NoCertificate {
                cloudflare: Some(526),
                ..known
            },
            "104.16.0.9",
        );
        assert_eq!(through.text, format!("{begin}{TURN_OFF}"));
    }

    #[test]
    fn each_known_reason_is_a_sentence_with_what_to_do() {
        for (problem, said, text) in [
            (
                "caa",
                "CAA record for example.com prevents issuance",
                "The CAA record of example.com does not allow Let's Encrypt to make certificates. Add one for \
                 letsencrypt.org there, or remove it.",
            ),
            (
                "connection",
                "2001:db8::7: Fetching http://shop.example.com/x: Connection refused",
                "Let's Encrypt gets no answer from 2001:db8::7 on port 80. Open the port in the firewall of the server \
                 and at its provider.",
            ),
            (
                "connection",
                "198.51.100.4: Fetching http://shop.example.com/x: Connection refused",
                "Let's Encrypt reached 198.51.100.4 at the last try, and that is not this server. The DNS of \
                 shop.example.com does not name it now. It can take some hours until everybody sees the change.",
            ),
            (
                "unauthorized",
                "203.0.113.7: Invalid response from http://shop.example.com/x: 403",
                "Let's Encrypt got a wrong answer from shop.example.com (HTTP 403). Often a proxy or a redirect in front \
                 of the server gives it. Turn it off until the certificate is there.",
            ),
        ] {
            let reason = reason(problem, said);
            assert_eq!(reason.text, text);
            assert_eq!((reason.waits, reason.said, reason.until), (false, None, None));
            assert_eq!(reason.next.map(Timestamp::as_second), Some(1_700_000_900));
        }
    }

    #[test]
    fn an_unknown_own_address_is_no_other_server() {
        let known = NoCertificate {
            name: "shop.example.com".into(),
            tried: Some(1),
            problem: Some("connection".into()),
            said: Some("203.0.113.7: Fetching http://…: Connection refused".into()),
            ..NoCertificate::default()
        };
        let reason = CertificateReason::new(known, &Addresses::default(), &[], &CloudflareNetworks::default()).unwrap();
        assert!(
            reason.text.contains("no answer from 203.0.113.7 on port 80"),
            "{}",
            reason.text
        );
    }

    #[test]
    fn a_server_that_gave_up_is_not_said_to_ask_again() {
        for (problem, said) in [
            (Some("serverInternal"), "down"),
            (Some("rateLimited"), "too many new orders"),
            (Some("rateLimited"), "too many certificates already issued"),
            (Some("malformed"), "no"),
            (Some("caa"), "no"),
        ] {
            let known = NoCertificate {
                name: "shop.example.com".into(),
                tried: Some(1),
                gave_up: true,
                problem: problem.map(str::to_owned),
                said: Some(said.into()),
                ..NoCertificate::default()
            };
            let words = CertificateReason::new(known, &Addresses::default(), &[], &CloudflareNetworks::default())
                .unwrap()
                .sentence();
            assert!(words.contains("The server has stopped asking."), "{words}");
            assert!(
                !words.contains("nothing to do") && !words.contains("by itself"),
                "{words}"
            );
        }
    }

    /// The server was cut off before it could write down the reason.
    #[test]
    fn a_failed_try_without_a_reason_still_says_when_the_next_one_comes() {
        let known = NoCertificate::from_state("shop.example.com", "here=yes\nnext=1700000900\n").unwrap();
        let reason = CertificateReason::new(known, &Addresses::default(), &[], &CloudflareNetworks::default()).unwrap();
        assert_eq!(
            reason.text,
            "The last try gave no certificate, and its reason is not known. The server asks again by itself."
        );
        assert_eq!(reason.next.map(Timestamp::as_second), Some(1_700_000_900));
        assert_eq!((reason.waits, reason.said, reason.tried), (false, None, None));
    }

    #[test]
    fn too_many_failed_checks_blame_no_port_alone() {
        let reason = reason(
            "rateLimited",
            "too many failed authorizations (5) for \"shop.example.com\"",
        );
        assert_eq!(
            reason.text,
            "Several checks of shop.example.com failed, so Let's Encrypt takes a break. Look at its DNS, at ports 80 and \
             443 of the server, and at what answers there."
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_question_ends_before_its_lock() {
        let begun = tokio::time::Instant::now();
        let never = std::future::pending::<laravel::Result<()>>();
        assert!(in_time(Duration::from_secs(ANSWER_SECONDS), never).await.is_err());
        assert_eq!(begun.elapsed().as_secs(), ANSWER_SECONDS);
    }

    #[test]
    fn a_limit_says_until_when() {
        let reason = reason(
            "rateLimited",
            "too many certificates (50) already issued for \"example.com\" in the last 168h0m0s, retry after \
             2026-12-28 14:05:00 UTC: see https://letsencrypt.org/docs/rate-limits/",
        );
        assert!(
            reason.text.contains("too many certificates for example.com"),
            "{}",
            reason.text
        );
        assert_eq!(reason.until, "2026-12-28T14:05:00Z".parse().ok());
    }

    #[test]
    fn an_unknown_reason_is_quoted_as_theirs() {
        let strange = reason("rejectedIdentifier", "Forbidden by policy, see https://evil.example/x");
        assert_eq!(
            strange.sentence(),
            "Let's Encrypt makes no certificate for shop.example.com and says: \"Forbidden by policy, see https://…\""
        );
        let other = NoCertificate {
            name: "shop.example.com".into(),
            tried: Some(1),
            problem: Some("malformed".into()),
            said: Some("no".into()),
            authority: Some("Let's Encrypt, really".into()),
            ..NoCertificate::default()
        };
        let other = CertificateReason::new(other, &Addresses::default(), &[], &CloudflareNetworks::default()).unwrap();
        assert!(
            other.text.starts_with("The certificate authority makes no"),
            "{}",
            other.text
        );

        let silent = NoCertificate {
            tried: Some(1),
            ..NoCertificate::default()
        };
        assert_eq!(
            CertificateReason::new(silent, &Addresses::default(), &[], &CloudflareNetworks::default()),
            None
        );
    }
}
