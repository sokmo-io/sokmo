//! Web servers, databases and other programs that were on a server before Sokmo. Setup waits until a person
//! has seen what happens to them.

use laravel::model::update;
use serde::{Deserialize, Serialize};

use super::sokmo_before::{self, OldAgent};
use super::{connect, own_pairs};
use crate::models::{AuditLog, ConnectToken, Server, ServerRole, ServerStatus, User, WebServer, parse_public_key};
use crate::services::commands;
use crate::services::remote::Remote;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgramKind {
    Web,
    Database,
    Other,
}

/// As `find_programs` in `ops/provision/01-connect.sh` reports it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FoundProgram {
    pub name: String,
    pub kind: ProgramKind,
    pub running: bool,
    /// Those that others can reach.
    pub ports: Vec<u16>,
    /// The port of PostgreSQL, when only its own server reaches it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub local_ports: Vec<u16>,
}

/// What a setup does to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// It keeps running, and nobody outside reached it before either.
    Stays,
    /// It keeps running, and the new firewall closes its ports.
    Closed,
    /// Sokmo writes its own settings, so what it serves now stops.
    Replaced,
    /// Setup cannot begin with it.
    InTheWay,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agreed {
    name: String,
    effect: Effect,
    ports: Vec<u16>,
}

/// `servers.found`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Found {
    pub programs: Vec<FoundProgram>,
    /// What a person has seen and agreed to. Another role or another program needs a new answer.
    #[serde(default)]
    pub agreed: Vec<Agreed>,
    /// The ports of an old database that the app server of the pair still reaches.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keep: Vec<u16>,
    /// The key of an earlier Sokmo that is on the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<OldAgent>,
    /// The fingerprint of the one that a person agreed to replace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replace: Option<String>,
}

/// One of them for the page of the server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FoundRow {
    pub name: String,
    pub kind: ProgramKind,
    pub running: bool,
    pub ports: Vec<u16>,
    pub effect: Effect,
    /// The ports of it that Sokmo needs, when it is in the way for them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<u16>,
    /// It started after the last answer.
    pub new: bool,
}

const WEB_PORTS: [u16; 2] = [80, 443];
const POSTGRESQL_PORT: u16 = 5432;

impl FoundProgram {
    pub fn is_valid(&self) -> bool {
        let safe = |b: u8| b.is_ascii_alphanumeric() || b"._-".contains(&b);
        (1..=32).contains(&self.name.len())
            && self.name.bytes().all(safe)
            && self.ports.len() <= 20
            && !self.ports.contains(&0)
            && self.local_ports.iter().all(|port| *port == POSTGRESQL_PORT)
    }

    /// Its ports that a setup with this role needs. PostgreSQL needs its own also when only that server reaches it.
    fn needed_ports(&self, role: ServerRole) -> Vec<u16> {
        let web = WEB_PORTS.iter().filter(|_| role.can_create_site());
        let mut needed: Vec<_> = web.filter(|port| self.ports.contains(port)).copied().collect();
        if role != ServerRole::App
            && self
                .ports
                .iter()
                .chain(&self.local_ports)
                .any(|port| *port == POSTGRESQL_PORT)
        {
            needed.push(POSTGRESQL_PORT);
        }
        needed
    }

    /// Nothing to say about a program that is off and in nobody's way.
    fn effect(&self, role: ServerRole, web_server: WebServer) -> Option<Effect> {
        let left = if self.ports.is_empty() {
            Effect::Stays
        } else {
            Effect::Closed
        };
        let needed = self.needed_ports(role);
        match self.kind {
            ProgramKind::Database if self.name == "postgresql" && role != ServerRole::App => Some(Effect::InTheWay),
            _ if !self.running => None,
            _ if needed.contains(&POSTGRESQL_PORT) => Some(Effect::InTheWay),
            // Listed only for a port that this server does not need.
            ProgramKind::Other if self.ports.is_empty() => None,
            ProgramKind::Web if role.can_create_site() && self.name == web_server.engine().ok()?.as_str() => {
                Some(Effect::Replaced)
            }
            ProgramKind::Web | ProgramKind::Other if !needed.is_empty() => Some(Effect::InTheWay),
            _ => Some(left),
        }
    }

