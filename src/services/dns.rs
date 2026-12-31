use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use async_trait::async_trait;
use laravel::container::singleton;
use serde::Serialize;

use crate::config::sokmo::Sokmo;

#[async_trait]
pub trait Resolver: Send + Sync {
    async fn addresses(&self, domain: &str) -> laravel::Result<Vec<IpAddr>>;

    /// The addresses this machine sends from. Behind a router they are private.
    async fn own_addresses(&self) -> Vec<IpAddr> {
        Vec::new()
    }
}

struct SystemResolver;

#[singleton(as = dyn Resolver)]
async fn resolver() -> laravel::Result<SystemResolver> {
    Ok(SystemResolver)
}

#[async_trait]
impl Resolver for SystemResolver {
    async fn addresses(&self, domain: &str) -> laravel::Result<Vec<IpAddr>> {
        if laravel::config().section::<Sokmo>().demo {
            return Ok(vec![]);
        }
        // An absolute name avoids looking up a partial entry under the panel's DNS search suffixes.
        let name = format!("{domain}.");
        match tokio::net::lookup_host((name.as_str(), 0)).await {
            Ok(answers) => Ok(answers.map(|address| address.ip()).collect()),
            // getaddrinfo reports EAI_NONAME / EAI_NODATA as Other on Linux and macOS.
            Err(error) if no_records(&error) => Ok(vec![]),
            Err(error) => Err(error.into()),
        }
    }

    async fn own_addresses(&self) -> Vec<IpAddr> {
        let mut own = Vec::new();
        // Connecting a UDP socket only picks the way out. It sends nothing.
        for (from, to) in [("0.0.0.0:0", "1.1.1.1:53"), ("[::]:0", "[2606:4700:4700::1111]:53")] {
            if let Ok(socket) = tokio::net::UdpSocket::bind(from).await
                && socket.connect(to).await.is_ok()
                && let Ok(address) = socket.local_addr()
            {
                own.push(address.ip());
            }
        }
        own
    }
}

fn no_records(error: &std::io::Error) -> bool {
    let message = error.to_string().to_ascii_lowercase();
    [
        "name or service not known",
        "nodename nor servname",
        "no address associated",
        "name does not resolve",
    ]
    .iter()
    .any(|reason| message.contains(reason))
}

/// The public addresses of one machine, as DNS records can name them.
#[derive(Clone, Debug, Default)]
pub struct Addresses {
    /// The records to add. Every visitor needs the first; the others are optional.
    offered: Vec<IpAddr>,
    /// Right in a record too, but not suggested.
    accepted: Vec<IpAddr>,
}

impl Addresses {
    /// IPv4 comes first: not every visitor has IPv6.
    pub fn new(mut offered: Vec<IpAddr>, accepted: Vec<IpAddr>) -> Self {
        offered.sort_by_key(IpAddr::is_ipv6);
        Self { offered, accepted }
    }

    fn has(&self, address: &IpAddr) -> bool {
        self.offered.contains(address) || self.accepted.contains(address)
    }

    /// Whether a name with the addresses `found` leads here and nowhere else.
    pub fn reached_by(&self, found: &[IpAddr]) -> bool {
        !found.is_empty() && found.iter().all(|address| self.has(address))
    }

    /// Whether this address is surely another machine. Nobody can say that without knowing one's own.
    pub fn is_elsewhere(&self, address: &IpAddr) -> bool {
        !(self.offered.is_empty() && self.accepted.is_empty()) && !self.has(address)
    }

    /// Those of `found` that lead somewhere else.
    pub fn wrong(&self, found: &[IpAddr]) -> Vec<WrongRecord> {
        found
            .iter()
            .filter(|address| !self.has(address))
            .map(|address| WrongRecord {
                record_type: record_type(address),
                address: *address,
            })
            .collect()
    }

