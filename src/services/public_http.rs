use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};

use laravel::config::app::Environment;
use laravel::container::singleton;
use laravel::http::client::PendingRequest;
use laravel::task;
use url::{Host, Url};

use crate::config::sokmo::Sokmo;

#[derive(Debug, thiserror::Error)]
pub enum ResolveError {
    #[error("Private or local address")]
    Blocked,
    #[error("Host lookup failed")]
    Lookup,
    #[error("Could not resolve {0}")]
    Unresolved(String),
}

#[derive(Default)]
pub struct Resolver {
    answers: Option<Vec<IpAddr>>,
    silent: bool,
}

#[singleton]
async fn resolver() -> laravel::Result<Resolver> {
    Ok(Resolver::default())
}

impl Resolver {
    pub fn fake(answers: Vec<IpAddr>) -> Self {
        Self {
            answers: Some(answers),
            silent: false,
        }
    }

    /// For tests: a look-up that never ends.
    pub fn silent() -> Self {
        Self {
            answers: None,
            silent: true,
        }
    }

    pub async fn resolve(&self, url: &Url) -> Result<PublicHost, ResolveError> {
        let name = match url.host() {
            Some(Host::Ipv4(ip)) if is_public_ip(ip.into()) => return Ok(PublicHost(None)),
            Some(Host::Ipv6(ip)) if is_public_ip(ip.into()) => return Ok(PublicHost(None)),
            Some(Host::Domain(name)) if !is_local_name(name) => name,
            _ => return Err(ResolveError::Blocked),
        };
        let port = url.port_or_known_default().unwrap_or(443);
        let addresses = self.lookup(name, port).await?;
        let Some(&first) = addresses.first() else {
            return Err(ResolveError::Unresolved(name.to_owned()));
        };
        if addresses.iter().any(|address| !is_public_ip(address.ip())) {
            return Err(ResolveError::Blocked);
        }
        Ok(PublicHost(Some((name.to_owned(), first))))
    }

    async fn lookup(&self, name: &str, port: u16) -> Result<Vec<SocketAddr>, ResolveError> {
        if self.silent {
            return std::future::pending().await;
        }
        if let Some(answers) = &self.answers {
            return Ok(answers.iter().map(|&ip| SocketAddr::new(ip, port)).collect());
        }
        let name = name.to_owned();
        task::spawn_blocking(move || {
            (name.as_str(), port)
                .to_socket_addrs()
                .map(Iterator::collect)
                .unwrap_or_default()
        })
        .await
        .map_err(|_| ResolveError::Lookup)
    }
}

pub struct PublicHost(Option<(String, SocketAddr)>);

impl PublicHost {
    pub fn pin(&self, request: PendingRequest) -> PendingRequest {
        match self.0.clone() {
            Some((name, address)) => request.configure_transport(move |transport| transport.resolve(&name, address)),
            None => request,
        }
    }
}

/// Whether an address is on the public internet, not loopback, private, link-local (cloud
/// metadata lives there), shared, multicast or reserved.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => {
            if let Some(v4) = inner_v4(ip) {
                return is_public_v4(v4);
            }
            let segments = ip.segments();
            !(ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || (segments[0] & 0xfe00) == 0xfc00
                || (segments[0] & 0xffc0) == 0xfe80
                || (segments[0] & 0xffc0) == 0xfec0)
        }
    }
}

/// The IPv4 address that one of IPv6 leads to: a mapped one, NAT64 (64:ff9b::/96) and 6to4 (2002::/16).
fn inner_v4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    let embedded = |high: u16, low: u16| Ipv4Addr::from((u32::from(high) << 16) | u32::from(low));
    match ip.segments() {
        [0x64, 0xff9b, 0, 0, 0, 0, high, low] | [0x2002, high, low, ..] => Some(embedded(high, low)),
        _ => ip.to_ipv4_mapped(),
    }
}

/// Which addresses the panel connects to because a team says that its server or its site is there.
#[derive(Clone, Copy, Debug)]
pub struct Reach {
    /// The panel's own machine. Only while somebody develops Sokmo. A panel that looks after its own server
    /// (sokmo#493) gets its exception here.
    pub own: bool,
    /// Private networks: `SOKMO_PRIVATE_SERVERS`.
    pub private: bool,
}

impl Reach {
    pub fn of_panel() -> Self {
        let config = laravel::config();
        Self {
            own: matches!(config.app.env, Environment::Local | Environment::Testing),
            private: config.section::<Sokmo>().private_servers,
        }
    }

    pub fn allows(self, ip: IpAddr) -> bool {
        let v4 = match ip {
            IpAddr::V4(ip) => Some(ip),
            IpAddr::V6(ip) => inner_v4(ip),
        };
        let own = v4.map_or_else(|| ip.is_loopback(), |ip| ip.is_loopback());
        let private = v4.map_or_else(|| is_unique_local(ip), is_private_v4);
        !gives_credentials(ip)
            && (v4.map_or_else(|| is_own_public(ip), is_public_v4) || self.own && own || self.private && private)
    }
}

