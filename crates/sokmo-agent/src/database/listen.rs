//! MySQL for sites on other servers: the addresses where it listens, and the certificate that it shows.
//!
//! The settings file has the addresses, as `listen_addresses` has them for PostgreSQL. MySQL reads them
//! only when it starts. And an address that the server does not have would stop it at that start, so its
//! unit calls [`refresh`] before.

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use sokmo_engine::database::DatabaseKind;

use super::{Program, ask, drop_in, look, other};
use crate::SYSTEMCTL;
use crate::host::Host;
use crate::remote_db;
use crate::system::mysql_config::{self, TLS};
use crate::system::start_again::clear_tries;

const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

#[derive(Deserialize)]
struct Interface {
    #[serde(default)]
    addr_info: Vec<Address>,
}

#[derive(Deserialize)]
struct Address {
    local: Option<IpAddr>,
}

pub fn of_this_server(host: &impl Host) -> Result<BTreeSet<IpAddr>> {
    let text = host.exec("/usr/sbin/ip", &["-json", "address"])?;
    let interfaces: Vec<Interface> = serde_json::from_str(&text).context("Unexpected network addresses")?;
    let addresses = interfaces.into_iter().flat_map(|interface| interface.addr_info);
    Ok(addresses.filter_map(|address| address.local).collect())
}

/// Where MySQL should listen from its next start on: those in its file and those that sites use, as far
/// as the server has them.
pub(super) fn addresses(host: &impl Host) -> Result<Vec<IpAddr>> {
    let mut wanted: BTreeSet<IpAddr> = mysql_config::addresses(host)?.into_iter().collect();
    wanted.extend(remote_db::addresses(host, DatabaseKind::Mysql)?);
    wanted.remove(&LOCAL);
    if !wanted.is_empty() {
        let there = of_this_server(host)?;
        wanted.retain(|address| there.contains(address));
    }
    Ok(std::iter::once(LOCAL).chain(wanted).collect())
}

/// The addresses that sites use and that the server has, but where the program does not listen: it
/// started before they were there. Nothing for one that does not run.
pub fn missing(host: &impl Host, kind: DatabaseKind) -> Result<Vec<IpAddr>> {
    let mut wanted: BTreeSet<IpAddr> = remote_db::addresses(host, kind)?.into_iter().collect();
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let port = kind.port();
    let listeners = host.exec("/usr/bin/ss", &["-Hltn", &format!("sport = :{port}")])?;
    let places: Vec<&str> = listeners
        .lines()
        .filter_map(|line| Some(line.split_whitespace().nth(3)?.rsplit_once(':')?.0))
        .collect();
    if places.is_empty() || places.contains(&"*") {
        return Ok(Vec::new());
    }
    let there = of_this_server(host)?;
    wanted.retain(|address| {
        let everywhere = if address.is_ipv4() { "0.0.0.0" } else { "[::]" };
        let bound = |place: &&str| **place == *everywhere || place.trim_matches(['[', ']']).parse() == Ok(*address);
        there.contains(address) && !places.iter().any(bound)
    });
    Ok(wanted.into_iter().collect())
}

fn write(host: &impl Host, program: &Program, addresses: &[IpAddr]) -> Result<()> {
    drop_in(host, program, addresses)?;
    mysql_config::write_listen(host, addresses)
}

/// Before a start: the addresses that the server has now.
pub(super) fn refresh(host: &impl Host) -> Result<()> {
    if host.config(mysql_config::LISTEN)?.is_none() {
        return Ok(());
    }
    let all = addresses(host)?;
    if all != mysql_config::addresses(host)? {
        mysql_config::write_listen(host, &all)?;
    }
    Ok(())
}

/// A restart ends the connections of every app, so it happens by itself only while there is none.
fn restart_if_unused(host: &impl Host, program: &Program) -> Result<bool> {
    let unused = mysql_config::unused(host)?;
    if unused {
        clear_tries(host, program.unit)?;
        host.exec(SYSTEMCTL, &["restart", program.unit])?;
    }
    Ok(unused)
}

/// Makes MySQL listen on an address of this server. For a public one it gives back the authority that
/// the app must know.
pub fn open(host: &impl Host, address: IpAddr, public: bool) -> Result<Option<String>> {
    let program = Program::of(DatabaseKind::Mysql)?;
    ensure!(
        other(host)? == Some(program.kind),
        "This server has no MySQL from Sokmo"
    );
    let mut all = addresses(host)?;
    if !all.contains(&address) {
        ensure!(
            of_this_server(host)?.contains(&address),
            "The database server does not have this address itself, so MySQL cannot listen on it."
        );
        all.push(address);
        all[1..].sort();
    }
    let new = public.then(|| install_tls(host, &all)).transpose()?;
    write(host, program, &all)?;
    // Other settings can wait for a restart too, and nothing here needs those.
    let bound = look(host, "SELECT @@bind_address;")?;
    if !bound.trim().split(',').any(|one| one.parse() == Ok(address)) {
        ensure!(
            restart_if_unused(host, program)?,
            "Restart MySQL on the database server to bind its {} address, then try again.",
            if public { "public" } else { "private" }
        );
    }
    let Some(new) = new else { return Ok(None) };
    serve_tls(host, address, new)?;
    let ca = host.config("/var/lib/sokmo/pg-ca.pem")?;
    Ok(Some(ca.context("Missing the authority of the database server")?))
}