    /// As people write it.
    pub fn title(&self) -> &str {
        match self.name.as_str() {
            "nginx" => "Nginx",
            "apache2" => "Apache",
            "caddy" => "Caddy",
            "mysql" => "MySQL",
            "mariadb" => "MariaDB",
            "postgresql" => "PostgreSQL",
            "docker-proxy" => "Docker",
            "unknown" => "A program",
            other => other,
        }
    }
}

/// What a setup with this role would do to each of them.
pub fn rows(programs: &[FoundProgram], role: ServerRole, web_server: WebServer) -> Vec<FoundRow> {
    programs
        .iter()
        .filter_map(|program| {
            let effect = program.effect(role, web_server)?;
            let blocked = effect == Effect::InTheWay && program.name != "postgresql";
            Some(FoundRow {
                effect,
                blocks: if blocked {
                    program.needed_ports(role)
                } else {
                    Vec::new()
                },
                name: program.name.clone(),
                kind: program.kind,
                running: program.running,
                ports: program.ports.clone(),
                new: false,
            })
        })
        .collect()
}

/// Why setup cannot begin with them, one sentence for each.
pub fn in_the_way(programs: &[FoundProgram], role: ServerRole, web_server: WebServer) -> Vec<String> {
    programs
        .iter()
        .filter(|program| program.effect(role, web_server) == Some(Effect::InTheWay))
        .map(|program| {
            let title = program.title();
            if program.name == "postgresql" {
                return format!(
                    "{title} is on this server already, and Sokmo did not install it. Sokmo does not take over a database, so use another server."
                );
            }
            let wanted = match web_server {
                WebServer::Caddy => "Caddy",
                WebServer::Nginx => "Nginx",
                WebServer::Unknown => "Unknown",
            };
            let (database, web): (Vec<_>, Vec<_>) =
                program.needed_ports(role).into_iter().partition(|port| *port == POSTGRESQL_PORT);
            let web = match web[..] {
                [] => None,
                [one] => Some(format!("port {one}, which {wanted} needs")),
                _ => Some(format!("the ports 80 and 443, which {wanted} needs")),
            };
            let database = database.first().map(|port| format!("port {port}, which PostgreSQL needs"));
            let has = web.into_iter().chain(database).collect::<Vec<_>>().join(", and ");
            format!("{title} has {has}. Use another server, or stop {title} there first.")
        })
        .collect()
}

/// The ports of databases that others reach now, and that the new firewall would close.
pub fn old_database_ports(rows: &[FoundRow]) -> Vec<u16> {
    rows.iter()
        .filter(|row| row.kind == ProgramKind::Database && row.effect == Effect::Closed)
        .flat_map(|row| row.ports.iter().copied())
        .collect()
}

fn agreement(rows: &[FoundRow]) -> Vec<Agreed> {
    rows.iter()
        .map(|row| Agreed {
            name: row.name.clone(),
            effect: row.effect,
            ports: row.ports.clone(),
        })
        .collect()
}

impl Server {
    pub fn found_rows(&self) -> Vec<FoundRow> {
        let Some(found) = &self.found else {
            return Vec::new();
        };
        let mut rows = rows(&found.programs, self.role, self.web_server);
        for row in &mut rows {
            row.new = !found.agreed.is_empty() && !found.agreed.iter().any(|agreed| agreed.name == row.name);
        }
        rows
    }

    /// Whether a person still has to say what happens to what is there.
    pub fn needs_an_answer(&self) -> bool {
        let rows = self.found_rows();
        self.unanswered_agent().is_some()
            || rows.iter().any(|row| row.effect == Effect::InTheWay)
            || self
                .found
                .as_ref()
                .is_some_and(|found| found.agreed != agreement(&rows))
    }