/// Whether a cloud answers there with facts and keys of the machine that asks. No server of anybody has one of these.
pub fn gives_credentials(ip: IpAddr) -> bool {
    const V4: [[u8; 4]; 5] = [
        [169, 254, 169, 254],
        [169, 254, 170, 2],
        [168, 63, 129, 16],
        [100, 100, 100, 200],
        [192, 0, 0, 192],
    ];
    match ip {
        IpAddr::V4(ip) => V4.contains(&ip.octets()),
        IpAddr::V6(ip) => match inner_v4(ip) {
            Some(ip) => V4.contains(&ip.octets()),
            None => matches!(
                ip.segments(),
                [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, _]
                    | [0xfd20, 0x00ce, 0, 0, 0, 0, 0, 0x0254]
                    | [0xfd00, 0x00c1, 0, 0, 0, 0, 0xa9fe, 0xa9fe]
                    | [0xfd00, 0x0042, 0, 0, 0, 0, 0, 0x0042]
            ),
        },
    }
}

fn is_unique_local(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V6(ip) if ip.segments()[0] & 0xfe00 == 0xfc00)
}

fn is_private_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    ip.is_private() || (a == 100 && (64..128).contains(&b))
}

/// Whether a machine can have this address as its own on the internet.
pub fn is_own_public(address: IpAddr) -> bool {
    let given_out = match address {
        IpAddr::V4(_) => true,
        // Only 2000::/3 is. The rest is mapped, translated or reserved.
        IpAddr::V6(ip) => ip.segments()[0] & 0xe000 == 0x2000,
    };
    given_out && is_public_ip(address)
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();

    !(a == 0
        || ip.is_loopback()
        || is_private_v4(ip)
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (18..20).contains(&b))
        || a >= 240)
}

/// Names that point inside the network: `localhost`, single labels such as `redis`, and
/// suffixes such as `.internal` and `.local`.
pub fn is_local_name(name: &str) -> bool {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    let local_suffixes = [
        ".localhost",
        ".local",
        ".internal",
        ".lan",
        ".home.arpa",
        ".localdomain",
    ];

    name == "localhost" || !name.contains('.') || local_suffixes.iter().any(|suffix| name.ends_with(suffix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_is_never_the_panel_itself_and_can_be_in_a_private_network() {
        let home = Reach {
            own: false,
            private: true,
        };
        let hosted = Reach { private: false, ..home };
        let allowed = |reach: Reach, ip: &str| reach.allows(ip.parse().unwrap());
        for ip in ["203.0.113.7", "2001:db8::7", "2606:4700:4700::1111", "64:ff9b::808:808"] {
            assert!(allowed(home, ip) && allowed(hosted, ip), "{ip}");
        }
        for ip in [
            "10.0.0.4",
            "172.16.0.2",
            "192.168.1.9",
            "100.64.0.8",
            "fd12:3456::1",
            "::ffff:10.0.0.4",
        ] {
            assert!(allowed(home, ip) && !allowed(hosted, ip), "{ip}");
        }
        let own = Reach { own: true, ..home };
        for ip in ["127.0.0.1", "127.8.8.8", "::1", "::ffff:127.0.0.1"] {
            assert!(allowed(own, ip) && !allowed(home, ip), "{ip}");
        }
        for ip in [
            "0.0.0.0",
            "0.0.0.7",
            "169.254.169.254",
            "169.254.7.7",
            "224.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::7f00:1",
            "fe80::1",
            "ff02::1",
            "64:ff9b::a9fe:a9fe",
            "64:ff9b:1::a00:4",
            "fd00:ec2::254",
            "fd20:ce::254",
            "100.100.100.200",
            "168.63.129.16",
        ] {
            assert!(!allowed(own, ip) && !allowed(hosted, ip), "{ip}");
        }
        assert!(!gives_credentials("10.0.0.4".parse().unwrap()));
        assert!(!gives_credentials("169.254.7.7".parse().unwrap()));
    }

    #[test]
    fn destinations_exclude_local_and_embedded_private_addresses() {
        for ip in [
            "::ffff:127.0.0.1",
            "64:ff9b::a9fe:a9fe",
            "2002:7f00::",
            "100.64.0.1",
            "0.0.0.0",
        ] {
            assert!(!is_public_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "2606:4700:4700::1111", "64:ff9b::808:808"] {
            assert!(is_public_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["64:ff9b::808:808", "::ffff:8.8.8.8", "::5", "fd00::1", "10.0.0.4"] {
            assert!(!is_own_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "2606:4700:4700::1111"] {
            assert!(is_own_public(ip.parse().unwrap()), "{ip}");
        }
        for name in ["foo.internal", "localhost.", "Foo.INTERNAL."] {
            assert!(is_local_name(name), "{name}");
        }
        assert!(!is_local_name("hooks.example.com"));
    }
}
