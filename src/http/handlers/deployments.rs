use laravel::str::Uuid;
use std::collections::HashMap;

use laravel::db;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::{Dates, Timestamp};
use serde::Serialize;

use crate::http::resources::SiteDetail;
use crate::models::{
    Deployment, DeploymentPolicy, DeploymentStatus, DeploymentStep, Site, SitePolicy, StepStatus, Trigger, User,
};

#[derive(Serialize)]
struct DeploymentDetail {
    id: Uuid,
    status: DeploymentStatus,
    cause: Option<String>,
    findings: Option<laravel::db::Json<Vec<sokmo_engine::Finding>>>,
    restored_healthy: Option<bool>,
    trigger: Trigger,
    actor: String,
    sha: String,
    full_sha: String,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    started_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    finished_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous_sha: Option<String>,
    created_at: Timestamp,
}

/// Why a deploy did not succeed, for the page's "Cause" box...
#[derive(Serialize)]
struct Cause {
    summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

/// How many of a step's past successful runs give its typical time, and how few are too few.
const TYPICAL_RUNS: i64 = 10;
const TYPICAL_RUNS_MIN: usize = 3;

/// A step as the deployment page and the site page's timeline show it.
#[derive(Serialize)]
pub(crate) struct StepRow {
    position: i16,
    key: String,
    label: String,
    command: String,
    status: StepStatus,
    output: String,
    /// `null` until the step starts, and for skipped steps.
    started_at: Option<Timestamp>,
    /// `null` until the step ends.
    finished_at: Option<Timestamp>,
    duration_ms: Option<i32>,
    /// The median of the site's last 10 successful runs of this step (other deploys), or `null`
    /// with fewer than 3.
    typical_duration_ms: Option<i64>,
}

#[derive(Serialize)]
struct LogLine {
    /// The line number, from 1. Stable while a deploy runs: lines are only ever added at the end.
    n: usize,
    /// When the line was written, as an ISO 8601 timestamp...
    t: Timestamp,
    msg: String,
    /// The step the line belongs to.
    step_key: String,
    level: LogKind,
    /// The same as `level`; kept for the current page.
    kind: LogKind,
}

#[derive(db::FromRow)]
struct PastRun {
    key: String,
    duration_ms: i32,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum LogKind {
    Info,
    Warn,
    Err,
    Ok,
}

pub async fn show(Authenticated(user): Authenticated<User>, mut deployment: Deployment) -> laravel::Result<Page> {
    user.authorize(DeploymentPolicy::view, &deployment).await?;

    deployment
        .load((
            Deployment::site.with(SiteDetail::relations()),
            Deployment::release,
            Deployment::previous_release,
        ))
        .await?;

    let steps = redacted_steps(&deployment, &deployment.site).await?;
    let log = log(&deployment, &steps);
    let cause = cause(&deployment, &steps);
    let can_deploy = user.can(SitePolicy::deploy, &*deployment.site).await?;
    let site = SiteDetail::from(&*deployment.site);
    let typical = typical_durations(&deployment, &steps).await?;
    let steps = step_rows(&deployment, steps, &typical);

    head::merge(Head::new().title(format!("Deploy {} · {}", deployment.release.short_sha(), site.domain)));

    Ok(inertia::render(
        "Deployments/Show",
        props! {
            deployment => DeploymentDetail::from(deployment),
            site,
            steps,
            log,
            can_deploy,
            if let Some(cause) = cause {
                cause,
            }
        },
    ))
}

/// The deploy log, rebuilt from the steps: each step's start, its output, and how it ended...
fn log(deployment: &Deployment, steps: &[DeploymentStep]) -> Vec<LogLine> {
    let Some(started_at) = deployment.started_at else {
        return Vec::new();
    };

    let mut lines = Vec::new();
    let mut elapsed_ms: i64 = 0;

    for step in steps.iter().filter(|step| step.status != StepStatus::Pending) {
        let (start, end) = step_clock(started_at, elapsed_ms, step);
        let duration_ms = i64::from(step.duration_ms.unwrap_or_default());
        elapsed_ms += duration_ms;
        let mut push = |t: Timestamp, msg: String, kind: LogKind| {
            lines.push(LogLine {
                n: lines.len() + 1,
                t,
                msg,
                step_key: step.key.clone(),
                level: kind,
                kind,
            });
        };

        if step.status == StepStatus::Skipped {
            push(start, format!("{}: skipped", step.label), LogKind::Warn);
            if step.key == "rollback" && deployment.cause.as_deref() == Some("server") {
                push(start, step.output.trim().to_owned(), LogKind::Warn);
            }
            continue;
        }

        let output_kind = if step.status == StepStatus::Failed {
            LogKind::Err
        } else {
            LogKind::Info
        };

        // A step that failed before it ran anything (no GitHub App, say) has no command to show.
        if !step.command.trim().is_empty() {
            push(start, format!("$ {}", step.command), LogKind::Info);
        }
        for line in step.output.lines().filter(|line| !line.trim().is_empty()) {
            push(start, line.to_owned(), output_kind);
        }

        match step.status {
            StepStatus::Ok => push(
                end,
                format!("{} done in {:.1}s", step.label, duration_ms as f64 / 1000.0),
                LogKind::Ok,
            ),
            StepStatus::Failed => push(end, format!("{} failed", step.label), LogKind::Err),
            _ => {}
        }
    }

    lines
}

fn clock(started_at: Timestamp, elapsed_ms: i64) -> Timestamp {
    started_at.plus(elapsed_ms.milliseconds())
}

/// When a step started and ended: as recorded, or, for steps recorded before the times were,
/// counted on from the deploy's start by the durations of the steps before it.
fn step_clock(deploy_started_at: Timestamp, elapsed_ms: i64, step: &DeploymentStep) -> (Timestamp, Timestamp) {
    let start = step.started_at.unwrap_or_else(|| clock(deploy_started_at, elapsed_ms));
    let end = step
        .finished_at
        .unwrap_or_else(|| start.plus(i64::from(step.duration_ms.unwrap_or_default()).milliseconds()));

    (start, end)
}

// Older deployments may include values that were previously considered harmless.
async fn redacted_steps(deployment: &Deployment, site: &Site) -> laravel::Result<Vec<DeploymentStep>> {
    let mut steps = deployment.steps().order_by(DeploymentStep::position).get().await?;
    let redactor = crate::support::redact::Redactor::for_site(site);
    for step in &mut steps {
        step.output = redactor.redact(&step.output);
    }
    Ok(steps)
}

/// The deployment's steps with their times and typical durations: two queries.
pub(crate) async fn step_timeline(deployment: &Deployment, site: &Site) -> laravel::Result<Vec<StepRow>> {
    let steps = redacted_steps(deployment, site).await?;
    let typical = typical_durations(deployment, &steps).await?;

    Ok(step_rows(deployment, steps, &typical))
}

/// The steps with their times, and how long each usually takes on this site.
fn step_rows(deployment: &Deployment, steps: Vec<DeploymentStep>, typical: &HashMap<String, i64>) -> Vec<StepRow> {
    let mut elapsed_ms: i64 = 0;

    steps
        .into_iter()
        .map(|step| {
            let (started_at, finished_at) = match (deployment.started_at, step.status) {
                (_, StepStatus::Pending | StepStatus::Skipped) | (None, _) => (step.started_at, step.finished_at),
                (Some(deploy_started_at), status) => {
                    let (start, end) = step_clock(deploy_started_at, elapsed_ms, &step);
                    elapsed_ms += i64::from(step.duration_ms.unwrap_or_default());
                    (Some(start), (status != StepStatus::Running).then_some(end))
                }
            };

            StepRow {
                typical_duration_ms: typical.get(&step.key).copied(),
                started_at,
                finished_at,
                position: step.position,
                key: step.key,
                label: step.label,
                command: step.command,
                status: step.status,
                output: step.output,
                duration_ms: step.duration_ms,
            }
        })
        .collect()
}

/// The median time of each step key over the site's last [`TYPICAL_RUNS`] successful runs of it
/// in other deploys, in one query for all keys. Keys with fewer than [`TYPICAL_RUNS_MIN`] runs are
/// left out.
async fn typical_durations(deployment: &Deployment, steps: &[DeploymentStep]) -> laravel::Result<HashMap<String, i64>> {
    let keys: Vec<&str> = steps.iter().map(|step| step.key.as_str()).collect();
    if keys.is_empty() {
        return Ok(HashMap::new());
    }
    let site_id = i64::try_from(deployment.site_id).unwrap_or(i64::MAX);
    let deployment_id = i64::try_from(deployment.id).unwrap_or(i64::MAX);
    let limit = TYPICAL_RUNS;

    let runs: Vec<PastRun> = db::query!(
        "SELECT key, duration_ms FROM (
            SELECT deployment_steps.key, deployment_steps.duration_ms,
                ROW_NUMBER() OVER (
                    PARTITION BY deployment_steps.key
                    ORDER BY deployment_steps.deployment_id DESC, deployment_steps.id DESC
                ) AS run
            FROM deployment_steps
            JOIN deployments ON deployments.id = deployment_steps.deployment_id
            WHERE deployments.site_id = {site_id}
                AND deployments.id <> {deployment_id}
                AND deployment_steps.status = 'ok'
                AND deployment_steps.duration_ms IS NOT NULL
                AND deployment_steps.key IN ({...keys})
        ) AS recent
        WHERE run <= {limit}"
    )
    .select_as()
    .await?;