    /// The names that step 1 of the setup does not stop at.
    pub fn agreed_programs(&self) -> Vec<&str> {
        let agreed = self.found.as_ref().map_or(&[][..], |found| &found.agreed);
        agreed.iter().map(|program| program.name.as_str()).collect()
    }
}

/// Remembers what the server said last. An answer stays while it still fits.
pub fn merged(server: &Server, programs: Vec<FoundProgram>) -> Option<Found> {
    let old = server.found.as_ref().map(|found| found.0.clone()).unwrap_or_default();
    if programs.is_empty() {
        return without_programs(old);
    }
    Some(Found { programs, ..old })
}

/// Saves what the server said about itself.
pub async fn remember(server: &mut Server, programs: Vec<FoundProgram>, old: Option<OldAgent>) -> laravel::Result<()> {
    let found = merged(server, programs);
    update!(server { found }).await?;
    let found = sokmo_before::noted(server, old);
    update!(server { found }).await
}

/// An earlier Sokmo stays, and so does the answer about it.
fn without_programs(found: Found) -> Option<Found> {
    found.before.is_some().then(|| Found {
        before: found.before,
        replace: found.replace,
        ..Found::default()
    })
}

impl Server {
    /// The setup ended before its time. With an open question it waits for the answer, and nothing failed.
    pub async fn setup_stopped(&mut self, reason: &str) -> laravel::Result<()> {
        let asks = self.needs_an_answer();
        update!(self {
            status: if asks {
                ServerStatus::Waiting
            } else {
                ServerStatus::Failed
            },
            provision_started_at: None::<laravel::time::Timestamp>,
            maintenance_id: None::<laravel::str::Uuid>,
            maintenance_claimed: false,
            provision_error: (!asks).then_some(reason),
        })
        .await
    }
}

/// Remembers what a step of the setup met, when that is why it stopped.
pub async fn note(server: &mut Server, reason: &str) -> laravel::Result<()> {
    let found = if let Some(programs) = met_by_setup(reason) {
        merged(server, programs)
    } else if let Some(old) = sokmo_before::met_by_setup(reason) {
        sokmo_before::noted(server, Some(old))
    } else {
        return Ok(());
    };
    update!(server { found }).await
}

/// A person has seen what happens to them. `seen` are the names that the page showed. With `keep` the
/// port of an old database stays open for the app server.
pub async fn agree(user: &User, server: &mut Server, seen: &[String], keep: bool) -> laravel::Result<()> {
    let rows = server.found_rows();
    if rows.iter().map(|row| &row.name).ne(seen) {
        laravel::validation::invalid!(server => "Something else runs on this server now. Reload the page and look again.");
    }
    if rows.iter().any(|row| row.effect == Effect::InTheWay) {
        laravel::validation::invalid!(server => "Setup cannot begin with what runs on this server. Use another one.");
    }
    let mut found = server.found.as_ref().map(|found| found.0.clone()).unwrap_or_default();
    found.agreed = agreement(&rows);
    found.keep = Vec::new();
    if keep && let Some(app) = own_pairs::app_of(server).await? {
        found.keep = old_database_ports(&rows);
        if app.ip_address.is_unspecified() && !found.keep.is_empty() {
            laravel::validation::invalid!(keep_open => format!(
                "Sokmo does not know the address of {} yet. Run its command first.", app.name
            ));
        }
    }
    let programs: Vec<_> = rows.iter().map(|row| row.name.as_str()).collect();
    let mut meta = serde_json::json!({"server": server.public_id, "programs": programs});
    if !found.keep.is_empty() {
        meta["kept_open"] = serde_json::json!(found.keep);
    }
    AuditLog::user(user, "server.found.agree", &server.name, "succeeded", Some(meta)).await?;
    update!(server { found: Some(found) }).await
}

/// Starts the setup of a server that waited for an answer. Without a way in for its owner the page asks for that next.
/// `false` when something is still missing.
pub async fn start_when_ready(server: Server) -> laravel::Result<bool> {
    let ready = can_start(&server).await?;
    if ready {
        let console_access = server.console_access;
        connect::start(server, console_access).await?;
    }
    Ok(ready)
}

