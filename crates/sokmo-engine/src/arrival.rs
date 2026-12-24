//! How visitors arrive at a site: straight, through Cloudflare, or through proxies that somebody runs
//! themselves. Behind a proxy every connection comes from the proxy, and a header says who the visitor
//! is. The web server believes that header only when the connection comes from a network in here. See
//! `docs/decisions/0032-visitors-behind-a-proxy.md`.

use std::collections::HashSet;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// The first agent that knows this setting.
pub const ARRIVAL_AGENT: (u64, u64, u64) = (0, 16, 0);
/// The most networks that a site's own proxies can have.
pub const MAX_PROXIES: usize = 50;
/// Behind this many proxies of one's own, one after the other, Caddy still finds the visitor.
pub(crate) const MAX_HOPS: usize = 8;

/// How the visitors of a site arrive.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arrival {
    /// They connect to the server themselves. No header says otherwise.
    #[default]
    Direct,
    /// Through Cloudflare, which writes the visitor into `CF-Connecting-IP`.
    Cloudflare,
    /// Through these proxies, which add whom they saw at the end of `X-Forwarded-For`.
    Proxies(Vec<Network>),
}

impl Arrival {
    /// What a request that names nothing means.
    pub fn is_direct(&self) -> bool {
        *self == Self::Direct
    }

    /// Checks the list of one's own proxies.
    pub fn validate(&self) -> Result<(), NetworkError> {
        let Self::Proxies(networks) = self else { return Ok(()) };
        if networks.is_empty() {
            return Err(NetworkError::None);
        }
        if networks.len() > MAX_PROXIES {
            return Err(NetworkError::TooMany);
        }
        networks.iter().try_for_each(|network| network.may_be_a_proxy())
    }
}

/// A network, or one address, in its normal form: `203.0.113.0/24`, `2001:db8::/32`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Network {
    address: IpAddr,
    prefix: u8,
}

/// Why a network cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NetworkError {
    /// Not an address, and not a network.
    #[error("{0:?} is not an address or a network. Write it like 203.0.113.7 or 203.0.113.0/24")]
    Unreadable(String),
    /// Such as `::ffff:203.0.113.7`.
    #[error("{0} is an IPv4 address inside IPv6. Write it as IPv4, like 203.0.113.7")]
    Mapped(String),
    /// Every address there is.
    #[error("This is the whole internet. Anybody could make up an address")]
    Everybody,
    /// A stranger could be inside.
    #[error("{0} is too large. A stranger inside it could say to be anyone. {1}")]
    TooWide(Network, &'static str),
    /// No proxy connects from there.
    #[error("{0} is no network that a proxy can come from")]
    Never(Network),
    /// Every site of the server can connect from there.
    #[error("{0} is this server itself. Every site on it could then say who the visitor is")]
    ThisServer(Network),
    /// The list is empty.
    #[error("Add the address of your proxy")]
    None,
    /// More than [`MAX_PROXIES`].
    #[error("A site can have at most 50 networks of proxies")]
    TooMany,
}

