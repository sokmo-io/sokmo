//! What can be reached from outside, from what listens and what the firewall lets in.

use std::net::IpAddr;

use super::{Firewall, Listener};
use crate::database::DatabaseKind;

/// Who can reach a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Only the server itself, or a private network that it is in.
    Inside,
    /// The firewall refuses everyone.
    Closed,
    /// The firewall lets in only these addresses.
    Named(Vec<String>),
    /// Everyone.
    Everyone,
}

/// Where a program listens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place {
    Local,
    Private,
    Public,
    All,
}

pub(super) fn place(address: &str) -> Place {
    match address.parse::<IpAddr>() {
        Ok(ip) if ip.is_unspecified() => Place::All,
        Ok(ip) if ip.is_loopback() => Place::Local,
        Ok(IpAddr::V4(ip)) => {
            let [a, b, ..] = ip.octets();
            // 100.64/10 is what private networks over the internet hand out.
            let shared = a == 100 && (64..128).contains(&b);
            if ip.is_private() || ip.is_link_local() || shared {
                Place::Private
            } else {
                Place::Public
            }
        }
        Ok(IpAddr::V6(ip)) => match ip.to_ipv4_mapped() {
            Some(v4) => place(&v4.to_string()),
            None if ip.is_unique_local() || ip.is_unicast_link_local() || ip.is_multicast() => Place::Private,
            None => Place::Public,
        },
        // `*`, or something new: better one look too many.
        Err(_) => Place::All,
    }
}

impl Firewall {
    /// Who can reach this program.
    pub fn reach(&self, listener: &Listener) -> Reach {
        if matches!(place(&listener.address), Place::Local | Place::Private) {
            return Reach::Inside;
        }
        // Docker writes its own rules before those of ufw, so ufw does not close its ports.
        if !self.active || listener.program.as_deref() == Some("docker-proxy") {
            return Reach::Everyone;
        }
        let families: &[bool] = match listener.address.parse::<IpAddr>() {
            Ok(IpAddr::V4(_)) => &[false],
            Ok(IpAddr::V6(ip)) if !ip.is_unspecified() => &[true],
            _ => &[false, true],
        };
        let mut named = Vec::new();
        for v6 in families {
            match self.family(listener, *v6) {
                Reach::Everyone => return Reach::Everyone,
                Reach::Named(from) => named.extend(from),
                _ => {}
            }
        }
        if named.is_empty() {
            Reach::Closed
        } else {
            Reach::Named(named)
        }
    }

    fn family(&self, listener: &Listener, v6: bool) -> Reach {
        let protocol = if listener.udp { "udp" } else { "tcp" };
        let mut named = Vec::new();
        let rules = self.rules.iter().filter(|rule| {
            rule.v6 == v6
                && rule.protocol.as_deref().is_none_or(|only| only == protocol)
                && rule
                    .ports
                    .is_none_or(|(first, last)| (first..=last).contains(&listener.port))
        });
        for rule in rules {
            match (&rule.from, &rule.only_on, rule.allow) {
                (None, None, true) => return Reach::Everyone,
                (None, None, false) if named.is_empty() => return Reach::Closed,
                (None, None, false) => return Reach::Named(named),
                (Some(from), _, true) => named.push(from.clone()),
                (None, Some(on), true) => named.push(on.clone()),
                // It takes away from a part of the addresses, never from all.
                (_, _, false) => {}
            }
        }
        if !self.closed {
            Reach::Everyone
        } else if named.is_empty() {
            Reach::Closed
        } else {
            Reach::Named(named)
        }
    }
}

/// The name of the database program behind a port, when it is one.
pub(super) fn database(listener: &Listener) -> Option<&'static str> {
    let by_program = match listener.program.as_deref() {
        Some("postgres") => Some(DatabaseKind::Postgresql.name()),
        Some("mysqld") => Some(DatabaseKind::Mysql.name()),
        Some("mariadbd") => Some(DatabaseKind::Mariadb.name()),
        Some("redis-server") => Some("Redis"),
        Some("valkey-server") => Some("Valkey"),
        Some("mongod") => Some("MongoDB"),
        Some("memcached") => Some("Memcached"),
        _ => None,
    };
    by_program.or_else(|| match listener.port {
        _ if listener.udp => None,
        5432 => Some(DatabaseKind::Postgresql.name()),
        // MariaDB has the same port. Its program says which one it is.
        3306 | 33060 => Some(DatabaseKind::Mysql.name()),
        6379 => Some("Redis"),
        27017 => Some("MongoDB"),
        11211 => Some("Memcached"),
        _ => None,
    })
}

/// A client of the network that waits for the answer of its own provider, not a service.
pub(super) fn asks_for_an_address(listener: &Listener) -> bool {
    listener.udp && matches!(listener.port, 68 | 546)
}
