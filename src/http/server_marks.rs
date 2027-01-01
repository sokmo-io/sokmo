//! What a list needs to know about a server to say the same as the server's own page. `lib/serverState.ts` turns it
//! into a state, for the page and the lists alike.

use std::collections::HashMap;

use laravel::db;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;
use sokmo_engine::database::DatabaseKind;

use crate::actions::database_answers;
use crate::actions::health::Unchecked;
use crate::http::disk::DiskOutlook;
use crate::http::fleet_map::SLOW_MS;
use crate::models::{OUT_OF_REACH, Server, ServerStatus};

#[derive(Serialize)]
pub struct PanelServer {
    id: Uuid,
    name: String,
    status: ServerStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    unreachable_since: Option<Timestamp>,
    open_alerts: Vec<&'static str>,
    marks: ServerMarks,
}

impl PanelServer {
    pub async fn for_sites(team_id: u64, servers: &mut [Server]) -> laravel::Result<Option<Self>> {
        if !matches!(servers, [server] if server.runs_panel) {
            return Ok(None);
        }
        Server::load_latest_metric(servers).await?;
        let server = &servers[0];
        let mut marks = ServerMarks::load(team_id, servers).await?;
        Ok(marks.remove(&server.public_id).map(|marks| Self {
            id: server.public_id,
            name: server.name.clone(),
            status: server.known_status(),
            unreachable_since: server.unreachable_since(),
            open_alerts: server.metric_alerts.open(),
            marks,
        }))
    }
}

#[derive(Default, Serialize)]
pub struct ServerMarks {
    /// Each site counts once, by its worst: down, then slow, then a failed last deploy.
    down: i64,
    slow: i64,
    failed: i64,
    disk_almost_full: bool,
    /// Database programs that take no connections while sites need them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    stopped: Vec<DatabaseKind>,
    /// Those that do not listen where sites on other servers need them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unreachable: Vec<DatabaseKind>,
    /// The last reading, however old.
    #[serde(skip_serializing_if = "Option::is_none")]
    measured_at: Option<Timestamp>,
}

impl ServerMarks {
    /// By the server's public ID. The servers come with `Server::latest_metric`.
    pub async fn load(team_id: u64, servers: &[Server]) -> laravel::Result<HashMap<Uuid, Self>> {
        let unchecked = Unchecked::of_team(team_id).await?.ids();
        let team_id = i64::try_from(team_id)?;
        let sites: Vec<(i64, i64, i64, i64)> = db::query!(
            "SELECT s.server_id, count(*) FILTER (WHERE s.status = 'down'),
                count(*) FILTER (WHERE s.status = 'up' AND NOT deploys AND slow),
                count(*) FILTER (WHERE s.status IN ('up', 'waiting') AND failed AND NOT (s.status = 'up' AND slow))
             FROM sites s
             LEFT JOIN LATERAL (
                SELECT response_ms FROM health_checks WHERE site_id = s.id ORDER BY checked_at DESC, id DESC LIMIT 1
             ) c ON true
             LEFT JOIN LATERAL (
                SELECT status, finished_at, build_stopped, cause FROM deployments WHERE site_id = s.id ORDER BY created_at DESC, id DESC LIMIT 1
             ) d ON true
             CROSS JOIN LATERAL (
                SELECT COALESCE(c.response_ms >= {SLOW_MS}, false)
                        AND NOT s.id = ANY({unchecked}::bigint[]) AS slow,
                    COALESCE(d.status NOT IN ('succeeded', 'failed', 'rolled_back')
                        AND (d.finished_at IS NULL OR d.status IN ('queued', 'running')), false) AS deploys,
                    COALESCE(d.status IN ('failed', 'rolled_back') AND NOT d.build_stopped
                        AND d.cause IS DISTINCT FROM {OUT_OF_REACH}, false) AS failed
             ) k
             WHERE s.team_id = {team_id} GROUP BY s.server_id"
        )
        .select_as()
        .await?;
        let mut sites: HashMap<i64, _> = sites
            .into_iter()
            .map(|(id, down, slow, failed)| (id, (down, slow, failed)))
            .collect();
        let ids: Vec<i64> = servers
            .iter()
            .map(|server| i64::try_from(server.id))
            .collect::<Result<_, _>>()?;
        let disks = DiskOutlook::for_servers(&ids).await?;
        let mut stopped = database_answers::stopped_kinds(servers).await?;
        Ok(servers
            .iter()
            .zip(ids)
            .map(|(server, id)| {
                let (down, slow, failed) = sites.remove(&id).unwrap_or_default();
                let mut unreachable: Vec<_> = server.database_unreachable.iter().map(|(kind, _)| *kind).collect();
                unreachable.dedup();
                let marks = Self {
                    unreachable,
                    down,
                    slow,
                    failed,
                    disk_almost_full: disks.get(&id).is_some_and(DiskOutlook::almost_full),
                    stopped: stopped.remove(&server.id).unwrap_or_default(),
                    measured_at: server.latest_metric.as_ref().map(|metric| metric.captured_at),
                };
                (server.public_id, marks)
            })
            .collect())
    }
}
