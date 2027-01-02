//! Where the settings of an app lead: to the Redis from Sokmo, to another one, or only the app can say it. The socket
//! decides, and not how somebody wrote the address.

use sokmo_engine::redis;

use super::settings::{App, CACHE, CLIENT, HOST, PASSWORD, PORT, QUEUE, SESSIONS, URL, USERNAME};
use crate::models::{Runtime, environment_key};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Ours,
    /// Another Redis, or none.
    Elsewhere,
    /// Perhaps to ours. Whoever wants to delete it has to wait then.
    Unsure,
}

impl App<'_> {
    pub fn link(&self) -> Link {
        if self.is_set(URL) {
            // Laravel for PHP takes the address apart in its own way, so a socket in there is never sure.
            return match self.value(URL) {
                None => Link::Unsure,
                Some(url) if self.runtime != Runtime::Php && self.is_socket(&url) => Link::Ours,
                Some(url) if self.mentions(&url) => Link::Unsure,
                Some(_) => Link::Elsewhere,
            };
        }
        if self.runtime != Runtime::Php || !self.is_set(HOST) {
            return Link::Elsewhere;
        }
        match self.value(HOST) {
            None => Link::Unsure,
            Some(host) if host == redis::socket(self.slug) => {
                let usual = self.is(PORT, "0") && self.is(CLIENT, "phpredis");
                if usual && !self.is_set(USERNAME) && !self.is_set(PASSWORD) {
                    Link::Ours
                } else {
                    Link::Unsure
                }
            }
            Some(host) if self.mentions(&host) => Link::Unsure,
            Some(_) => Link::Elsewhere,
        }
    }

    /// Whether the app reaches the Redis that Sokmo made for it.
    pub fn is_connected(&self) -> bool {
        self.link() == Link::Ours
    }

    /// Such as `redis+unix:///run/shop-redis/redis.sock?db=2`.
    fn is_socket(&self, url: &str) -> bool {
        url::Url::parse(url)
            .is_ok_and(|url| matches!(url.scheme(), "redis+unix" | "unix") && url.path() == redis::socket(self.slug))
    }

    pub(super) fn mentions(&self, text: &str) -> bool {
        let socket = redis::socket(self.slug);
        let folder = socket.rsplit_once('/').map_or(&*socket, |(folder, _)| folder);
        text.match_indices(folder)
            .any(|(at, _)| matches!(text[at + folder.len()..].chars().next(), None | Some('/')))
    }

    /// The keys that may still lead to this Redis after Sokmo took its own lines out.
    pub fn still_leads(&self) -> Vec<&str> {
        let goes: Vec<&str> = self.address_lines().collect();
        let mut keys = Vec::new();
        match self.link() {
            Link::Unsure => keys.push(if self.is_set(URL) { URL } else { HOST }),
            Link::Ours => keys.extend([CACHE, QUEUE, SESSIONS].into_iter().filter(|key| self.unresolved(key))),
            Link::Elsewhere => {}
        }
        for line in self.environment.lines() {
            let Some(key) = environment_key(line).filter(|key| !goes.contains(key)) else {
                continue;
            };
            // A line can take the address over from another one.
            let taken = goes
                .iter()
                .any(|name| line.contains(&format!("${{{name}")) || line.contains(&format!("${name}")));
            if (taken || self.mentions(line)) && !keys.contains(&key) {
                keys.push(key);
            }
        }
        keys
    }

    /// The lines with the address of this Redis that a removal takes out.
    pub(super) fn address_lines(&self) -> impl Iterator<Item = &'static str> {
        let connected = self.is_connected();
        self.socket().into_iter().filter_map(move |(key, ours)| {
            let ours = ours?;
            (connected && self.has(key) || self.is(key, &ours)).then_some(key)
        })
    }
}
