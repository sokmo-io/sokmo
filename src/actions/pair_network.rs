//! Whether two servers that somebody already had share a private network.
//!
//! Addresses prove nothing: two networks can use the same ones, and then the machine that answers is a
//! stranger's. So the database server waits on its private address with a random word, and only an app
//! server that brings back that word has really reached it.

use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use laravel::model::update;
use sokmo_engine::RemoteCommand;
use sokmo_engine::agent::{PROOF_PORTS, PROOF_WAIT, RemoteDatabase, private_pair};

use crate::models::{Opening, Server, Site};
use crate::services::commands;
use crate::services::remote::Connection;

/// Each one that does not work takes the time of [`PROOF_WAIT`].
const MOST_TRIES: usize = 3;

/// What the two servers said.
pub(super) enum Shared {
    Yes(Opening),
    No,
    /// The agent of the database server does not know the question.
    OldAgent,
}

/// Looks at the addresses that both servers have now, and tries those that can belong together. A pair of
/// addresses that worked is saved on both servers, so an address that came later counts from now on.
pub(super) async fn find(
    [from, to]: [&Connection; 2],
    app: &mut Server,
    database: &mut Server,
) -> laravel::Result<Shared> {
    let (mut sources, mut addresses) = (addresses_of(from, app).await, addresses_of(to, database).await);
    // A site that is there already comes from the saved address, so that one stays.
    if comes_privately(app).await? {
        sources.retain(|ip| Some(IpAddr::V4(*ip)) == app.private_ip_address);
    }
    if comes_privately(database).await? {
        addresses.retain(|ip| Some(IpAddr::V4(*ip)) == database.private_ip_address);
    }
    for way in ways(&sources, &addresses).into_iter().take(MOST_TRIES) {
        match prove(from, to, way).await? {
            Shared::Yes(way) => {
                save(app, way.source).await?;
                save(database, way.address).await?;
                return Ok(Shared::Yes(way));
            }
            Shared::OldAgent => return Ok(Shared::OldAgent),
            Shared::No => {}
        }
    }
    Ok(Shared::No)
}

async fn save(server: &mut Server, address: IpAddr) -> laravel::Result<()> {
    if server.private_ip_address != Some(address) {
        update!(server {
            private_ip_address: Some(address)
        })
        .await?;
    }
    Ok(())
}

/// Whether a site on this server, or with its data on it, uses a private network.
async fn comes_privately(server: &Server) -> laravel::Result<bool> {
    Site::query()
        .filter(Site::server_id.eq(server.id) | Site::database_server_id.eq(server.id))
        .filter(Site::database_network.eq("private"))
        .exists()
        .await
}

/// The private addresses that a server has right now, the saved one first. Without an answer only that one.
async fn addresses_of(connection: &Connection, server: &Server) -> Vec<Ipv4Addr> {
    let saved = match server.private_ip_address {
        Some(IpAddr::V4(ip)) => Some(ip),
        _ => None,
    };
    let command = RemoteCommand {
        key: "network.addresses".into(),
        display: "Read the private addresses".into(),
        script: "/usr/sbin/ip -o -4 route show default; /usr/sbin/ip -o -4 address show up scope global".into(),
        stdin: None,
        timeout: Duration::from_secs(12),
    };
    let mut found = match commands::capture_data(&*connection.runner, &command).await {
        Ok(output) if output.succeeded => private_addresses(&output.lines),
        _ => saved.into_iter().collect(),
    };
    found.sort_by_key(|ip| Some(*ip) != saved);
    found
}

/// Networks that a server has with itself, for containers and virtual machines.
fn inside(device: &str) -> bool {
    [
        "docker", "br-", "veth", "virbr", "lxdbr", "lxcbr", "cni", "flannel", "podman",
    ]
    .iter()
    .any(|start| device.starts_with(start))
}

/// The private addresses from `ip`. One beside the way to the internet comes first: that is what a private
/// network usually has.
fn private_addresses(lines: &[String]) -> Vec<Ipv4Addr> {
    let mut outside = Vec::new();
    let mut found = Vec::new();
    for line in lines {
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.first() == Some(&"default") {
            let device = words.iter().position(|word| *word == "dev");
            outside.extend(device.and_then(|at| words.get(at + 1).copied()));
            continue;
        }
        let [_, device, "inet", address, ..] = words[..] else {
            continue;
        };
        let address = address.split('/').next().and_then(|ip| ip.parse::<Ipv4Addr>().ok());
        let device = device.split('@').next().unwrap_or(device);
        if let Some(address) = address.filter(|ip| ip.is_private() && !inside(device)) {
            found.push((outside.contains(&device), address));
        }
    }
    found.sort_by_key(|(outside, _)| *outside);
    found.into_iter().map(|(_, address)| address).collect()
}

