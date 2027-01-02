use laravel::rate_limit::{self, Limit};
use laravel::str::Uuid;
use laravel::{cache, prelude::*};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sokmo_engine::database::{LOCKED, UTF8_AGENT};
use sokmo_engine::{OutputStream, RunningCommand, SiteTarget};
use sokmo_mcp::{AppCommand, CommandResult, FailedStore, QueueState, QueueStatus};

use crate::actions::example_answers;
use crate::actions::log_sources::has_agent;
use crate::actions::sites::{RestartBusy, Turn};
use crate::models::{DaemonStatus, Runtime, ServerStatus, Site, SiteStatus};
use crate::services::remote::Remote;
use crate::services::site_data::{JobId, QueueAction, Report};
use crate::support::redact::Redactor;

/// What a page gets: the answer, or that something else holds a table.
#[derive(Serialize)]
#[serde(untagged)]
pub enum Seen<T> {
    Answer(T),
    Locked(&'static str),
}

impl<T> Seen<T> {
    /// Every other error leaves the page without an answer.
    pub fn of(read: laravel::Result<T>) -> Option<Self> {
        match read {
            Ok(answer) => Some(Self::Answer(answer)),
            Err(error) => error.is::<TableLocked>().then_some(Self::Locked("locked")),
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("A table is in use, for example by a migration. Try again in a minute.")]
pub struct TableLocked;

/// A command of the app would change something else than the page shows.
#[derive(Debug, thiserror::Error)]
#[error("This app may keep its failed jobs elsewhere, so Sokmo does not change them here. Use the app’s own commands.")]
pub struct FailuresElsewhere;

#[derive(Serialize, Deserialize)]
pub struct Database {
    name: String,
    role: String,
    /// Whether its server makes the next one in UTF-8. Only beside `encoding`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    new_in_utf8: Option<bool>,
    facts: Facts,
}

#[derive(Serialize, Deserialize)]
struct Facts {
    version: u32,
    /// Such as `9.7`, for a program whose first number does not say enough.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    release: Option<String>,
    /// Only of a database in PostgreSQL that is not in UTF-8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    encoding: Option<String>,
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

impl Database {
    pub fn bytes(&self) -> u64 {
        self.facts.bytes
    }

    pub fn tables(&self) -> u64 {
        self.facts.tables
    }

    /// The first number of the program's version.
    pub fn version(&self) -> u32 {
        self.facts.version
    }

    /// The version of MySQL, such as `9.7`.
    pub fn release(&self) -> Option<&str> {
        self.facts.release.as_deref()
    }
}

/// After a switch, the numbers are those of another database.
pub(super) async fn forget_database(site_id: Option<u64>) -> laravel::Result<()> {
    if let Some(site) = Site::query().find(site_id.unwrap_or_default()).await? {
        cache::forget(&format!("site:database:{}", site.public_id)).await?;
        super::database_sizes::keep_one(site.id, None).await?;
    }
    Ok(())
}

pub async fn database(site: &Site, refresh: bool) -> laravel::Result<Database> {
    if !site.uses_program() {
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
    facts.encoding = facts.encoding.filter(|name| name != "UTF8");
    if let Some(name) = facts.encoding.as_mut().filter(|name| *name != "SQL_ASCII") {
        clean(name, &redactor, 64);
    }
    let new_in_utf8 = match facts.encoding {
        Some(_) => Some(makes_utf8(site).await?),
        None => None,
    };
    facts.largest.truncate(5);
    for table in &mut facts.largest {
        clean(&mut table.name, &redactor, 256);
    }
    let data = Database {
        name: target.database.clone(),
        role: target.database,
        new_in_utf8,
        facts,
    };
    cache::put(&key, &data, 60.seconds()).await?;
    super::database_sizes::keep_one(site.id, Some(data.bytes())).await?;
    Ok(data)
}

/// Without the agent, the panel makes the database itself.
async fn makes_utf8(site: &Site) -> laravel::Result<bool> {
    if site.database_server_id.is_none() {
        return Ok(!site.server.on_agent() || has_agent(&site.server, UTF8_AGENT));
    }
    Ok(has_agent(&super::databases::host(site).await?, UTF8_AGENT))
}

pub async fn workers(site: &Site) -> laravel::Result<Vec<DaemonStatus>> {
    let key = workers_key(site.public_id, site.workers, site.horizon).await?;
    cache::remember(&key, 15.seconds(), async || {
        if example_answers::owner().await?.is_some() {
            return Ok(vec![DaemonStatus::Active; usize::try_from(site.workers)?]);
        }
        let remote = laravel::resolve::<dyn Remote>().await?;
        let connection = remote.connect_for_poll(&site.server).await?;
        let states = super::sites::unit_states(&connection, site).await?;
        Ok(states[1..states.len() - 1].to_vec())
    })
    .await
}

fn worker_generation(site: Uuid) -> String {
    format!("site:workers:{site}:generation")
}

async fn workers_key(site: Uuid, workers: i16, horizon: bool) -> laravel::Result<String> {
    let generation = cache::get::<Uuid>(&worker_generation(site)).await?.unwrap_or_default();
    Ok(format!("site:workers:{site}:{workers}:{horizon}:{generation}"))
}

async fn invalidate_workers(site: Uuid) -> laravel::Result<()> {
    // An earlier poll can still finish, but only under its old key.
    cache::put(&worker_generation(site), Uuid::new_v4(), 1.day()).await
}

/// After a restart, the page does not show the workers from before it. The restart itself counts, also when this fails.
pub(super) async fn forget_workers(site: &Site) {
    if let Err(error) = invalidate_workers(site.public_id).await {
        tracing::warn!(site_id = site.id, %error, "could not forget the states of the workers");
    }
}

fn queue_key(site: &Site) -> String {
    format!("site:queue:{}", site.public_id)
}

pub async fn queue(site: &Site) -> laravel::Result<QueueStatus> {
    Ok(queue_reading(site).await?.status)
}

#[derive(Serialize)]
pub struct QueueReading {
    #[serde(flatten)]
    status: QueueStatus,
    counts_jobs: bool,
}

pub async fn queue_reading(site: &Site) -> laravel::Result<QueueReading> {
    let queue = super::environments::queue(site);
    // Sokmo cannot look into the file of a SQLite database.
    let status = if site.uses_program() {
        // Whatever the driver is: Laravel records the failed jobs of every worker in this database, and jobs from
        // before a change of the driver can still wait there.
        cache::remember(&queue_key(site), 15.seconds(), async || {
            let target = database_target(site).await?;
            let mut status: QueueStatus = query(site, &target, Report::Queue).await?;
            redact_failures(&mut status, &Redactor::for_site(site));
            Ok(status)
        })
        .await?
    } else {
        QueueStatus {
            state: QueueState::Unsupported,
            connection: None,
            driver: queue.driver,
            waits_for_restart: false,
            failed_store: FailedStore::Unknown,
            missing_tables: vec![],
            origins: None,
            queues: vec![],
            failed: vec![],
        }
    };
    let (counts_jobs, failed_store) = super::environments::queue_stores(site).await?;
    Ok(QueueReading {
        counts_jobs,
        status: QueueStatus {
            connection: queue.connection,
            driver: queue.driver,
            waits_for_restart: queue.waits_for_restart,
            failed_store,
            ..status
        },
    })
}

fn redact_failures(status: &mut QueueStatus, redactor: &Redactor) {
    for row in &mut status.queues {
        clean(&mut row.queue, redactor, 256);
    }
    // The report stops one after the most that a page says.
    status.origins = status.origins.take().filter(|origins| origins.len() <= 50);
    for origin in status.origins.iter_mut().flatten() {
        clean(&mut origin.queue, redactor, 256);
        if let Some(connection) = &mut origin.connection {
            clean(connection, redactor, 256);
        }
    }
    status.failed.truncate(50);
    for job in &mut status.failed {
        if JobId::parse(&job.job_id).is_none() || redactor.redact(&job.job_id) != job.job_id {
            job.job_id.clear();
        }
        clean(&mut job.name, redactor, 256);
        clean(&mut job.queue, redactor, 256);
        if let Some(connection) = &mut job.connection {
            clean(connection, redactor, 256);
        }
        clean(&mut job.failed_at, redactor, 64);
        clean(&mut job.error, redactor, 4096);
    }
}

fn clean(text: &mut String, redactor: &Redactor, limit: usize) {
    *text = redactor.redact(text);
    text.truncate(text.floor_char_boundary(limit));
}

/// The jobs in the site's database that are not done: those that wait, are for later or are being worked on, in every
/// queue. It asks the server each time, and an answer that does not say it is an error.
pub(super) async fn unfinished_jobs(site: &Site) -> laravel::Result<u64> {
    let mut site = site.clone();
    site.load_missing(Site::server).await?;
    let target = database_target(&site).await?;
    let status: QueueStatus = query(&site, &target, Report::Queue).await?;
    if status.missing_tables.iter().any(|table| table == "jobs") {
        return Ok(0);
    }
    if !matches!(status.state, QueueState::Ready) {
        return Err(laravel::Error::msg("the server did not say whether there are jobs"));
    }
    Ok(status.queues.iter().map(|queue| queue.pending + queue.reserved).sum())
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
    if example_answers::owner().await?.is_some() {
        return Ok(serde_json::from_value(example_answers::report(&report))?);
    }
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
        let command = report.command(target, site.database_program(), connection.agent());
        (connection, command)
    };
    let mut running = connection.runner.run(&command).await?;
    let mut output = String::new();
    let mut locked = false;
    while let Some(line) = running.next_line().await {
        locked |= line.stream == OutputStream::Stderr && line.text.contains(LOCKED);
        if line.stream == OutputStream::Stdout {
            if output.len() + line.text.len() > 3 * 1024 * 1024 {
                return Err(laravel::abort(502));
            }
            output.push_str(&line.text);
        }
    }
    if !running.wait().await?.success() {
        if locked {
            return Err(TableLocked.into());
        }
        return Err(laravel::abort(502));
    }
    serde_json::from_str(&output).map_err(|_| laravel::abort(502))
}

async fn limit_actions(site: &Site) -> laravel::Result<()> {
    rate_limit::attempt(&format!("site:queue:actions:{}", site.public_id), Limit::per_minute(15)).await??;
    Ok(())
}

pub async fn run_command(site: &Site, command: AppCommand) -> laravel::Result<CommandResult> {
    super::deployments::release_lock(site)?
        .get(async || {
            let site = Site::query()
                .filter(Site::id.eq(site.id) & Site::team_id.eq(site.team_id))
                .with(Site::server)
                .first_or_fail()
                .await?;
            super::site_move::ensure_idle(&site).await?;
            if site.server.team_id != site.team_id
                || site.current_release_id.is_none()
                || site.status == SiteStatus::Deploying
                || site.server.known_status() != ServerStatus::Ready
                || site.server.switch_holds_work()
                || site.removing()
                || site.environment_pending_at.is_some()
                || site.setup_status.is_busy()
                || super::php_versions::site_busy(&site).await?
            {
                return Err(super::deployments::SiteBusy::Work.into());
            }
            if !matches!(
                (site.runtime, command),
                (Runtime::Rust | Runtime::Php, AppCommand::MigrateStatus) | (_, AppCommand::QueueRestart)
            ) {
                return Err(laravel::abort(422));
            }
            limit_actions(&site).await?;
            let target = site.target()?;
            let remote = laravel::resolve::<dyn Remote>().await?;
            let connection = remote.connect_for_poll(&site.server).await?;
            let request = crate::services::site_data::app_command(&target, connection.agent(), command);
            let running = connection.runner.run(&request).await?;
            let (output, truncated) = command_output(running, &Redactor::for_site(&site)).await?;
            Ok(CommandResult {
                site_id: i64::try_from(site.id)?,
                command,
                output,
                truncated,
            })
        })
        .await?
        .ok_or_else(|| super::deployments::SiteBusy::Work.into())
}

async fn command_output(mut running: RunningCommand, redactor: &Redactor) -> laravel::Result<(String, bool)> {
    const LIMIT: usize = 8192;
    let mut output = String::new();
    let mut truncated = false;
    while let Some(line) = running.next_line().await {
        if !output.is_empty() {
            output.push('\n');
        }
        output.push_str(&redactor.redact(&line.text));
        if output.len() > LIMIT {
            output.truncate(output.floor_char_boundary(LIMIT));
            truncated = true;
            break;
        }
    }
    // wait drains any remaining output before checking the exit status.
    if !running.wait().await?.success() {
        return Err(laravel::abort(502));
    }
    Ok((output, truncated))
}

/// The site as it is now, when its app changes the failed jobs that the page shows, and nothing is about to change that.
async fn with_failures_here(site: &Site) -> laravel::Result<Site> {
    let site = Site::query()
        .filter(Site::id.eq(site.id) & Site::team_id.eq(site.team_id))
        .with(Site::server)
        .first_or_fail()
        .await?;
    if !site.uses_program() || site.current_release_id.is_none() {
        return Err(laravel::abort(409));
    }
    if site.environment_pending_at.is_some() || super::environments::busy(&site).await? {
        return Err(super::deployments::SiteBusy::Work.into());
    }
    if super::environments::failed_store(&site).await? != FailedStore::Here {
        return Err(FailuresElsewhere.into());
    }
    Ok(site)
}

pub async fn run(site: &Site, action: &QueueAction) -> laravel::Result<()> {
    super::site_move::ensure_idle(site).await?;
    let site = with_failures_here(site).await?;
    limit_actions(&site).await?;
    let remote = laravel::resolve::<dyn Remote>().await?;
    let connection = remote.connect(&site.server).await?;
    let mut turn = match Turn::take(&site).await {
        Err(error) if error.is::<RestartBusy>() => return Err(super::deployments::SiteBusy::Work.into()),
        result => result?,
    };
    let result = async {
        // A server can take seconds to answer, and somebody can save another setting in that time.
        let current = with_failures_here(&site).await?;
        if current.server_id != site.server_id {
            return Err(laravel::abort(409));
        }
        let command = action.command(&current.target()?, connection.agent());
        let answer = turn.run(&*connection.runner, &command).await;
        // A bulk retry can change some rows even if the application exits with an error.
        cache::forget(&queue_key(&current)).await?;
        if !answer?.succeeded {
            return Err(laravel::abort(502));
        }
        Ok(())
    }
    .await;
    turn.give_back().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[laravel::test(app = crate::testing::in_memory)]
    async fn a_late_worker_reading_cannot_replace_the_one_after_a_restart(
        _app: laravel::Application,
    ) -> laravel::Result<()> {
        let site = Uuid::nil();
        let first = workers_key(site, 1, false).await?;
        cache::remember(&first, 15.seconds(), async || {
            invalidate_workers(site).await?;
            cache::put(&workers_key(site, 1, false).await?, "active", 15.seconds()).await?;
            Ok("failed".to_owned())
        })
        .await?;
        let current: Option<String> = cache::get(&workers_key(site, 1, false).await?).await?;
        assert_eq!(current.as_deref(), Some("active"));
        Ok(())
    }

    #[tokio::test]
    async fn commands_hide_secrets_on_both_streams_before_cutting_output() {
        use sokmo_engine::{CommandExit, OutputLine};

        let redactor = Redactor::for_environment("TOKEN=example-value");
        let running = RunningCommand::finished(
            vec![
                OutputLine::stdout("example-value"),
                OutputLine::stderr(format!("{}example-value", "x".repeat(8176))),
                OutputLine::stdout("omitted"),
            ],
            CommandExit { code: Some(0) },
        );
        let (output, truncated) = command_output(running, &redactor).await.unwrap();
        assert!(truncated);
        assert_eq!(output.len(), 8192);
        assert!(output.starts_with("[redacted]\n"));
        assert!(output.ends_with("[reda"));
    }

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