impl Network {
    /// Reads what a person wrote. An address alone is a network of one, and what stands behind the
    /// network's own part is left out.
    pub fn parse(text: &str) -> Result<Self, NetworkError> {
        let text = text.trim();
        let unreadable = || NetworkError::Unreadable(text.chars().take(60).collect());
        let (address, prefix) = match text.split_once('/') {
            Some((address, prefix)) => (address, Some(prefix)),
            None => (text, None),
        };
        let address: IpAddr = address.parse().map_err(|_| unreadable())?;
        if let IpAddr::V6(v6) = address
            && v6.to_ipv4_mapped().is_some()
        {
            return Err(NetworkError::Mapped(address.to_string()));
        }
        let longest = if address.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            None => longest,
            Some(digits) if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => digits
                .parse()
                .ok()
                .filter(|prefix| *prefix <= longest)
                .ok_or_else(unreadable)?,
            Some(_) => return Err(unreadable()),
        };
        Ok(Self {
            address: first(address, prefix),
            prefix,
        })
    }

    /// Whether this address is inside.
    pub fn contains(&self, address: IpAddr) -> bool {
        address.is_ipv4() == self.address.is_ipv4() && first(address, self.prefix) == self.address
    }

    fn within(&self, outer: &str) -> bool {
        outer
            .parse::<Self>()
            .is_ok_and(|outer| self.prefix >= outer.prefix && outer.contains(self.address))
    }

    /// Whether it is a network at home, in an office or between the servers of a provider. Such a
    /// network can be a proxy's, but then everything else in it is believed too.
    pub fn is_private(&self) -> bool {
        [
            "10.0.0.0/8",
            "172.16.0.0/12",
            "192.168.0.0/16",
            "100.64.0.0/10",
            "fc00::/7",
        ]
        .iter()
        .any(|private| self.within(private))
    }

    /// As people write it: one address stands alone.
    pub fn short(&self) -> String {
        let one = if self.address.is_ipv4() { 32 } else { 128 };
        if self.prefix == one {
            self.address.to_string()
        } else {
            self.to_string()
        }
    }

    /// Whether one's own proxy can come from here.
    pub fn may_be_a_proxy(&self) -> Result<(), NetworkError> {
        if self.prefix == 0 {
            return Err(NetworkError::Everybody);
        }
        let (widest, words) = match self.address {
            IpAddr::V4(_) => (8, "Use /8 or a smaller network"),
            IpAddr::V6(_) => (16, "Use /16 or a smaller network"),
        };
        if self.prefix < widest {
            return Err(NetworkError::TooWide(*self, words));
        }
        if self.within("127.0.0.0/8") || self.within("::1/128") {
            return Err(NetworkError::ThisServer(*self));
        }
        if self.leads_nowhere() {
            return Err(NetworkError::Never(*self));
        }
        Ok(())
    }

    /// Unspecified, of one cable, or for many receivers at once.
    fn leads_nowhere(&self) -> bool {
        [
            "0.0.0.0/8",
            "169.254.0.0/16",
            "224.0.0.0/3",
            "::/16",
            "fe80::/10",
            "ff00::/8",
        ]
        .iter()
        .any(|nowhere| self.within(nowhere))
    }
}

/// The first address of the network that `address` is in.
fn first(address: IpAddr, prefix: u8) -> IpAddr {
    match address {
        IpAddr::V4(v4) => {
            let mask = u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0);
            Ipv4Addr::from_bits(v4.to_bits() & mask).into()
        }
        IpAddr::V6(v6) => {
            let mask = u128::MAX.checked_shl(128 - u32::from(prefix)).unwrap_or(0);
            Ipv6Addr::from_bits(v6.to_bits() & mask).into()
        }
    }
}

impl fmt::Display for Network {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.address, self.prefix)
    }
}

/// Only the normal form, unlike [`Network::parse`]: two programs must read the same.
impl FromStr for Network {
    type Err = NetworkError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse(text)
            .ok()
            .filter(|network| network.to_string() == text)
            .ok_or_else(|| NetworkError::Unreadable(text.chars().take(60).collect()))
    }
}

impl TryFrom<String> for Network {
    type Error = NetworkError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<Network> for String {
    fn from(network: Network) -> Self {
        network.to_string()
    }
}

/// The networks that Cloudflare visits servers from. The panel and the agent both check a new list with
/// [`CloudflareNetworks::follows`], so a bad one stops at either.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloudflareNetworks {
    /// IPv4.
    pub ipv4: Vec<Network>,
    /// IPv6.
    pub ipv6: Vec<Network>,
}

/// Where Cloudflare publishes them. Nobody has to sign in.
pub const CLOUDFLARE_URL: &str = "https://api.cloudflare.com/client/v4/ips";
/// The longest answer that is read.
pub const CLOUDFLARE_LIMIT: usize = 64 * 1024;
const MOST_NETWORKS: usize = 500;

