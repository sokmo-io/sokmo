//! Web servers, databases and other programs that were on a server before Sokmo. Setup waits until a person
//! has seen what happens to them.

use laravel::model::update;
use serde::{Deserialize, Serialize};

use super::own_pairs;
use crate::models::{AuditLog, Server, ServerRole, User, WebServer};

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
}

/// One of them for the page of the server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FoundRow {
    pub name: String,
    pub kind: ProgramKind,
    pub running: bool,
    pub ports: Vec<u16>,
    pub effect: Effect,
    /// It started after the last answer.
    pub new: bool,
}

const WEB_PORTS: [u16; 2] = [80, 443];

impl FoundProgram {
    pub fn is_valid(&self) -> bool {
        let safe = |b: u8| b.is_ascii_alphanumeric() || b"._-".contains(&b);
        (1..=32).contains(&self.name.len())
            && self.name.bytes().all(safe)
            && self.ports.len() <= 20
            && !self.ports.contains(&0)
    }

    /// Nothing to say about a program that is off and in nobody's way.
    fn effect(&self, role: ServerRole, web_server: WebServer) -> Option<Effect> {
        let left = if self.ports.is_empty() {
            Effect::Stays
        } else {
            Effect::Closed
        };
        let on_web_ports = self.ports.iter().any(|port| WEB_PORTS.contains(port));
        match self.kind {
            ProgramKind::Database if self.name == "postgresql" && role != ServerRole::App => Some(Effect::InTheWay),
            _ if !self.running => None,
            ProgramKind::Web if role.can_create_site() && self.name == web_server.engine().as_str() => {
                Some(Effect::Replaced)
            }
            ProgramKind::Web | ProgramKind::Other if role.can_create_site() && on_web_ports => Some(Effect::InTheWay),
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
            Some(FoundRow {
                effect: program.effect(role, web_server)?,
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
            if program.kind == ProgramKind::Database {
                return format!(
                    "{title} is on this server already, and Sokmo did not install it. Sokmo does not take over a database, so use another server."
                );
            }
            let ports: Vec<_> = WEB_PORTS.iter().filter(|port| program.ports.contains(port)).collect();
            let ports = match ports[..] {
                [one] => format!("port {one}"),
                _ => "the ports 80 and 443".to_owned(),
            };
            let wanted = match web_server {
                WebServer::Caddy => "Caddy",
                WebServer::Nginx => "Nginx",
            };
            format!("{title} has {ports}, which {wanted} needs. Use another server, or stop {title} there first.")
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

    /// Whether a person still has to say what happens to the programs that are there.
    pub fn needs_an_answer(&self) -> bool {
        let rows = self.found_rows();
        rows.iter().any(|row| row.effect == Effect::InTheWay)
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
    if programs.is_empty() {
        return None;
    }
    let old = server.found.as_ref().map(|found| found.0.clone()).unwrap_or_default();
    Some(Found { programs, ..old })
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

/// The first step of the setup finds what is there now.
pub async fn forget(server: &mut Server) -> laravel::Result<()> {
    update!(server { found: None::<Found> }).await
}

/// How step 1 of the setup names what it met: `mysql database running 3306; node other running 3000,3001`.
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
            let ports = match words.next()? {
                "-" => Vec::new(),
                ports => ports.split(',').map(|port| port.parse().ok()).collect::<Option<_>>()?,
            };
            Some(FoundProgram {
                name,
                kind,
                running,
                ports,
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
    }

    #[test]
    fn the_first_step_names_what_it_met() {
        let reason = "`bash ops/provision/01-connect.sh` failed with exit code 3: [err] Programs run here already: \
                      mysql database running 3306; postgresql database stopped -; node other running 3000,3001. \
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
            ]
        );
        assert!(met_by_setup("Only 900 MB is free on /.").is_none());
        assert!(met_by_setup("Programs run here already: my$ql database running 1. Nothing was changed").is_none());
    }
}
