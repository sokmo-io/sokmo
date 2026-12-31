//! What the panel can show as a log: a process of a site, or a log of a server itself.

use sokmo_engine::agent::{FOLLOW_AGENT, SERVER_LOGS_AGENT, ServerLog, USER, parse_version};
use sokmo_engine::{RemoteCommand, SiteTarget};

use crate::actions::site_logs::{Cleaner, missing_file};
use crate::config::sokmo::Sokmo;
use crate::models::{DaemonKind, Server, Site};
use crate::services::commands;
use crate::support::redact::Redactor;

/// The row's ID and which of its logs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LogSource {
    Site(u64, DaemonKind),
    Server(u64, ServerLog),
}

/// A source with what is needed to read it, as it is now.
pub struct Loaded {
    pub server: Server,
    pub redactor: Redactor,
    of: Of,
}

enum Of {
    Site {
        target: Box<SiteTarget>,
        kind: DaemonKind,
        workers: i16,
    },
    Server(ServerLog),
}

impl LogSource {
    /// `None` when the site or the server is gone.
    pub async fn load(self) -> laravel::Result<Option<Loaded>> {
        match self {
            Self::Site(id, kind) => {
                let Some(site) = Site::find(id).await? else {
                    return Ok(None);
                };
                let Some(server) = Server::find(site.server_id).await? else {
                    return Ok(None);
                };
                Ok(Some(Loaded {
                    server,
                    redactor: Redactor::for_site(&site),
                    of: Of::Site {
                        target: Box::new(site.target()?),
                        kind,
                        workers: site.workers,
                    },
                }))
            }
            Self::Server(id, log) => {
                let Some(server) = Server::find(id).await? else {
                    return Ok(None);
                };
                // Its programs can print what any site sends them, also a site of another server whose
                // database is here.
                let sites = Site::query()
                    .filter(Site::server_id.eq(id) | Site::database_server_id.eq(id))
                    .get()
                    .await?;
                Ok(Some(Loaded {
                    server,
                    redactor: Redactor::for_sites(&sites),
                    of: Of::Server(log),
                }))
            }
        }
    }
}

impl Loaded {
    /// Whether the server's agent can follow it.
    pub fn is_supported(&self) -> bool {
        match self.of {
            Of::Site { .. } => follows_sites(&self.server),
            Of::Server(_) => has_server_logs(&self.server),
        }
    }

    /// The panel knows without asking that there is no such process.
    pub fn is_missing(&self) -> bool {
        matches!(
            self.of,
            Of::Site {
                kind: DaemonKind::Worker,
                workers: 0,
                ..
            }
        )
    }

    /// The units whose lines get a number. They change with the site.
    pub fn workers(&self) -> Vec<String> {
        match &self.of {
            Of::Site {
                target,
                kind: DaemonKind::Worker,
                ..
            } => target.worker_units(),
            _ => vec![],
        }
    }

    pub fn cleaner(&self) -> Cleaner {
        let redactor = self.redactor.clone();
        match &self.of {
            Of::Site { target, kind, .. } => Cleaner::new(target, *kind, redactor),
            Of::Server(log) => Cleaner::for_server(*log, redactor),
        }
    }

    /// What the agent says when the site has no such unit.
    pub fn missing_file(&self) -> Option<String> {
        match &self.of {
            Of::Site { target, kind, .. } => Some(missing_file(target, *kind)),
            Of::Server(_) => None,
        }
    }

    pub fn read(&self, lines: u32) -> RemoteCommand {
        match &self.of {
            Of::Site { target, kind, .. } => commands::journal_entries(target, *kind, lines, None, true),
            Of::Server(log) => commands::server_log(*log, lines),
        }
    }

    pub fn follow(&self, lines: u32, after: Option<&str>) -> RemoteCommand {
        match &self.of {
            Of::Site { target, kind, .. } => commands::follow_journal(target, *kind, lines, after),
            Of::Server(log) => commands::follow_server_log(*log, lines, after),
        }
    }
}

/// Whether the server's agent can follow the log of a site. The examples of a demo have no lines to come.
pub fn follows_sites(server: &Server) -> bool {
    has_agent(server, FOLLOW_AGENT) && !laravel::config().section::<Sokmo>().demo
}

/// Whether it can read the logs of the server itself.
pub fn has_server_logs(server: &Server) -> bool {
    has_agent(server, SERVER_LOGS_AGENT)
}

pub(crate) fn has_agent(server: &Server, needed: (u64, u64, u64)) -> bool {
    server.known() && agent_version(server).is_some_and(|version| version >= needed)
}

/// The version of the server's agent when Sokmo last looked.
pub(crate) fn agent_version(server: &Server) -> Option<(u64, u64, u64)> {
    let version = server.agent_version.as_deref().filter(|_| server.ssh_user == USER)?;
    parse_version(&format!("sokmo-agent {version}"))
}
