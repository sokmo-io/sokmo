//! What the PHP of each site really used, for the marks on its PHP page. The server counts; the panel
//! keeps only the newest answer, one small row for each site.

use laravel::model::row;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde::Serialize;
use sokmo_engine::agent;
use sokmo_engine::php::usage::{self, Peak, SiteUsage, Times, USAGE_AGENT};

use super::php_settings;
use crate::models::{Runtime, Server, Site, SitePhpChange, SitePhpUsage};
use crate::services::commands::capture_data;
use crate::services::remote::Connection;

/// A year: more than any number here can be old.
const MOST_SECONDS: i64 = 366 * 24 * 60 * 60;
/// Seconds. The server reads its log every 5 minutes.
const LOG_LATE: u64 = 15 * 60;

/// Whether the server's agent answers `php usage`.
fn supported(server: &Server) -> bool {
    server.ssh_user == agent::USER
        && server
            .agent_version
            .as_deref()
            .and_then(|version| agent::parse_version(&format!("sokmo-agent {version}")))
            .is_some_and(|version| version >= USAGE_AGENT)
}

/// Asks a server with PHP sites, and keeps its answer. An old agent is not asked.
pub async fn refresh(connection: &Connection, server: &Server) -> laravel::Result<()> {
    if !supported(server) {
        return Ok(());
    }
    if php_sites(server.id).await?.is_empty() {
        return Ok(());
    }
    let answer = capture_data(&*connection.runner, &usage::read()).await?;
    if !answer.succeeded {
        return Err(laravel::Error::msg(format!(
            "The server did not finish ({}): {}",
            answer.exit,
            answer.last_line()
        )));
    }
    let Some(reports) = usage::parse(&answer.lines.join("\n")) else {
        return Err(laravel::Error::msg("The server’s answer about PHP was not readable."));
    };
    let answered_at = laravel::now().timestamp();
    // A site can have moved away while the server counted.
    let sites = php_sites(server.id).await?;
    let rows: Vec<_> = reports
        .into_iter()
        // A server speaks only about its own sites.
        .filter(|report| sites.contains(&report.site))
        .map(|report| {
            row!(SitePhpUsage {
                site_id: report.site,
                report: laravel::db::Json(report),
                answered_at,
            })
        })
        .collect();
    if !rows.is_empty() {
        SitePhpUsage::upsert(
            rows,
            [SitePhpUsage::site_id],
            (SitePhpUsage::report, SitePhpUsage::answered_at),
        )
        .await?;
    }
    Ok(())
}

async fn php_sites(server_id: u64) -> laravel::Result<Vec<u64>> {
    Site::query()
        .filter(Site::server_id.eq(server_id) & Site::runtime.eq(Runtime::Php))
        .pluck(Site::id)
        .await
}

/// Requests that PHP ended in the last days, for the site's first page. Only the worst limit.
#[derive(Serialize)]
pub struct PhpLimit {
    of: &'static str,
    #[serde(flatten)]
    hit: Hit,
}

impl PhpLimit {
    /// `None` when no request ran into a limit since the values changed.
    pub async fn load(site: &Site) -> laravel::Result<Option<Self>> {
        if site.runtime != Runtime::Php {
            return Ok(None);
        }
        let Some(mut used) = PhpUsed::load(site.id).await? else {
            return Ok(None);
        };
        if used.hits.memory.is_none() && used.hits.seconds.is_none() {
            return Ok(None);
        }
        let changes = php_settings::last_changes(site.id).await?;
        let change = php_settings::pages_change(&changes);
        used.changed(change);
        let changed_at = change.and_then(|change| change.finished_at);
        let hits = [("memory", used.hits.memory), ("seconds", used.hits.seconds)];
        Ok(hits.into_iter().find_map(|(of, hit)| {
            hit.filter(|hit| changed_at.is_none_or(|changed| hit.last > changed))
                .map(|hit| Self { of, hit })
        }))
    }
}