/// Why a list does not take the place of the one before.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ListError {
    /// Not what Cloudflare publishes.
    #[error("the list cannot be read")]
    Unreadable,
    /// It has no networks of one kind.
    #[error("the list has no {0} networks")]
    Empty(&'static str),
    /// Less than half of the one before.
    #[error("the list has {1} {0} networks, and the one before has {2}")]
    Short(&'static str, usize, usize),
    /// Far more than Cloudflare ever had.
    #[error("the list has too many networks")]
    Long,
    /// Then its length says nothing about how much is in it.
    #[error("the list has {0} twice")]
    Twice(Network),
    /// Too wide, private, or of the wrong kind.
    #[error("the list has {0}, which cannot be Cloudflare's")]
    Network(Network),
}

impl Default for CloudflareNetworks {
    /// The list that comes with Sokmo, from 25 December 2026.
    fn default() -> Self {
        let read = |networks: &[&str]| networks.iter().filter_map(|network| network.parse().ok()).collect();
        Self {
            ipv4: read(&[
                "173.245.48.0/20",
                "103.21.244.0/22",
                "103.22.200.0/22",
                "103.31.4.0/22",
                "141.101.64.0/18",
                "108.162.192.0/18",
                "190.93.240.0/20",
                "188.114.96.0/20",
                "197.234.240.0/22",
                "198.41.128.0/17",
                "162.158.0.0/15",
                "104.16.0.0/13",
                "104.24.0.0/14",
                "172.64.0.0/13",
                "131.0.72.0/22",
            ]),
            ipv6: read(&[
                "2400:cb00::/32",
                "2606:4700::/32",
                "2803:f800::/32",
                "2405:b500::/32",
                "2405:8100::/32",
                "2a06:98c0::/29",
                "2c0f:f248::/32",
            ]),
        }
    }
}

impl CloudflareNetworks {
    /// Reads the answer of [`CLOUDFLARE_URL`].
    pub fn published(answer: &[u8]) -> Result<Self, ListError> {
        #[derive(Deserialize)]
        struct Answer {
            success: bool,
            result: Lists,
        }
        #[derive(Deserialize)]
        struct Lists {
            ipv4_cidrs: Vec<Network>,
            ipv6_cidrs: Vec<Network>,
        }
        let answer: Answer = serde_json::from_slice(answer).map_err(|_| ListError::Unreadable)?;
        if !answer.success {
            return Err(ListError::Unreadable);
        }
        Ok(Self {
            ipv4: answer.result.ipv4_cidrs,
            ipv6: answer.result.ipv6_cidrs,
        })
    }

    /// Whether this list may take the place of `before`.
    pub fn follows(&self, before: &Self) -> Result<(), ListError> {
        for (kind, networks, before, widest) in [
            ("IPv4", &self.ipv4, &before.ipv4, 8),
            ("IPv6", &self.ipv6, &before.ipv6, 19),
        ] {
            if networks.is_empty() {
                return Err(ListError::Empty(kind));
            }
            if networks.len() > MOST_NETWORKS {
                return Err(ListError::Long);
            }
            let mut seen = HashSet::new();
            if let Some(network) = networks.iter().find(|network| !seen.insert(**network)) {
                return Err(ListError::Twice(*network));
            }
            if networks.len() * 2 < before.len() {
                return Err(ListError::Short(kind, networks.len(), before.len()));
            }
            let wrong = |network: &&Network| {
                network.address.is_ipv4() != (kind == "IPv4")
                    || network.prefix < widest
                    || network.is_private()
                    || network.may_be_a_proxy().is_err()
            };
            if let Some(network) = networks.iter().find(wrong) {
                return Err(ListError::Network(*network));
            }
        }
        Ok(())
    }

    /// Every network, IPv4 first.
    pub fn all(&self) -> impl Iterator<Item = &Network> {
        self.ipv4.iter().chain(&self.ipv6)
    }

    /// Whether this address is Cloudflare's.
    pub fn contains(&self, address: IpAddr) -> bool {
        self.all().any(|network| network.contains(address))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proxies(networks: &[&str]) -> Arrival {
        Arrival::Proxies(
            networks
                .iter()
                .map(|network| Network::parse(network).unwrap())
                .collect(),
        )
    }

    #[test]
    fn a_network_gets_its_normal_form() {
        for (text, normal) in [
            ("203.0.113.7", "203.0.113.7/32"),
            (" 203.0.113.7/24 ", "203.0.113.0/24"),
            ("10.255.1.2/8", "10.0.0.0/8"),
            ("2001:DB8:0:0::7", "2001:db8::7/128"),
            ("2001:db8:ffff::/33", "2001:db8:8000::/33"),
            ("0.0.0.0/0", "0.0.0.0/0"),
            ("::/0", "::/0"),
        ] {
            assert_eq!(Network::parse(text).unwrap().to_string(), normal, "{text}");
        }
        for text in [
            "",
            "shop.example.com",
            "203.0.113.7/33",
            "203.0.113.7/",
            "203.0.113.7/+8",
            "203.0.113.7/24/8",
            "203.0.113",
            "2001:db8::/129",
            "fe80::1%eth0",
            "203.0.113.7;",
            "203.0.113.7 }",
            "::ffff:203.0.113.7",
        ] {
            assert!(Network::parse(text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn the_wire_takes_only_the_normal_form() {
        for text in ["203.0.113.7", "203.0.113.7/24", "2001:DB8::/32", " 203.0.113.0/24"] {
            assert!(serde_json::from_value::<Network>(text.into()).is_err(), "{text:?}");
        }
        let wire = serde_json::json!({ "proxies": ["203.0.113.0/24", "2001:db8::/32"] });
        let arrival: Arrival = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(arrival, proxies(&["203.0.113.0/24", "2001:db8::/32"]));
        assert_eq!(serde_json::to_value(arrival).unwrap(), wire);
        assert_eq!(serde_json::to_value(Arrival::Cloudflare).unwrap(), "cloudflare");
    }

    #[test]
    fn a_network_knows_who_is_inside() {
        let inside = |network: &str, address: &str| Network::parse(network).unwrap().contains(address.parse().unwrap());
        assert!(inside("203.0.113.0/24", "203.0.113.255"));
        assert!(!inside("203.0.113.0/24", "203.0.114.0"));
        assert!(inside("2a06:98c0::/29", "2a06:98c7:ffff::1"));
        assert!(!inside("2a06:98c0::/29", "2a06:98c8::1"));
        assert!(!inside("0.0.0.0/0", "::1") && inside("0.0.0.0/0", "203.0.113.7"));
    }

    #[test]
    fn a_proxy_of_ones_own_is_a_network_that_nobody_else_is_in() {
        for good in ["203.0.113.7", "10.0.0.0/8", "2001:db8::/32", "2001::/16", "fd00::/16"] {
            assert_eq!(proxies(&[good]).validate(), Ok(()), "{good}");
        }
        for (bad, why) in [
            ("0.0.0.0/0", "whole internet"),
            ("203.0.0.0/7", "too large"),
            ("::/0", "whole internet"),
            ("2001::/15", "too large"),
            ("127.0.0.1", "this server itself"),
            ("::1", "this server itself"),
            ("169.254.169.254", "no network"),
            ("0.0.0.0/8", "no network"),
            ("224.0.0.0/8", "no network"),
            ("fe80::/16", "no network"),
        ] {
            let error = proxies(&["203.0.113.7", bad]).validate().unwrap_err().to_string();
            assert!(error.contains(why), "{bad}: {error}");
        }
        assert_eq!(Arrival::Proxies(vec![]).validate(), Err(NetworkError::None));
        let many = |count: u32| {
            let network = |n| Network::parse(&Ipv4Addr::from_bits(0xcb00_7100 + n).to_string()).unwrap();
            Arrival::Proxies((0..count).map(network).collect()).validate()
        };
        assert_eq!(many(50), Ok(()));
        assert_eq!(many(51), Err(NetworkError::TooMany));
    }

    #[test]
    fn private_networks_are_known() {
        for (network, private) in [
            ("10.1.0.0/16", true),
            ("172.31.0.0/16", true),
            ("172.32.0.0/16", false),
            ("192.168.1.7", true),
            ("100.64.0.1", true),
            ("fd12::/32", true),
            ("203.0.113.0/24", false),
            ("2001:db8::/32", false),
        ] {
            assert_eq!(Network::parse(network).unwrap().is_private(), private, "{network}");
        }
    }

    #[test]
    fn the_list_that_comes_with_sokmo_is_whole() {
        let list = CloudflareNetworks::default();
        assert_eq!((list.ipv4.len(), list.ipv6.len()), (15, 7));
        assert_eq!(list.follows(&list), Ok(()));
        assert!(list.contains("104.16.0.1".parse().unwrap()));
        assert!(list.contains("2606:4700::1".parse().unwrap()));
        assert!(!list.contains("203.0.113.7".parse().unwrap()));
    }

    #[test]
    fn a_bad_list_never_follows_a_good_one() {
        let good = CloudflareNetworks::default();
        let with = |ipv4: &[&str], ipv6: &[&str]| {
            let read = |all: &[&str]| all.iter().map(|network| Network::parse(network).unwrap()).collect();
            let (mut v4, mut v6): (Vec<_>, Vec<_>) = (read(ipv4), read(ipv6));
            v4.extend(&good.ipv4);
            v6.extend(&good.ipv6);
            CloudflareNetworks { ipv4: v4, ipv6: v6 }
        };
        assert_eq!(with(&["203.0.113.0/24"], &["2001:db8::/32"]).follows(&good), Ok(()));

        for wrong in [
            "104.0.0.0/7",
            "10.0.0.0/8",
            "127.0.0.0/8",
            "0.0.0.0/0",
            "192.168.0.0/16",
            "2001:db8::/32",
        ] {
            let error = with(&[wrong], &[]).follows(&good).unwrap_err();
            assert!(matches!(error, ListError::Network(_)), "{wrong}: {error}");
        }
        for wrong in ["2400::/18", "::1", "fd00::/19", "fe80::/19", "203.0.113.0/24"] {
            let error = with(&[], &[wrong]).follows(&good).unwrap_err();
            assert!(matches!(error, ListError::Network(_)), "{wrong}: {error}");
        }

        let cut = |v4: usize, v6: usize| CloudflareNetworks {
            ipv4: good.ipv4[..v4].to_vec(),
            ipv6: good.ipv6[..v6].to_vec(),
        };
        assert_eq!(cut(8, 4).follows(&good), Ok(()));
        assert_eq!(cut(7, 7).follows(&good), Err(ListError::Short("IPv4", 7, 15)));
        assert_eq!(cut(15, 3).follows(&good), Err(ListError::Short("IPv6", 3, 7)));
        assert_eq!(cut(0, 7).follows(&good), Err(ListError::Empty("IPv4")));
        assert_eq!(cut(15, 0).follows(&good), Err(ListError::Empty("IPv6")));
        // The same network eight times is one network.
        let mut one = good.clone();
        one.ipv4 = vec![good.ipv4[0]; 8];
        assert_eq!(one.follows(&good), Err(ListError::Twice(good.ipv4[0])));
        let mut long = good.clone();
        long.ipv4 = good.ipv4.repeat(40);
        assert_eq!(long.follows(&good), Err(ListError::Long));
    }

    #[test]
    fn only_what_cloudflare_publishes_is_read() {
        let answer = br#"{"result":{"ipv4_cidrs":["173.245.48.0/20"],"ipv6_cidrs":["2400:cb00::/32"],"etag":"38f7"},
            "success":true,"errors":[],"messages":[]}"#;
        let list = CloudflareNetworks::published(answer).unwrap();
        assert_eq!(
            list.all().map(ToString::to_string).collect::<Vec<_>>(),
            ["173.245.48.0/20", "2400:cb00::/32"]
        );
        for bad in [
            &b""[..],
            b"<html>Sign in to this network</html>",
            br#"{"result":{"ipv4_cidrs":["173.245.48.0/20"]},"success":true}"#,
            br#"{"result":{"ipv4_cidrs":["173.245.48.0/20;"],"ipv6_cidrs":[]},"success":true}"#,
            br#"{"result":{"ipv4_cidrs":[],"ipv6_cidrs":[]},"success":false}"#,
        ] {
            assert_eq!(CloudflareNetworks::published(bad), Err(ListError::Unreadable));
        }
    }
}