    /// Which records to change, in words. `None` when there are none, or all are right.
    pub fn advice(&self, found: &[IpAddr]) -> Option<String> {
        if self.offered.is_empty() || found.is_empty() || self.reached_by(found) {
            return None;
        }
        let mut words = Vec::new();
        for v6 in [false, true] {
            let (right, wrong): (Vec<IpAddr>, Vec<IpAddr>) = found
                .iter()
                .filter(|address| address.is_ipv6() == v6)
                .partition(|address| self.has(address));
            let kind = if v6 { "AAAA" } else { "A" };
            let wanted = self
                .offered
                .iter()
                .find(|address| address.is_ipv6() == v6 && right.is_empty());
            let required = wanted == self.offered.first();
            words.push(match (wrong.as_slice(), wanted) {
                ([], Some(value)) if required => format!("Add an {kind} record to {value}."),
                ([], _) => continue,
                ([one], wanted) => {
                    let which = if right.is_empty() { "The" } else { "One" };
                    let change = match wanted {
                        Some(value) if required => format!("Change it to {value}."),
                        Some(value) => format!("Change it to {value} or remove it."),
                        None => "Remove it.".to_owned(),
                    };
                    format!("{which} {kind} record points to {one}. {change}")
                }
                (many, wanted) => {
                    let which = if right.is_empty() { "The" } else { "Other" };
                    let change = match wanted {
                        Some(value) if required => format!("Replace them with one to {value}."),
                        Some(value) => format!("Replace them with one to {value} or remove them."),
                        None => "Remove them.".to_owned(),
                    };
                    format!("{which} {kind} records point to {}. {change}", list(many))
                }
            });
        }
        Some(words.join(" "))
    }
}

/// `a`, `a and b` or `a, b and c`.
fn list(addresses: &[IpAddr]) -> String {
    let mut words: Vec<String> = addresses.iter().map(ToString::to_string).collect();
    match words.pop() {
        Some(last) if !words.is_empty() => format!("{} and {last}", words.join(", ")),
        last => last.unwrap_or_default(),
    }
}

fn record_type(address: &IpAddr) -> &'static str {
    if address.is_ipv4() { "A" } else { "AAAA" }
}

/// A record that leads a name to the server.
#[derive(Clone, Debug, Serialize)]
pub struct Record {
    pub record_type: &'static str,
    pub value: IpAddr,
    /// The name works without it.
    pub optional: bool,
    /// The name has it already.
    pub found: bool,
}

/// A record that leads a name somewhere else.
#[derive(Clone, Debug, Serialize)]
pub struct WrongRecord {
    pub record_type: &'static str,
    pub address: IpAddr,
}

#[derive(Clone, Debug, Serialize)]
pub struct DnsStatus {
    pub addresses: Vec<IpAddr>,
    pub status: &'static str,
    /// The first of `records`.
    pub record_type: &'static str,
    pub name: String,
    pub value: IpAddr,
    pub records: Vec<Record>,
    pub wrong: Vec<WrongRecord>,
    /// Which records to change, when some are wrong.
    pub advice: Option<String>,
}

impl DnsStatus {
    pub fn new(name: &str, addresses: Vec<IpAddr>, server: &Addresses) -> Self {
        let value = server
            .offered
            .first()
            .copied()
            .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        Self {
            status: if addresses.is_empty() {
                "missing"
            } else if server.reached_by(&addresses) {
                "matches"
            } else {
                "elsewhere"
            },
            record_type: record_type(&value),
            name: name.into(),
            value,
            records: server
                .offered
                .iter()
                .enumerate()
                .map(|(place, address)| Record {
                    record_type: record_type(address),
                    value: *address,
                    optional: place > 0,
                    found: addresses.contains(address),
                })
                .collect(),
            wrong: server.wrong(&addresses),
            advice: server.advice(&addresses),
            addresses,
        }
    }

    /// Takes these addresses for right, such as those of a proxy in front of the server. Nothing changes without one.
    pub fn accept(&mut self, right: impl Fn(IpAddr) -> bool) {
        if !self.addresses.iter().any(|address| right(*address)) {
            return;
        }
        let wrong = |address: &IpAddr| self.wrong.iter().any(|record| record.address == *address);
        let accepted = self.addresses.iter().copied();
        let accepted = accepted.filter(|address| right(*address) || !wrong(address)).collect();
        // A second address of the server would lead past the proxy.
        let server = Addresses::new(vec![self.value], accepted);
        self.wrong = server.wrong(&self.addresses);
        self.advice = self.advice.take().and_then(|_| server.advice(&self.addresses));
    }

    /// Some of the records lead here, and others somewhere else.
    pub fn partly(&self) -> bool {
        !self.wrong.is_empty() && self.wrong.len() < self.addresses.len()
    }
}