/// Whether nothing is missing but the answer.
pub async fn can_start(server: &Server) -> laravel::Result<bool> {
    let token = ConnectToken::for_server(server.id).await?;
    Ok(!server.ip_address.is_unspecified()
        && server.host_key.is_some()
        && !server.adding_root_key()
        && token.as_ref().is_none_or(ConnectToken::passed)
        && (server.console_access || connect::way_in(server, token.as_ref()).await? == connect::WayIn::Proven))
}

/// Takes the panel's own key off a server that is not set up. Returns whether that worked.
pub async fn take_key_off(server: &Server, remote: &dyn Remote) -> bool {
    let Some(key) = server
        .ssh_public_key
        .as_deref()
        .and_then(|line| parse_public_key(line).ok())
    else {
        return false;
    };
    let Ok(connection) = remote.connect(server).await else {
        return false;
    };
    let command = commands::remove_root_key(&key);
    commands::require(&connection, &command).await.is_ok()
}

/// The first step of the setup finds what is there now.
pub async fn forget(server: &mut Server) -> laravel::Result<()> {
    let found = server
        .found
        .as_ref()
        .and_then(|found| without_programs(found.0.clone()));
    update!(server { found }).await
}

/// How step 1 of the setup names what it met: `mysql database running 3306; node other running 3000,3001`. A fifth word
/// is a port for that server only.
const MET: &str = "Programs run here already: ";

