use laravel::rate_limit::{self, Limit};
use laravel::{cache, prelude::*};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sokmo_engine::{OutputStream, SiteTarget};
use sokmo_mcp::{QueueState, QueueStatus};

use crate::models::{DaemonStatus, Site};
use crate::services::remote::Remote;
use crate::services::site_data::{JobId, QueueAction, Report};
use crate::support::redact::Redactor;

#[derive(Serialize, Deserialize)]
pub struct Database {
    name: String,
    role: String,
    facts: Facts,
}

#[derive(Serialize, Deserialize)]
struct Facts {
    version: u32,
    bytes: u64,
    connections: u64,
    tables: u64,
    largest: Vec<Table>,
}

#[derive(Serialize, Deserialize)]
struct Table {
    name: String,
    bytes: u64,
}

pub async fn database(site: &Site, refresh: bool) -> laravel::Result<Database> {
    if site.database == "none" {
        return Err(laravel::abort(404));
    }
    let key = format!("site:database:{}", site.public_id);
    if !refresh && let Some(data) = cache::get(&key).await? {
        return Ok(data);
    }
    rate_limit::attempt(&format!("{key}:reads"), Limit::per_minute(10)).await??;
    let target = database_target(site).await?;
    let mut facts: Facts = query(site, &target, Report::Database).await?;
    let redactor = Redactor::for_site(site);
    facts.largest.truncate(5);
    for table in &mut facts.largest {
        clean(&mut table.name, &redactor, 256);
    }
    let data = Database {
        name: target.database.clone(),
        role: target.database,
        facts,
    };
    cache::put(&key, &data, 60.seconds()).await?;
    Ok(data)
}

pub async fn workers(site: &Site) -> laravel::Result<Vec<DaemonStatus>> {
    cache::remember(
        &format!("site:workers:{}:{}", site.public_id, site.workers),
        15.seconds(),
        async || {
            let remote = laravel::resolve::<dyn Remote>().await?;
            let connection = remote.connect_for_poll(&site.server).await?;
            let states = super::sites::unit_states(&connection, site).await?;
            Ok(states[1..states.len() - 1].to_vec())
        },
    )
    .await
}

fn queue_key(site: &Site) -> String {
    format!("site:queue:{}", site.public_id)
}

pub async fn queue(site: &Site) -> laravel::Result<QueueStatus> {
    if !super::environments::database_queue(site) {
        return Ok(QueueStatus {
            state: QueueState::Unsupported,
            queues: vec![],
            failed: vec![],
        });
    }
    cache::remember(&queue_key(site), 15.seconds(), async || {
        let target = database_target(site).await?;
        let mut status: QueueStatus = query(site, &target, Report::Queue).await?;
        redact_failures(&mut status, &Redactor::for_site(site));
        Ok(status)
    })
    .await
}

fn redact_failures(status: &mut QueueStatus, redactor: &Redactor) {
    for row in &mut status.queues {
        clean(&mut row.queue, redactor, 256);
    }
    status.failed.truncate(50);
    for job in &mut status.failed {
        if JobId::parse(&job.job_id).is_none() || redactor.redact(&job.job_id) != job.job_id {
            job.job_id.clear();
        }
        clean(&mut job.name, redactor, 256);
        clean(&mut job.queue, redactor, 256);
        clean(&mut job.failed_at, redactor, 64);
        clean(&mut job.error, redactor, 4096);
    }
}

fn clean(text: &mut String, redactor: &Redactor, limit: usize) {
    *text = redactor.redact(text);
    text.truncate(text.floor_char_boundary(limit));
}

async fn database_target(site: &Site) -> laravel::Result<SiteTarget> {
    let target = site.target()?;
    let db = site.databases().first_or_fail().await?;
    if db.username != target.database || db.name != target.database {
        return Err(laravel::abort(409));
    }
    Ok(target)
}

async fn query<T: DeserializeOwned>(site: &Site, target: &SiteTarget, report: Report) -> laravel::Result<T> {
    let remote = laravel::resolve::<dyn Remote>().await?;
    let (connection, command) = if site.database_server_id.is_some() {
        let host = super::databases::host(site).await?;
        let command = sokmo_engine::agent::RemoteDatabase::Status {
            site: site.database_identity(),
            queue: matches!(report, Report::Queue),
        }
        .command()?;
        (remote.connect_for_poll(&host).await?, command)
    } else {
        let connection = remote.connect_for_poll(&site.server).await?;
        let command = report.command(target, connection.agent());
        (connection, command)
    };
    let mut running = connection.runner.run(&command).await?;
    let mut output = String::new();
    while let Some(line) = running.next_line().await {
        if line.stream == OutputStream::Stdout {
            if output.len() + line.text.len() > 3 * 1024 * 1024 {
                return Err(laravel::abort(502));
            }
            output.push_str(&line.text);
        }
    }
    if !running.wait().await?.success() {
        return Err(laravel::abort(502));
    }
    serde_json::from_str(&output).map_err(|_| laravel::abort(502))
}

pub async fn run(site: &Site, action: &QueueAction) -> laravel::Result<()> {
    if !super::environments::database_queue(site) || site.current_release_id.is_none() {
        return Err(laravel::abort(409));
    }
    rate_limit::attempt(&format!("site:queue:actions:{}", site.public_id), Limit::per_minute(15)).await??;
    let target = site.target()?;
    let remote = laravel::resolve::<dyn Remote>().await?;
    let connection = remote.connect(&site.server).await?;
    let command = action.command(&target, connection.agent());
    let mut running = connection.runner.run(&command).await?;
    while running.next_line().await.is_some() {}
    let exit = running.wait().await;
    // A bulk retry can change some rows even if the application exits with an error.
    cache::forget(&queue_key(site)).await?;
    if !exit?.success() {
        return Err(laravel::abort(502));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cached_report_has_no_payload_secrets_or_partial_utf8() {
        let redactor = Redactor::for_environment_with_config(
            "DATABASE_URL=postgres://site:p%40ss@localhost/site\nTOKEN=private-value",
            &["DATABASE_URL".into()],
        );
        let mut status: QueueStatus = serde_json::from_value(serde_json::json!({
            "state":"ready", "queues":[],
            "failed":[{
                "name":"private-value", "job_id":"all","queue":"high",
                "failed_at":"2026-12-01T00:00:00Z","payload":"hidden payload",
                "error":format!("postgres://site:p%40ss@localhost/site p@ss\n{}", "🛠".repeat(2000))
            }]
        }))
        .unwrap();
        redact_failures(&mut status, &redactor);
        let job = &status.failed[0];
        assert_eq!(job.name, "[redacted]");
        assert!(job.job_id.is_empty());
        assert!(job.error.starts_with("[redacted] [redacted]\n"));
        assert!((4093..=4096).contains(&job.error.len()));
        assert!(!serde_json::to_string(&status).unwrap().contains("payload"));
    }
}
