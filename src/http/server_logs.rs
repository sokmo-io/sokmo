//! The Logs page of a server: which logs it has, and which one opens first.

use laravel::db;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;
use sokmo_engine::agent::{SERVER_LOGS_AGENT, ServerLog};
use sokmo_engine::database::DatabaseKind;

use crate::actions::log_sources::{follows_sites, has_server_logs};
use crate::models::{ProgramState, Server, ServerProgram};

#[derive(Serialize)]
pub struct ServerLogs {
    /// The logs of the server itself, by their names in an address.
    sources: Vec<&'static str>,
    /// The version that its agent needs for them, when it is older.
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_needed: Option<String>,
    /// Whether the logs of its sites arrive by themselves.
    sites_live: bool,
    /// The newest problem that has a log, and that log. Without one the page opens the first source.
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<LogProblem>,
}

#[derive(Debug, db::FromRow, Serialize)]
struct LogProblem {
    /// `site_down`, `worker_failed`, `scheduler_stopped` or `agent_update_failed`.
    kind: String,
    since: Timestamp,
    /// Its log is that of a site, or else the agent's.
    #[serde(skip_serializing_if = "Option::is_none")]
    site_id: Option<Uuid>,
}

impl ServerLogs {
    /// The logs that this server has, the most useful one first.
    pub fn kept_by(server: &Server, programs: &[ServerProgram]) -> Vec<ServerLog> {
        let Ok(role) = server.role.provisioning() else {
            return Vec::new();
        };
        let mut logs = Vec::new();
        if server.role.can_create_site() {
            logs.push(ServerLog::WebServer);
        }
        if role.needs("postgresql") {
            logs.push(ServerLog::Postgresql);
        }
        let ready = programs.iter().filter(|program| program.state == ProgramState::Ready);
        logs.extend(ready.filter_map(|program| match program.kind {
            DatabaseKind::Postgresql => None,
            DatabaseKind::Mysql => Some(ServerLog::Mysql),
            DatabaseKind::Mariadb => Some(ServerLog::Mariadb),
        }));
        logs.extend([ServerLog::System, ServerLog::Agent]);
        logs
    }

    pub async fn of(server: &Server, programs: &[ServerProgram]) -> laravel::Result<Self> {
        let has_logs = has_server_logs(server);
        let (major, minor, patch) = SERVER_LOGS_AGENT;
        Ok(Self {
            sources: Self::kept_by(server, programs)
                .into_iter()
                .map(ServerLog::as_str)
                .collect(),
            agent_needed: (!has_logs).then(|| format!("{major}.{minor}.{patch}")),
            sites_live: follows_sites(server),
            problem: LogProblem::newest(server, has_logs).await?,
        })
    }
}

impl LogProblem {
    async fn newest(server: &Server, has_agent_log: bool) -> laravel::Result<Option<Self>> {
        let id = i64::try_from(server.id)?;
        let problems: Vec<Self> = db::query!(
            "SELECT kind, since, site_id FROM (
                SELECT 'site_down' AS kind, o.started_at AS since, s.public_id AS site_id
                FROM outages o JOIN sites s ON s.id = o.site_id
                WHERE s.server_id = {id} AND s.removing_at IS NULL AND o.ended_at IS NULL AND o.answers_since IS NULL
                UNION ALL
                SELECT CASE d.kind WHEN 'worker' THEN 'worker_failed' ELSE 'scheduler_stopped' END,
                    COALESCE(d.stopped_at, d.updated_at), s.public_id
                FROM daemons d JOIN sites s ON s.id = d.site_id
                WHERE s.server_id = {id} AND s.removing_at IS NULL
                    AND (d.kind = 'worker' AND d.status = 'failed' AND s.workers > 0
                        OR d.kind = 'scheduler' AND d.stopped_at IS NOT NULL)
                UNION ALL
                SELECT 'agent_update_failed', agent_update_tried_at, NULL
                FROM servers
                WHERE id = {id} AND {has_agent_log} AND agent_update_error IS NOT NULL
                    AND agent_update_tried_at IS NOT NULL
            ) problems
            ORDER BY since DESC LIMIT 1"
        )
        .select_as()
        .await?;
        Ok(problems.into_iter().next())
    }
}
