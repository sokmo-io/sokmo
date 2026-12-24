//! `cloudflare apply`: the networks that Cloudflare visits servers from. Every site behind Cloudflare takes
//! in one file with them, so a new list changes that file and no site.

use anyhow::{Context, Result, ensure};
use sokmo_engine::{CloudflareNetworks, WebServer};

use crate::host::Host;
use crate::system;

/// The list in the web server's file. On a server without that file, the one that comes with this agent counts.
const STATE: &str = "/var/lib/sokmo/cloudflare.json";

/// Puts a newer list in place. The panel has checked it, and this checks it again: whoever is in it may say
/// who a visitor is. A good one also takes the place of a list that cannot be read.
pub fn apply(host: &impl Host, networks: &CloudflareNetworks) -> Result<()> {
    let web_server = system::web_server(host)?;
    networks.follows(&current(host, web_server).unwrap_or_default())?;
    write(host, web_server, networks)?;
    host.save(STATE, &serde_json::to_vec(networks)?)
}

/// Before the file of a site that takes the list in. When nothing says which list the web server has, its
/// file stays: the list of this agent can be older.
pub fn ready(host: &impl Host, web_server: WebServer) -> Result<()> {
    let list = match current(host, web_server) {
        Err(_) if host.exists(web_server.cloudflare_path())? => return Ok(()),
        Ok(list) => list,
        Err(_) => CloudflareNetworks::default(),
    };
    let text = serde_json::to_string(&list)?;
    if host.config(STATE)?.as_ref() != Some(&text) {
        host.save(STATE, text.as_bytes())?;
    }
    write(host, web_server, &list)
}

/// The list that the web server has. An error when that is not known any more: the panel then sends its own
/// once more.
pub fn current(host: &impl Host, web_server: WebServer) -> Result<CloudflareNetworks> {
    let Some(text) = host.config(STATE)? else {
        ensure!(!host.exists(web_server.cloudflare_path())?, "{STATE} is gone");
        return Ok(CloudflareNetworks::default());
    };
    let list: CloudflareNetworks = serde_json::from_str(&text).with_context(|| format!("Cannot read {STATE}"))?;
    list.follows(&list).with_context(|| format!("Cannot use {STATE}"))?;
    Ok(list)
}