/// Takes an address away that no site uses any more. While apps have data here, a public one waits for the
/// next restart, and a private one stays: the firewall is closed, and nobody should have to restart
/// anything because a site is gone.
pub fn close(host: &impl Host, address: IpAddr, public: bool) -> Result<()> {
    let program = Program::of(DatabaseKind::Mysql)?;
    if other(host)? != Some(program.kind) {
        return Ok(());
    }
    let unused = mysql_config::unused(host)?;
    if !public && !unused {
        return Ok(());
    }
    let mut all = addresses(host)?;
    if unused {
        // Nor does one from before stay.
        let sites = remote_db::addresses(host, program.kind)?;
        all.retain(|one| *one == LOCAL || sites.contains(one));
    }
    all.retain(|one| *one != address);
    write(host, program, &all)?;
    if mysql_config::pending(host)? {
        restart_if_unused(host, program)?;
    }
    Ok(())
}

/// Renews the certificate of a server that has one.
pub(super) fn configure(host: &impl Host, addresses: &[IpAddr]) -> Result<()> {
    if host.exists(&format!("{TLS}/server.pem"))? && addresses.len() > 1 {
        let new = install_tls(host, addresses)?;
        serve_tls(host, addresses[1], new)?;
    }
    Ok(())
}

/// A certificate for these addresses from the server's own authority, which PostgreSQL uses too. MySQL
/// gets a copy without the key of the authority. Says whether something is new.
fn install_tls(host: &impl Host, addresses: &[IpAddr]) -> Result<bool> {
    let names: Vec<String> = addresses[1..].iter().map(ToString::to_string).collect();
    remote_db::issue(host, "mysql-server", &names)?;
    let said = host.exec(
        "/usr/bin/dash",
        &["-c", include_str!("tls.sh"), "mysql-tls", "/var/lib/sokmo", TLS],
    )?;
    Ok(said.trim() == "new")
}

/// MySQL takes another certificate while it runs. The next start reads the same from the file.
fn serve_tls(host: &impl Host, address: IpAddr, new: bool) -> Result<()> {
    let wanted = mysql_config::tls_files();
    let names = wanted.each_ref().map(|(name, _)| format!("@@{name}")).join(", ");
    let now = look(host, &format!("SELECT {names};"))?;
    let same = now.split_whitespace().eq(wanted.iter().map(|(_, path)| path.as_str()));
    let reload = || {
        let set: String = wanted
            .iter()
            .map(|(name, path)| format!("SET GLOBAL {name} = '{path}';\n"))
            .collect();
        // Without the last words it would go on without encryption when it cannot read them.
        ask(host, &format!("{set}ALTER INSTANCE RELOAD TLS;"))
    };
    if new || !same {
        reload().context("MySQL refuses the certificate")?;
    }
    if check_tls(host, address).is_err() {
        // A run before can have been cut off between the files and this.
        reload().context("MySQL refuses the certificate")?;
        check_tls(host, address).context("MySQL TLS verification failed")?;
    }
    Ok(())
}

/// Over the socket: MySQL shows a certificate only to an address that some account has.
fn check_tls(host: &impl Host, address: IpAddr) -> Result<()> {
    let check = r#"chain=$(timeout 4 openssl s_client -starttls mysql -unix /run/mysqld/mysqld.sock -noservername \
        -verify_ip "$1" -verify_return_error -CAfile /var/lib/sokmo/pg-ca.pem -showcerts </dev/null 2>/dev/null) &&
        printf '%s\n' "$chain" | openssl x509 -outform PEM | cmp -s - /var/lib/sokmo/mysql-server.pem"#;
    host.exec("/usr/bin/dash", &["-c", check, "mysql-check", &address.to_string()])?;
    Ok(())
}

/// The authority for the sites that come over the internet, after a check that MySQL shows it.
pub fn authority(host: &impl Host, address: IpAddr) -> Result<String> {
    let new = install_tls(host, &addresses(host)?)?;
    serve_tls(host, address, new)?;
    host.config("/var/lib/sokmo/pg-ca.pem")?
        .context("Missing the authority of the database server")
}
