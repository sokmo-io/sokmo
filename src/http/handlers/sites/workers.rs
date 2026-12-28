//! Who does the jobs of a site: its processes, and what the settings refuse for them.

use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::Serialize;

use super::SiteSettings;
use crate::actions::{horizon, sites};
use crate::models::{Daemon, DaemonKind, DaemonStatus, Server, Site};

#[derive(Serialize)]
pub(super) struct DaemonRow {
    kind: DaemonKind,
    unit_name: String,
    status: DaemonStatus,
    last_run_at: Option<Timestamp>,
    last_run_failed: Option<bool>,
    checked_at: Option<Timestamp>,
    stopped_at: Option<Timestamp>,
}

pub(super) async fn daemons(site_id: u64) -> laravel::Result<Vec<DaemonRow>> {
    let daemons: Vec<DaemonRow> = Daemon::query()
        .filter(Daemon::site_id.eq(site_id))
        .order_by(Daemon::id)
        .get()
        .await?
        .into_iter()
        .map(|daemon| DaemonRow {
            kind: daemon.kind,
            unit_name: daemon.unit_name,
            status: daemon.status,
            last_run_at: daemon.last_run_at,
            last_run_failed: daemon.last_run_failed,
            checked_at: daemon.checked_at,
            stopped_at: daemon.stopped_at,
        })
        .collect();
    Ok(daemons)
}

/// Who does the jobs, and for which queues.
pub(super) async fn refuse_workers(input: &SiteSettings, site: &Site, server: &Server) -> laravel::Result<()> {
    if let Some(queues) = input.queues.present().filter(|queues| *queues != &site.queues.0)
        && let Some(reason) = sites::queues_refusal(server, queues)
    {
        invalid!(queues => reason);
    }
    if input.horizon.present().is_some_and(|on| *on && !site.horizon)
        && let Some(reason) = horizon::refusal(site, server).await?
    {
        invalid!(horizon => reason);
    }
    Ok(())
}