/// Compares the A and AAAA records of `domain` with the addresses of the server.
pub async fn status(resolver: &dyn Resolver, domain: &str, server: &Addresses) -> laravel::Result<DnsStatus> {
    sokmo_engine::target::validate_domain(domain).map_err(|_| laravel::abort(422))?;
    let mut addresses = tokio::time::timeout(Duration::from_secs(5), resolver.addresses(domain))
        .await
        .map_err(|_| laravel::abort(504))?
        .map_err(|_| laravel::abort(502))?;
    addresses.sort_unstable();
    addresses.dedup();
    Ok(DnsStatus::new(domain, addresses, server))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Answers(Vec<IpAddr>);

    #[async_trait]
    impl Resolver for Answers {
        async fn addresses(&self, domain: &str) -> laravel::Result<Vec<IpAddr>> {
            assert_eq!(domain, "app.test");
            Ok(self.0.clone())
        }
    }

    fn ips(addresses: &[&str]) -> Vec<IpAddr> {
        addresses.iter().map(|address| address.parse().unwrap()).collect()
    }

    #[tokio::test]
    async fn duplicate_answers_match_but_stray_addresses_do_not() -> laravel::Result<()> {
        let ip = IpAddr::from([203, 0, 113, 5]);
        let ipv6 = "2001:db8::5".parse()?;
        let server = Addresses::new(vec![ip], vec![]);
        let matching = status(&Answers(vec![ip, ip]), "app.test", &server).await?;
        assert_eq!(matching.status, "matches");
        assert_eq!(matching.record_type, "A");
        assert_eq!(
            status(&Answers(vec![ip, ipv6]), "app.test", &server).await?.status,
            "elsewhere"
        );
        let missing = status(&Answers(vec![]), "app.test", &Addresses::new(vec![ipv6], vec![])).await?;
        assert_eq!(missing.status, "missing");
        assert_eq!(missing.record_type, "AAAA");
        assert_eq!(missing.value, ipv6);
        assert!(status(&Answers(vec![]), "bad/path", &server).await.is_err());
        assert!(no_records(&std::io::Error::other("Name or service not known")));
        assert!(!no_records(&std::io::Error::other(
            "Temporary failure in name resolution"
        )));
        Ok(())
    }

    #[test]
    fn the_advice_names_each_wrong_record_and_what_to_do() {
        let both = Addresses::new(ips(&["2001:db8::5", "203.0.113.5"]), vec![]);
        let quiet = Addresses::new(ips(&["203.0.113.5"]), ips(&["2001:db8::5"]));
        let only_v6 = Addresses::new(ips(&["2001:db8::5"]), vec![]);
        for (server, found, advice) in [
            (&both, &["203.0.113.5"][..], None),
            (&both, &["2001:db8::5"], None),
            (&both, &["203.0.113.5", "2001:db8::5"], None),
            (&quiet, &["203.0.113.5", "2001:db8::5"], None),
            (&both, &[], None),
            (
                &both,
                &["203.0.113.5", "2001:db8::9"],
                Some("The AAAA record points to 2001:db8::9. Change it to 2001:db8::5 or remove it."),
            ),
            (
                &quiet,
                &["203.0.113.5", "2001:db8::9"],
                Some("The AAAA record points to 2001:db8::9. Remove it."),
            ),
            (
                &both,
                &["198.51.100.7", "2001:db8::5"],
                Some("The A record points to 198.51.100.7. Change it to 203.0.113.5."),
            ),
            (
                &both,
                &["198.51.100.7", "203.0.113.5"],
                Some("One A record points to 198.51.100.7. Remove it."),
            ),
            (
                &quiet,
                &["2001:db8::9"],
                Some("Add an A record to 203.0.113.5. The AAAA record points to 2001:db8::9. Remove it."),
            ),
            (
                &only_v6,
                &["198.51.100.7", "2001:db8::9"],
                Some(
                    "The A record points to 198.51.100.7. Remove it. \
                     The AAAA record points to 2001:db8::9. Change it to 2001:db8::5.",
                ),
            ),
            (
                &both,
                &["192.0.2.1", "192.0.2.2", "2001:db8::8", "2001:db8::9"],
                Some(
                    "The A records point to 192.0.2.1 and 192.0.2.2. Replace them with one to 203.0.113.5. \
                     The AAAA records point to 2001:db8::8 and 2001:db8::9. \
                     Replace them with one to 2001:db8::5 or remove them.",
                ),
            ),
        ] {
            assert_eq!(server.advice(&ips(found)).as_deref(), advice, "{found:?}");
        }
    }
}