pub fn met_by_setup(reason: &str) -> Option<Vec<FoundProgram>> {
    let (_, list) = reason.split_once(MET)?;
    let (list, _) = list.split_once(". Nothing was changed")?;
    list.split("; ")
        .map(|program| {
            let mut words = program.split(' ');
            let name = words.next()?.to_owned();
            let kind = serde_json::from_value(words.next()?.into()).ok()?;
            let running = words.next()? == "running";
            let mut ports = || match words.next() {
                None | Some("-") => Some(Vec::new()),
                Some(ports) => ports.split(',').map(|port| port.parse().ok()).collect(),
            };
            Some(FoundProgram {
                name,
                kind,
                running,
                ports: ports()?,
                local_ports: ports()?,
            })
            .filter(FoundProgram::is_valid)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(name: &str, kind: ProgramKind, ports: &[u16]) -> FoundProgram {
        FoundProgram {
            name: name.into(),
            kind,
            running: true,
            ports: ports.to_vec(),
            local_ports: vec![],
        }
    }

    /// One that has port 5432 for its own server only.
    fn tunnel() -> FoundProgram {
        FoundProgram {
            local_ports: vec![5432],
            ..program("haproxy", ProgramKind::Other, &[])
        }
    }

    #[test]
    fn what_happens_to_a_program_depends_on_the_role_and_the_web_server() {
        use Effect::{Closed, InTheWay, Replaced, Stays};
        use ProgramKind::{Database, Other, Web};
        use ServerRole::{App, AppDatabase, Database as Keeper};
        let nginx = program("nginx", Web, &[80, 443]);
        let mysql = program("mysql", Database, &[3306]);
        let local = program("mysql", Database, &[]);
        let postgres = program("postgresql", Database, &[5432]);
        let off = FoundProgram {
            running: false,
            ..program("postgresql", Database, &[])
        };
        let proxy = program("haproxy", Other, &[443]);
        let node = program("node", Other, &[3000]);
        let taken = program("haproxy", Other, &[5432]);
        let stream = program("nginx", Web, &[80, 5432]);
        for (program, role, web_server, effect) in [
            (&nginx, AppDatabase, WebServer::Nginx, Some(Replaced)),
            (&nginx, App, WebServer::Caddy, Some(InTheWay)),
            (&nginx, Keeper, WebServer::Caddy, Some(Closed)),
            (&mysql, AppDatabase, WebServer::Caddy, Some(Closed)),
            (&mysql, Keeper, WebServer::Caddy, Some(Closed)),
            (&local, App, WebServer::Caddy, Some(Stays)),
            (&postgres, AppDatabase, WebServer::Caddy, Some(InTheWay)),
            (&postgres, Keeper, WebServer::Caddy, Some(InTheWay)),
            (&postgres, App, WebServer::Caddy, Some(Closed)),
            (&off, Keeper, WebServer::Caddy, Some(InTheWay)),
            (&off, App, WebServer::Caddy, None),
            (&proxy, App, WebServer::Caddy, Some(InTheWay)),
            (&proxy, Keeper, WebServer::Caddy, Some(Closed)),
            (&node, App, WebServer::Caddy, Some(Closed)),
            // Step 5 needs port 5432, also when nobody outside reaches what has it.
            (&taken, AppDatabase, WebServer::Caddy, Some(InTheWay)),
            (&taken, Keeper, WebServer::Caddy, Some(InTheWay)),
            (&taken, App, WebServer::Caddy, Some(Closed)),
            (&tunnel(), AppDatabase, WebServer::Caddy, Some(InTheWay)),
            (&tunnel(), App, WebServer::Caddy, None),
            (&stream, AppDatabase, WebServer::Nginx, Some(InTheWay)),
            (&stream, App, WebServer::Nginx, Some(Replaced)),
        ] {
            assert_eq!(program.effect(role, web_server), effect, "{program:?} {role:?}");
        }
        assert_eq!(
            in_the_way(&[nginx, node], App, WebServer::Caddy),
            ["Nginx has the ports 80 and 443, which Caddy needs. Use another server, or stop Nginx there first."]
        );
        assert_eq!(
            in_the_way(&[proxy], App, WebServer::Nginx),
            ["haproxy has port 443, which Nginx needs. Use another server, or stop haproxy there first."]
        );
        assert_eq!(
            in_the_way(&[tunnel()], Keeper, WebServer::Nginx),
            ["haproxy has port 5432, which PostgreSQL needs. Use another server, or stop haproxy there first."]
        );
        assert_eq!(
            in_the_way(
                &[program("haproxy", Other, &[443, 5432])],
                AppDatabase,
                WebServer::Nginx
            ),
            [
                "haproxy has port 443, which Nginx needs, and port 5432, which PostgreSQL needs. Use another server, or \
              stop haproxy there first."
            ]
        );
    }

    #[test]
    fn a_row_names_only_the_ports_that_this_role_needs() {
        let both = [program("haproxy", ProgramKind::Other, &[443, 5432])];
        for (role, blocks) in [
            (ServerRole::AppDatabase, vec![443, 5432]),
            (ServerRole::App, vec![443]),
            (ServerRole::Database, vec![5432]),
        ] {
            assert_eq!(rows(&both, role, WebServer::Nginx)[0].blocks, blocks);
        }
        let nginx = [program("nginx", ProgramKind::Web, &[80])];
        assert!(rows(&nginx, ServerRole::App, WebServer::Nginx)[0].blocks.is_empty());
    }

    /// What an older panel saved has no such ports.
    #[test]
    fn a_report_from_before_reads_as_it_was() {
        let old = serde_json::json!({"name":"node","kind":"other","running":true,"ports":[3000]});
        let read: FoundProgram = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), old);
    }

    #[test]
    fn the_first_step_names_what_it_met() {
        let reason = "`bash ops/provision/01-connect.sh` failed with exit code 3: [err] Programs run here already: \
                      mysql database running 3306; postgresql database stopped -; node other running 3000,3001; \
                      haproxy other running - 5432. \
                      Nothing was changed on this server.";
        assert_eq!(
            met_by_setup(reason).unwrap(),
            [
                program("mysql", ProgramKind::Database, &[3306]),
                FoundProgram {
                    running: false,
                    ..program("postgresql", ProgramKind::Database, &[])
                },
                program("node", ProgramKind::Other, &[3000, 3001]),
                tunnel(),
            ]
        );
        assert!(met_by_setup("Only 900 MB is free on /.").is_none());
        assert!(met_by_setup("Programs run here already: my$ql database running 1. Nothing was changed").is_none());
    }
}