fn ways(sources: &[Ipv4Addr], addresses: &[Ipv4Addr]) -> Vec<Opening> {
    let every = sources
        .iter()
        .flat_map(|source| addresses.iter().map(move |ip| (*source, *ip)));
    every
        .map(|(source, address)| (IpAddr::V4(source), IpAddr::V4(address)))
        .filter(|(source, address)| private_pair(*source, *address))
        .map(|(source, address)| Opening {
            source,
            address,
            public: false,
        })
        .collect()
}

async fn prove(from: &Connection, to: &Connection, way: Opening) -> laravel::Result<Shared> {
    let word = laravel::str::random(32);
    let last = u16::try_from(laravel::str::uuid().as_u128() % PROOF_PORTS.len() as u128).unwrap_or_default();
    let port = PROOF_PORTS.start() + last;
    let wait = RemoteDatabase::Prove {
        source: way.source,
        address: way.address,
        port,
        word: word.clone(),
    }
    .command()?;
    let fetch = fetch(way.address, port);
    let (waited, fetched) = tokio::join!(
        commands::capture(&*to.runner, &wait),
        commands::capture_data(&*from.runner, &fetch),
    );
    if waited.is_ok_and(|output| super::server_pairs::unknown_request(&output)) {
        return Ok(Shared::OldAgent);
    }
    let proven = fetched.is_ok_and(|output| output.succeeded && output.lines.iter().any(|line| line.trim() == word));
    Ok(if proven { Shared::Yes(way) } else { Shared::No })
}

/// Reads one line there. It starts before the other server listens, so it tries for a while.
fn fetch(address: IpAddr, port: u16) -> RemoteCommand {
    let wait = PROOF_WAIT.as_secs() - 5;
    let script = format!(
        "import socket, sys, time
end = time.monotonic() + {wait}
while time.monotonic() < end:
    try:
        with socket.create_connection((\"{address}\", {port}), 2) as s:
            word = s.recv(64).decode(\"ascii\", \"replace\")
            if word:
                sys.exit(print(word))
    except OSError:
        pass
    time.sleep(0.5)
sys.exit(1)"
    );
    RemoteCommand {
        key: "network.fetch".into(),
        display: "Fetch the word of the database server".into(),
        script: format!("exec /usr/bin/timeout {} /usr/bin/python3 -c '{script}'", wait + 5),
        stdin: None,
        timeout: PROOF_WAIT + Duration::from_secs(10),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    #[test]
    fn the_private_addresses_of_a_server_come_in_the_order_to_try() {
        let found = private_addresses(&lines(
            "default via 172.31.0.1 dev ens5 proto dhcp src 172.31.4.9 metric 100
2: ens5    inet 172.31.4.9/20 metric 100 brd 172.31.15.255 scope global dynamic ens5\\       valid_lft 3000sec
3: ens6@if2    inet 10.0.0.7/24 brd 10.0.0.255 scope global ens6\\       valid_lft forever
4: docker0    inet 172.17.0.1/16 brd 172.17.255.255 scope global docker0\\       valid_lft forever
5: eth9    inet 203.0.113.9/24 scope global eth9
6: br-1f2e    inet 172.18.0.1/16 scope global br-1f2e
nonsense",
        ));
        assert_eq!(found, [Ipv4Addr::new(10, 0, 0, 7), Ipv4Addr::new(172, 31, 4, 9)]);
        assert!(private_addresses(&[]).is_empty());
    }

    #[test]
    fn only_addresses_that_can_belong_together_are_tried() {
        let ip = |text: &str| text.parse::<Ipv4Addr>().unwrap();
        let tried = ways(
            &[ip("10.0.0.7"), ip("172.31.4.9")],
            &[ip("10.0.0.7"), ip("10.0.0.8"), ip("10.9.0.8"), ip("172.31.4.10")],
        );
        let tried: Vec<_> = tried
            .iter()
            .map(|way| (way.source.to_string(), way.address.to_string()))
            .collect();
        assert_eq!(
            tried,
            [("10.0.0.7", "10.0.0.8"), ("172.31.4.9", "172.31.4.10")].map(|(a, b)| (a.to_owned(), b.to_owned()))
        );
        assert!(tried.iter().all(|_| PROOF_PORTS.contains(&61000)));
    }

    #[test]
    fn the_word_is_read_from_whoever_answers() {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let answer = std::thread::spawn(move || {
            // The first one hangs up without a word.
            drop(listener.accept().unwrap());
            listener.accept().unwrap().0.write_all(b"word\n").unwrap();
        });
        let command = fetch("127.0.0.1".parse().unwrap(), port);
        // This machine may not have `timeout`.
        let script = command.script.split_once("/usr/bin/python3").unwrap().1;
        let output = std::process::Command::new("bash")
            .args(["-c", &format!("exec python3{script}")])
            .output()
            .unwrap();
        answer.join().unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "word", "{output:?}");
    }
}