    let mut by_key: HashMap<String, Vec<i64>> = HashMap::new();
    for run in runs {
        by_key.entry(run.key).or_default().push(i64::from(run.duration_ms));
    }

    Ok(by_key
        .into_iter()
        .filter(|(_, durations)| durations.len() >= TYPICAL_RUNS_MIN)
        .map(|(key, mut durations)| (key, median(&mut durations)))
        .collect())
}

/// The middle value, or the mean of the two middle values, rounded down.
fn median(values: &mut [i64]) -> i64 {
    values.sort_unstable();
    let middle = values.len() / 2;

    if values.len().is_multiple_of(2) {
        (values[middle - 1] + values[middle]) / 2
    } else {
        values[middle]
    }
}

/// The failed step, and the last thing it printed...
fn cause(deployment: &Deployment, steps: &[DeploymentStep]) -> Option<Cause> {
    if !matches!(
        deployment.status,
        DeploymentStatus::Failed | DeploymentStatus::RolledBack
    ) {
        return None;
    }

    let step = steps.iter().find(|step| step.status == StepStatus::Failed)?;

    Some(Cause {
        summary: format!("{} failed", step.label),
        detail: step
            .output
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(str::to_owned),
    })
}

impl From<Deployment> for DeploymentDetail {
    fn from(deployment: Deployment) -> Self {
        Self {
            id: deployment.public_id,
            duration_ms: deployment.duration_ms(),
            previous_sha: deployment
                .previous_release
                .as_ref()
                .map(|release| release.short_sha().to_owned()),
            full_sha: deployment.release.sha.clone(),
            sha: deployment.release.short_sha().to_owned(),
            message: deployment.release.message.clone(),
            status: deployment.status,
            cause: deployment.cause,
            findings: deployment.findings,
            restored_healthy: deployment.restored_healthy,
            trigger: deployment.trigger,
            actor: deployment.actor,
            started_at: deployment.started_at,
            finished_at: deployment.finished_at,
            created_at: deployment.created_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::median;

    #[test]
    fn the_median_takes_the_middle_or_the_mean_of_the_two_middles() {
        assert_eq!(median(&mut [30, 10, 20]), 20);
        assert_eq!(median(&mut [40, 10, 30, 20]), 25);
        assert_eq!(median(&mut [7]), 7);
    }
}