fn write(host: &impl Host, web_server: WebServer, networks: &CloudflareNetworks) -> Result<()> {
    let text = web_server.cloudflare(networks);
    let file = (web_server.cloudflare_path(), Some(text.as_str()));
    system::change_web_server(host, web_server, [file], || Ok(()))
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;

    use super::*;

    #[derive(Default)]
    struct Fake {
        files: RefCell<BTreeMap<String, String>>,
        reject: Cell<bool>,
        reloads: Cell<u32>,
    }

    impl Host for Fake {
        fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            let check = args.contains(&"validate") || args.contains(&"-t");
            ensure!(!(check && self.reject.get()), "rejected");
            if program.ends_with("systemctl") && args[0] == "reload" {
                self.reloads.set(self.reloads.get() + 1);
            }
            Ok(String::new())
        }
        fn exists(&self, path: &str) -> Result<bool> {
            Ok(self.files.borrow().contains_key(path))
        }
        fn config(&self, path: &str) -> Result<Option<String>> {
            Ok(self.files.borrow().get(path).cloned())
        }
        fn install(&self, path: &str, content: Option<&str>) -> Result<()> {
            match content {
                Some(text) => self.files.borrow_mut().insert(path.into(), text.into()),
                None => self.files.borrow_mut().remove(path),
            };
            Ok(())
        }
        fn save(&self, path: &str, data: &[u8]) -> Result<()> {
            self.install(path, Some(std::str::from_utf8(data)?))
        }
    }

    fn server(web_server: WebServer) -> Fake {
        let host = Fake::default();
        host.save(
            "/var/lib/sokmo/web_server.json",
            &serde_json::to_vec(&web_server).unwrap(),
        )
        .unwrap();
        host
    }

    fn newer() -> CloudflareNetworks {
        let mut networks = CloudflareNetworks::default();
        networks.ipv4.push("203.0.112.0/22".parse().unwrap());
        networks
    }

    #[test]
    fn a_new_list_changes_one_file_and_stays_for_the_next_site() {
        for web_server in [WebServer::Caddy, WebServer::Nginx] {
            let host = server(web_server);
            let file = || host.config(web_server.cloudflare_path()).unwrap().unwrap();
            ready(&host, web_server).unwrap();
            assert!(file().contains("173.245.48.0/20") && !file().contains("203.0.112.0/22"));
            assert_eq!(host.reloads.get(), 1);

            apply(&host, &newer()).unwrap();
            assert!(file().contains("203.0.112.0/22"));
            assert_eq!(host.reloads.get(), 2);

            // The next site finds it as it should be, so nothing is loaded.
            ready(&host, web_server).unwrap();
            apply(&host, &newer()).unwrap();
            assert!(file().contains("203.0.112.0/22"));
            assert_eq!(host.reloads.get(), 2);
        }
    }

    #[test]
    fn a_damaged_state_never_brings_the_old_list_back() {
        for web_server in [WebServer::Caddy, WebServer::Nginx] {
            let host = server(web_server);
            let file = || host.config(web_server.cloudflare_path()).unwrap().unwrap();
            apply(&host, &newer()).unwrap();
            host.install(STATE, Some("{\"ipv4\":[")).unwrap();
            ready(&host, web_server).unwrap();
            assert!(file().contains("203.0.112.0/22"));

            // The next list that the panel sends puts it in order.
            apply(&host, &newer()).unwrap();
            assert!(host.config(STATE).unwrap().unwrap().contains("203.0.112.0/22"));

            // Without the file there is nothing good to keep, and a site needs one.
            host.install(STATE, Some("")).unwrap();
            host.install(web_server.cloudflare_path(), None).unwrap();
            ready(&host, web_server).unwrap();
            assert!(file().contains("173.245.48.0/20"));
        }
    }

    #[test]
    fn a_state_that_is_gone_or_wrong_keeps_the_file() {
        for web_server in [WebServer::Caddy, WebServer::Nginx] {
            for state in [
                None,
                Some(r#"{"ipv4":[],"ipv6":[]}"#),
                Some(r#"{"ipv4":["0.0.0.0/0"],"ipv6":["2400:cb00::/32"]}"#),
            ] {
                let host = server(web_server);
                apply(&host, &newer()).unwrap();
                let file = || host.config(web_server.cloudflare_path()).unwrap().unwrap();
                let good = file();
                host.install(STATE, state).unwrap();
                ready(&host, web_server).unwrap();
                assert_eq!(file(), good, "{state:?}");
                assert!(
                    current(&host, web_server).is_err(),
                    "the panel has to hear it: {state:?}"
                );

                apply(&host, &newer()).unwrap();
                assert!(current(&host, web_server).is_ok());
            }
        }
    }

    #[test]
    fn a_bad_list_never_takes_the_place_of_a_good_one() {
        let host = server(WebServer::Nginx);
        apply(&host, &newer()).unwrap();
        let before = host.files.borrow().clone();

        let with = |network: &str| {
            let mut networks = newer();
            networks.ipv4.push(network.parse().unwrap());
            networks
        };
        let mut short = newer();
        short.ipv4.truncate(3);
        let empty = CloudflareNetworks {
            ipv4: Vec::new(),
            ipv6: Vec::new(),
        };
        for bad in [
            empty,
            short,
            with("0.0.0.0/0"),
            with("10.0.0.0/8"),
            with("127.0.0.1/32"),
        ] {
            assert!(apply(&host, &bad).is_err(), "{bad:?}");
            assert_eq!(*host.files.borrow(), before);
        }

        // The web server refuses it: the list of before is on the disk and in the state.
        host.reject.set(true);
        assert!(apply(&host, &with("198.51.96.0/20")).is_err());
        assert_eq!(*host.files.borrow(), before);
    }
}
