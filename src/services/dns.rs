use std::net::IpAddr;
use std::time::Duration;

use async_trait::async_trait;
use laravel::container::singleton;
use serde::Serialize;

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

#[derive(Serialize)]
pub struct DnsStatus {
    pub addresses: Vec<IpAddr>,
    pub status: &'static str,
    pub record_type: &'static str,
    pub name: String,
    pub value: IpAddr,
}

pub async fn status(resolver: &dyn Resolver, domain: &str, value: IpAddr) -> laravel::Result<DnsStatus> {
    sokmo_engine::target::validate_domain(domain).map_err(|_| laravel::abort(422))?;
    let mut addresses = tokio::time::timeout(Duration::from_secs(5), resolver.addresses(domain))
        .await
        .map_err(|_| laravel::abort(504))?
        .map_err(|_| laravel::abort(502))?;
    addresses.sort_unstable();
    addresses.dedup();
    let status = if addresses.is_empty() {
        "missing"
    } else if addresses == [value] {
        "matches"
    } else {
        "elsewhere"
    };
    Ok(DnsStatus {
        addresses,
        status,
        record_type: if value.is_ipv4() { "A" } else { "AAAA" },
        name: domain.into(),
        value,
    })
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

    #[tokio::test]
    async fn duplicate_answers_match_but_stray_addresses_do_not() -> laravel::Result<()> {
        let ip = IpAddr::from([203, 0, 113, 5]);
        let ipv6 = "2001:db8::5".parse()?;
        let matching = status(&Answers(vec![ip, ip]), "app.test", ip).await?;
        assert_eq!(matching.status, "matches");
        assert_eq!(matching.record_type, "A");
        assert_eq!(
            status(&Answers(vec![ip, ipv6]), "app.test", ip).await?.status,
            "elsewhere"
        );
        let missing = status(&Answers(vec![]), "app.test", ipv6).await?;
        assert_eq!(missing.status, "missing");
        assert_eq!(missing.record_type, "AAAA");
        assert_eq!(missing.value, ipv6);
        assert!(status(&Answers(vec![]), "bad/path", ip).await.is_err());
        assert!(no_records(&std::io::Error::other("Name or service not known")));
        assert!(!no_records(&std::io::Error::other(
            "Temporary failure in name resolution"
        )));
        Ok(())
    }
}
