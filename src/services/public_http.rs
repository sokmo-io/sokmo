use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs};

use laravel::container::singleton;
use laravel::http::client::PendingRequest;
use laravel::task;
use url::{Host, Url};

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
}

#[singleton]
async fn resolver() -> laravel::Result<Resolver> {
    Ok(Resolver::default())
}

impl Resolver {
    pub fn fake(answers: Vec<IpAddr>) -> Self {
        Self { answers: Some(answers) }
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
            if let Some(v4) = ip.to_ipv4_mapped() {
                return is_public_v4(v4);
            }
            let segments = ip.segments();
            let embedded_v4 = |high: u16, low: u16| Ipv4Addr::from((u32::from(high) << 16) | u32::from(low));
            // NAT64 (64:ff9b::/96) and 6to4 (2002::/16) reach an IPv4 address.
            if segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                return is_public_v4(embedded_v4(segments[6], segments[7]));
            }
            if segments[0] == 0x2002 {
                return is_public_v4(embedded_v4(segments[1], segments[2]));
            }

            !(ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || (segments[0] & 0xfe00) == 0xfc00
                || (segments[0] & 0xffc0) == 0xfe80
                || (segments[0] & 0xffc0) == 0xfec0)
        }
    }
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
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || (a == 100 && (64..128).contains(&b))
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
