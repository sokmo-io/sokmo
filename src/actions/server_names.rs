//! The name of a server that was connected without one.

/// A cloud's own name for the machine, such as `web-1.asia-southeast1-b.c.shop.internal`, says more than a name should.
pub fn from_host(hostname: &str) -> String {
    let full = hostname.to_ascii_lowercase();
    let own = full
        .trim_end_matches('.')
        .strip_suffix(".internal")
        .and_then(|rest| rest.split('.').next());
    own.map(clean)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| clean(&full))
}

fn clean(name: &str) -> String {
    name.replace(['.', '_'], "-")
        .trim_start_matches('-')
        .chars()
        .take(64)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::from_host;

    #[test]
    fn a_server_is_named_after_its_host_without_the_network_of_the_cloud() {
        for (hostname, name) in [
            ("Web_1", "web-1"),
            ("web-1.asia-southeast1-b.c.shop.internal", "web-1"),
            ("ip-10-0-0-4.ec2.internal", "ip-10-0-0-4"),
            ("web-1.asia-southeast1-b.c.shop.internal.", "web-1"),
            ("_.shop.internal", "shop-internal"),
            ("shop.example.com", "shop-example-com"),
            ("internal", "internal"),
            ("web.internal.example.com", "web-internal-example-com"),
        ] {
            assert_eq!(from_host(hostname), name);
        }
    }
}