/// For the PHP page. All times are by the panel's clock.
#[derive(Serialize)]
pub struct PhpUsed {
    read_at: Timestamp,
    /// Up to when the server's log was read, when that is long ago. Nobody knows of later failures.
    #[serde(skip_serializing_if = "Option::is_none")]
    log_unread_since: Option<Timestamp>,
    /// Up to when the server's log was read.
    log_read_at: Timestamp,
    /// Since when the failures count, after the server saw new values or could not read its log.
    #[serde(skip_serializing_if = "Option::is_none")]
    failures_since: Option<Timestamp>,
    since: Timestamp,
    requests: u64,
    /// Processes that run now.
    #[serde(skip_serializing_if = "Option::is_none")]
    running: Option<u64>,
    /// Bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    memory: Option<Most>,
    #[serde(skip_serializing_if = "Option::is_none")]
    processes: Option<Most>,
    /// Bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    upload: Option<Most>,
    /// Milliseconds that count for the limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    seconds: Option<Most>,
    /// Milliseconds with all waiting.
    #[serde(skip_serializing_if = "Option::is_none")]
    slowest: Option<Most>,
    /// How often a request ran into the limit of each value.
    hits: Hits,
}

#[derive(Serialize)]
struct Most {
    most: u64,
    at: Timestamp,
}

#[derive(Serialize)]
struct Hits {
    #[serde(skip_serializing_if = "Option::is_none")]
    memory: Option<Hit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    processes: Option<Hit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    seconds: Option<Hit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fields: Option<Hit>,
}

#[derive(Serialize)]
struct Hit {
    /// `None` when older failures, from before the values changed, are in the number.
    #[serde(skip_serializing_if = "Option::is_none")]
    count: Option<u64>,
    last: Timestamp,
}

impl PhpUsed {
    /// `None` until the server answered once.
    pub async fn load(site_id: u64) -> laravel::Result<Option<Self>> {
        let newest = SitePhpUsage::query()
            .filter(SitePhpUsage::site_id.eq(site_id))
            .first()
            .await?;
        Ok(newest.map(|row| Self::new(&row.report.0, row.answered_at)))
    }

    /// Takes away the numbers that say nothing about the values of now: those with failures from before
    /// this change. The server can have the new values from its start on.
    pub fn changed(&mut self, change: Option<&SitePhpChange>) {
        let counted_since = self.failures_since.unwrap_or(self.since);
        if change.is_none_or(|change| change.created_at <= counted_since) {
            return;
        }
        let Hits {
            memory,
            processes,
            seconds,
            fields,
        } = &mut self.hits;
        for hit in [memory, processes, seconds, fields].into_iter().flatten() {
            hit.count = None;
        }
    }

    fn new(report: &SiteUsage, answered_at: Timestamp) -> Self {
        let SiteUsage { read_at, usage, .. } = report;
        // The clock of a server can be wrong, but it knows how long ago something was.
        let when = |at: u64| {
            let ago = i64::try_from(read_at.saturating_sub(at)).unwrap_or(0).min(MOST_SECONDS);
            answered_at.minus(ago.seconds())
        };
        let most = |peak: Option<Peak>| {
            peak.map(|peak| Most {
                most: peak.most,
                at: when(peak.at),
            })
        };
        let hit = |times: Option<Times>| {
            times.map(|times| Hit {
                count: Some(times.count),
                last: when(times.last),
            })
        };
        Self {
            read_at: answered_at,
            log_unread_since: report
                .log_read_at
                .filter(|at| read_at.saturating_sub(*at) > LOG_LATE)
                .map(when),
            log_read_at: report.log_read_at.map_or(answered_at, when),
            failures_since: report.failures_since.map(when),
            since: when(usage.since),
            requests: usage.requests,
            running: report.running,
            memory: most(usage.memory),
            processes: most(usage.busy),
            upload: most(usage.upload),
            seconds: most(usage.work),
            slowest: most(usage.slowest),
            hits: Hits {
                memory: hit(usage.out_of_memory),
                processes: hit(usage.full),
                seconds: hit(usage.out_of_time),
                fields: hit(usage.too_many_fields),
            },
        }
    }
}
