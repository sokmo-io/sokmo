use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::time::Duration;

use laravel::config::app::Environment;
use laravel::container::singleton;
use laravel::http::client::PendingRequest;
use laravel::http::client::reqwest::ClientBuilder;
use laravel::task;
use tokio::time::Instant;
use url::{Host, Url};

use crate::config::sokmo::Sokmo;

/// How long the client waits for a connection when a request may take longer.
const LONGEST_CONNECT: Duration = Duration::from_secs(10);

/// How many addresses of IPv4, and how many of IPv6, a request tries.
const MOST_TRIED: usize = 3;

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
    // The names in the demo are examples: none has an address.
    if laravel::config().section::<Sokmo>().demo {
        return Ok(Resolver::fake(vec![]));
    }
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
        self.resolve_where(url, |_, ip| is_public_ip(ip)).await
    }

    /// For the storage of a team. A cloud can lead its own storage through its private network.
    pub async fn resolve_storage(&self, url: &Url) -> Result<PublicHost, ResolveError> {
        let secure = url.scheme() == "https";
        self.resolve_where(url, |name, ip| {
            is_public_ip(ip) || secure && is_cloud_storage(name) && is_private_storage(ip)
        })
        .await
    }

    async fn resolve_where(
        &self,
        url: &Url,
        allowed: impl Fn(&str, IpAddr) -> bool,
    ) -> Result<PublicHost, ResolveError> {
        let name = match url.host() {
            Some(Host::Ipv4(ip)) if is_public_ip(ip.into()) => return Ok(PublicHost(None)),
            Some(Host::Ipv6(ip)) if is_public_ip(ip.into()) => return Ok(PublicHost(None)),
            Some(Host::Domain(name)) if !is_local_name(name) => name,
            _ => return Err(ResolveError::Blocked),
        };
        let port = url.port_or_known_default().unwrap_or(443);
        let addresses = self.lookup(name, port).await?;
        if addresses.is_empty() {
            return Err(ResolveError::Unresolved(name.to_owned()));
        }
        // Also one that is not tried later.
        if addresses.iter().any(|address| !allowed(name, address.ip())) {
            return Err(ResolveError::Blocked);
        }
        Ok(PublicHost(Some((name.to_owned(), first_few(addresses)))))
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

/// The addresses that a request tries, each of them once. They share the time for the connection, so with ten of them
/// a server far away would get too little.
pub fn first_few(addresses: impl IntoIterator<Item = SocketAddr>) -> Vec<SocketAddr> {
    let mut few = Vec::new();
    for address in addresses {
        let same_kind = few
            .iter()
            .filter(|kept: &&SocketAddr| kept.is_ipv4() == address.is_ipv4());
        if same_kind.count() < MOST_TRIED && !few.contains(&address) {
            few.push(address);
        }
    }
    few
}

/// How long all addresses together may take, for a request that has to be done then.
pub fn time_to_connect(until: Instant) -> Duration {
    until.duration_since(Instant::now()).min(LONGEST_CONNECT)
}

/// A name with the addresses that were checked. None for a URL that has an address and no name.
pub struct PublicHost(Option<(String, Vec<SocketAddr>)>);

impl PublicHost {
    /// This name at these addresses, whatever the DNS says about it now. None when one of them is not public.
    pub fn at(name: &str, addresses: &[IpAddr]) -> Option<Self> {
        let public = !addresses.is_empty() && addresses.iter().all(|address| is_public_ip(*address));
        // With port 0 the client takes the one of the URL: 80 for http, 443 for https.
        let addresses = addresses.iter().map(|address| SocketAddr::new(*address, 0));
        public.then(|| Self(Some((name.to_owned(), first_few(addresses)))))
    }

    /// The addresses that a request tries, in this order. None for a URL that has an address and no name.
    pub fn addresses(&self) -> impl Iterator<Item = IpAddr> + '_ {
        self.0.iter().flat_map(|(_, found)| found.iter().map(SocketAddr::ip))
    }

    /// The request goes only to an address that was checked, without a second lookup. When one takes no connection,
    /// the client tries the next. `until` is when the whole request has to be done. A lookup that belongs to the same
    /// limit has used some of the time already.
    pub fn pin(&self, request: PendingRequest, until: Instant) -> PendingRequest {
        let host = Self(self.0.clone());
        request.configure_transport(move |transport| host.prepare(transport, until))
    }

    fn prepare(&self, transport: ClientBuilder, until: Instant) -> ClientBuilder {
        match &self.0 {
            // The client divides the time for the connection by the number of addresses. With more time than the
            // request has, the first one would take all of it.
            Some((name, addresses)) => transport
                .connect_timeout(time_to_connect(until))
                .resolve_to_addrs(name, addresses),
            None => transport,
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

/// DigitalOcean answers a droplet that asks for a Space of its region with a private address. Only DigitalOcean can
/// have a certificate for these names, so nothing else in that network gets a request.
pub(crate) fn is_cloud_storage(name: &str) -> bool {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    name.ends_with(".digitaloceanspaces.com")
}

fn is_private_storage(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(v4) if v4.is_private()) && !gives_credentials(ip)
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
    fn a_name_is_asked_only_at_a_public_address() {
        let address =
            |host: Option<PublicHost>| host.and_then(|host| host.0).map(|(name, found)| (name, found[0].ip()));
        let public: IpAddr = "203.0.113.7".parse().unwrap();
        let expected = Some(("shop.example.com".to_owned(), public));
        assert_eq!(address(PublicHost::at("shop.example.com", &[public])), expected);
        for ip in ["127.0.0.1", "10.0.0.4", "169.254.169.254", "::1"] {
            let private = ip.parse().unwrap();
            assert!(PublicHost::at("shop.example.com", &[private]).is_none(), "{ip}");
            assert!(PublicHost::at("shop.example.com", &[public, private]).is_none(), "{ip}");
        }
        assert!(PublicHost::at("shop.example.com", &[]).is_none());
    }

    fn checked(name: &str, addresses: &[SocketAddr]) -> PublicHost {
        PublicHost(Some((name.to_owned(), addresses.to_vec())))
    }

    /// A server for one request, on this machine.
    async fn answering() -> SocketAddr {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = stream.read(&mut [0; 1024]).await;
            let answer = b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(answer).await;
        });
        address
    }

    /// An address of this machine that never answers a new connection, as a firewall does: nobody takes the ones that
    /// wait, and there is no room for one more. It lasts as long as the sockets.
    async fn silent() -> (SocketAddr, tokio::net::TcpListener, Vec<tokio::net::TcpStream>) {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.bind(SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
        let listener = socket.listen(1).unwrap();
        let address = listener.local_addr().unwrap();
        let mut waiting = Vec::new();
        for _ in 0..64 {
            let next = tokio::net::TcpStream::connect(address);
            match tokio::time::timeout(Duration::from_millis(300), next).await {
                Ok(stream) => waiting.push(stream.unwrap()),
                Err(_) => return (address, listener, waiting),
            }
        }
        panic!("{address} takes every connection");
    }

    /// Nobody can look up this name, so an answer also shows that the client asked nobody.
    #[tokio::test]
    async fn an_address_that_does_not_answer_leaves_time_for_the_next_one() {
        let closed = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let (silent, _listener, _waiting) = silent().await;
        for dead in [closed, silent] {
            let host = checked("shop.example.invalid", &[dead, answering().await]);
            let (start, limit) = (Instant::now(), Duration::from_secs(2));
            let transport = host.prepare(ClientBuilder::new().no_proxy(), start + limit);
            let request = transport.build().unwrap().get("http://shop.example.invalid/");
            let answer = request.timeout(limit).send().await;
            assert_eq!(answer.unwrap().status(), 204, "{dead}");
            // The silent one had its half.
            assert!(dead == closed || start.elapsed() > limit / 3, "{dead}");
        }
        let client = checked("shop.example.invalid", &[closed])
            .prepare(ClientBuilder::new().no_proxy(), Instant::now() + LONGEST_CONNECT);
        let answer = client
            .build()
            .unwrap()
            .get("http://other.example.invalid/")
            .send()
            .await;
        assert!(answer.unwrap_err().is_connect());
    }

    #[tokio::test]
    async fn every_address_is_checked_and_a_few_of_each_kind_are_tried() {
        let url = Url::parse("https://shop.example.com:8443/").unwrap();
        let resolve = async |answers: &[&str]| {
            let answers = answers.iter().map(|ip| ip.parse().unwrap()).collect();
            Resolver::fake(answers).resolve(&url).await
        };
        let kept = |host: PublicHost| host.0.unwrap().1.iter().map(ToString::to_string).collect::<Vec<_>>();
        let two = resolve(&["203.0.113.8", "2001:db8::8"]).await.unwrap();
        assert_eq!(kept(two), ["203.0.113.8:8443", "[2001:db8::8]:8443"]);
        let many = [
            "203.0.113.1",
            "203.0.113.2",
            "203.0.113.3",
            "203.0.113.4",
            "2001:db8::1",
            "203.0.113.5",
        ];
        assert_eq!(
            kept(resolve(&many).await.unwrap()),
            [
                "203.0.113.1:8443",
                "203.0.113.2:8443",
                "203.0.113.3:8443",
                "[2001:db8::1]:8443"
            ]
        );
        // Some resolvers give an address more than once.
        let again = [
            "203.0.113.1",
            "203.0.113.1",
            "203.0.113.1",
            "203.0.113.2",
            "203.0.113.1",
        ];
        assert_eq!(
            kept(resolve(&again).await.unwrap()),
            ["203.0.113.1:8443", "203.0.113.2:8443"]
        );
        // One that would not be tried counts too.
        for private in ["10.0.0.4", "127.0.0.1", "169.254.169.254", "fd00::1", "::ffff:10.0.0.4"] {
            for place in 0..=many.len() {
                let mut answers = many.to_vec();
                answers.insert(place, private);
                let refused = resolve(&answers).await;
                assert!(matches!(refused, Err(ResolveError::Blocked)), "{private} at {place}");
            }
        }
        assert!(matches!(resolve(&[]).await, Err(ResolveError::Unresolved(_))));
    }

    #[tokio::test]
    async fn only_the_storage_of_a_known_cloud_may_have_a_private_address() {
        let ask = async |url: &str, ips: &[&str]| {
            let resolver = Resolver::fake(ips.iter().map(|ip| ip.parse().unwrap()).collect());
            let url = Url::parse(url).unwrap();
            // Everything else that asks for a public address keeps the strict rule.
            let strict = resolver.resolve(&url).await.is_ok();
            (resolver.resolve_storage(&url).await.is_ok(), strict)
        };
        for name in [
            "sgp1.digitaloceanspaces.com",
            "acme.sgp1.digitaloceanspaces.com",
            "SGP1.DigitalOceanSpaces.com.",
        ] {
            let url = format!("https://{name}");
            assert_eq!(ask(&url, &["10.130.255.254"]).await, (true, false), "{name}");
            assert_eq!(
                ask(&url, &["203.0.113.7", "10.130.255.254"]).await,
                (true, false),
                "{name}"
            );
            assert_eq!(ask(&url, &["203.0.113.7"]).await, (true, true), "{name}");
            for ip in [
                "127.0.0.1",
                "169.254.169.254",
                "100.100.100.200",
                "0.0.0.0",
                "::1",
                "fd00::1",
                "::ffff:127.0.0.1",
            ] {
                assert_eq!(ask(&url, &["10.130.255.254", ip]).await, (false, false), "{name} {ip}");
            }
        }
        for url in [
            "http://sgp1.digitaloceanspaces.com",
            "https://digitaloceanspaces.com.example.com",
            "https://evildigitaloceanspaces.com",
            "https://s3.example.com",
            "https://10.130.255.254",
        ] {
            assert_eq!(ask(url, &["10.130.255.254"]).await, (false, false), "{url}");
        }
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
