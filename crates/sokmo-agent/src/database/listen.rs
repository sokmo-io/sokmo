//! MySQL or MariaDB for sites on other servers: the addresses where it listens, and the certificate that
//! it shows.
//!
//! The settings file has the addresses, as `listen_addresses` has them for PostgreSQL. The program reads them
//! only when it starts. And an address that the server does not have would stop it at that start, so its
//! unit calls [`refresh`] before.

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr};

use anyhow::{Context, Result, bail, ensure};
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

/// Where the program should listen from its next start on: those in its file and those that sites use, as far
/// as the server has them.
pub(super) fn addresses(host: &impl Host, program: &Program) -> Result<Vec<IpAddr>> {
    let mut wanted: BTreeSet<IpAddr> = mysql_config::addresses(host, program)?.into_iter().collect();
    wanted.extend(remote_db::addresses(host, program.kind)?);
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
    mysql_config::write_listen(host, program, addresses)
}

/// Before a start: the addresses that the server has now.
pub(super) fn refresh(host: &impl Host) -> Result<()> {
    let Some(program) = Program::here(host)? else {
        return Ok(());
    };
    if host.config(program.listen)?.is_none() {
        return Ok(());
    }
    let all = addresses(host, program)?;
    if all != mysql_config::addresses(host, program)? {
        mysql_config::write_listen(host, program, &all)?;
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

/// Makes the program listen on an address of this server. For a public one it gives back the authority that
/// the app must know.
pub fn open(host: &impl Host, kind: DatabaseKind, address: IpAddr, public: bool) -> Result<Option<String>> {
    let program = Program::of(kind)?;
    let name = kind.name();
    ensure!(
        other(host)? == Some(program.kind),
        "This server has no {name} from Sokmo"
    );
    let mut all = addresses(host, program)?;
    if !all.contains(&address) {
        ensure!(
            of_this_server(host)?.contains(&address),
            "The database server does not have this address itself, so {name} cannot listen on it."
        );
        all.push(address);
        all[1..].sort();
    }
    let new = public.then(|| install_tls(host, &all)).transpose()?;
    write(host, program, &all)?;
    // Other settings can wait for a restart too, and nothing here needs those.
    let bound = look(host, "SELECT @@bind_address;")?;
    let bound = bound.trim().split(',').any(|one| one.parse() == Ok(address));
    if !bound || (public && kind == DatabaseKind::Mariadb && !knows_certificate(host)?) {
        ensure!(
            restart_if_unused(host, program)?,
            "Restart {name} on the database server to bind its {} address, then try again.",
            if public { "public" } else { "private" }
        );
    }
    let Some(new) = new else { return Ok(None) };
    serve_tls(host, program, address, new)?;
    let ca = host.config("/var/lib/sokmo/pg-ca.pem")?;
    Ok(Some(ca.context("Missing the authority of the database server")?))
}

/// Takes an address away that no site uses any more. While apps have data here, a public one waits for the
/// next restart, and a private one stays: the firewall is closed, and nobody should have to restart
/// anything because a site is gone.
pub fn close(host: &impl Host, kind: DatabaseKind, address: IpAddr, public: bool) -> Result<()> {
    let program = Program::of(kind)?;
    if other(host)? != Some(program.kind) {
        return Ok(());
    }
    let unused = mysql_config::unused(host)?;
    if !public && !unused {
        return Ok(());
    }
    let mut all = addresses(host, program)?;
    if unused {
        // Nor does one from before stay.
        let sites = remote_db::addresses(host, program.kind)?;
        all.retain(|one| *one == LOCAL || sites.contains(one));
    }
    all.retain(|one| *one != address);
    write(host, program, &all)?;
    if mysql_config::pending(host, program)? {
        restart_if_unused(host, program)?;
    }
    Ok(())
}

/// Renews the certificate of a server that has one, or that needs one for its sites. This comes before the
/// settings, which name the files only when they are there. Gives back an address to check with
/// [`serve_tls`], and whether something is new.
pub(super) fn renew(host: &impl Host, program: &Program, addresses: &[IpAddr]) -> Result<Option<(IpAddr, bool)>> {
    let mut sites = remote_db::public_addresses(host, program.kind)?;
    if sites.is_empty() && !host.exists(&format!("{TLS}/server.pem"))? {
        return Ok(None);
    }
    // Also for an address that the server lost: it can come back after the certificate would have ended.
    sites.retain(|address| !addresses.contains(address));
    let names = [addresses, &sites].concat();
    let Some(address) = names.get(1) else {
        return Ok(None);
    };
    Ok(Some((*address, install_tls(host, &names)?)))
}

/// Has the program show the certificate from [`renew`].
pub(super) fn show(host: &impl Host, program: &Program, (address, new): (IpAddr, bool)) -> Result<()> {
    if program.kind == DatabaseKind::Mariadb && !knows_certificate(host)? {
        // Its restart is pending already.
        return Ok(());
    }
    serve_tls(host, program, address, new)
}

/// A certificate for these addresses from the server's own authority, which PostgreSQL uses too. The
/// program gets a copy without the key of the authority. Says whether something is new.
fn install_tls(host: &impl Host, addresses: &[IpAddr]) -> Result<bool> {
    let names: Vec<String> = addresses[1..].iter().map(ToString::to_string).collect();
    remote_db::issue(host, "mysql-server", &names)?;
    let args = ["-c", include_str!("tls.sh"), "mysql-tls", "/var/lib/sokmo", TLS];
    let said = remote_db::certificate_script(host, &args).context("Could not copy the database certificate")?;
    Ok(said == "new")
}

/// Whether the program uses the files with the certificate.
fn knows_certificate(host: &impl Host) -> Result<bool> {
    let wanted = mysql_config::tls_files();
    let names = wanted.each_ref().map(|(name, _)| format!("@@{name}")).join(", ");
    let now = look(host, &format!("SELECT {names};"))?;
    Ok(now.split_whitespace().eq(wanted.iter().map(|(_, path)| path.as_str())))
}

/// The program takes another certificate while it runs. The next start reads the same from the file.
fn serve_tls(host: &impl Host, program: &Program, address: IpAddr, new: bool) -> Result<()> {
    let name = program.kind.name();
    let known = knows_certificate(host)?;
    let mariadb = program.kind == DatabaseKind::Mariadb;
    if mariadb && !known {
        // MariaDB learns the names of the files only when it starts.
        bail!("Restart {name} on the database server so that it uses its certificate, then try again.");
    }
    let reload = || {
        if mariadb {
            return ask(host, "FLUSH SSL;");
        }
        let set: String = mysql_config::tls_files()
            .iter()
            .map(|(name, path)| format!("SET GLOBAL {name} = '{path}';\n"))
            .collect();
        // Without the last words it would go on without encryption when it cannot read them.
        ask(host, &format!("{set}ALTER INSTANCE RELOAD TLS;"))
    };
    let refused = || format!("{name} refuses the certificate");
    if new || !known {
        reload().with_context(refused)?;
    }
    if check_tls(host, address).is_err() {
        // A run before can have been cut off between the files and this.
        reload().with_context(refused)?;
        check_tls(host, address).with_context(|| format!("{name} TLS verification failed"))?;
    }
    remote_db::certificate_is_used(host, program.kind)
}

/// Over the socket: MySQL shows a certificate only to an address that some account has.
fn check_tls(host: &impl Host, address: IpAddr) -> Result<()> {
    let check = r#"chain=$(timeout 4 openssl s_client -starttls mysql -unix /run/mysqld/mysqld.sock -noservername \
        -verify_ip "$1" -verify_return_error -CAfile /var/lib/sokmo/pg-ca.pem -showcerts </dev/null 2>/dev/null) &&
        printf '%s\n' "$chain" | openssl x509 -outform PEM | cmp -s - /var/lib/sokmo/mysql-server.pem"#;
    host.exec("/usr/bin/dash", &["-c", check, "mysql-check", &address.to_string()])?;
    Ok(())
}

/// The authority for the sites that come over the internet, after a check that the program shows it.
pub fn authority(host: &impl Host, kind: DatabaseKind, address: IpAddr) -> Result<String> {
    let program = Program::of(kind)?;
    let new = install_tls(host, &addresses(host, program)?)?;
    serve_tls(host, program, address, new)?;
    host.config("/var/lib/sokmo/pg-ca.pem")?
        .context("Missing the authority of the database server")
}
