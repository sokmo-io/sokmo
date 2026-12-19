use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::{Dates, Timestamp};
use serde::Serialize;

use crate::http::resources::SiteDetail;
use crate::models::{
    Deployment, DeploymentPolicy, DeploymentStatus, DeploymentStep, SitePolicy, StepStatus, Trigger, User,
};

#[derive(Serialize)]
struct DeploymentDetail {
    id: u64,
    status: DeploymentStatus,
    trigger: Trigger,
    actor: String,
    sha: String,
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

/// Why a deploy did not succeed, for the page's "Oyen found the cause" box...
#[derive(Serialize)]
struct Cause {
    summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

#[derive(Serialize)]
struct StepRow {
    position: i16,
    key: String,
    label: String,
    command: String,
    status: StepStatus,
    output: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i32>,
}

#[derive(Serialize)]
struct LogLine {
    /// When the line was written, as an ISO 8601 timestamp...
    t: Timestamp,
    msg: String,
    kind: LogKind,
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

    let steps = deployment.steps().order_by(DeploymentStep::position).get().await?;
    let log = log(&deployment, &steps);
    let cause = cause(&deployment, &steps);
    let can_deploy = user.can(SitePolicy::deploy, &*deployment.site).await?;
    let site = SiteDetail::from(&*deployment.site);
    let steps: Vec<StepRow> = steps.into_iter().map(StepRow::from).collect();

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
        let start = clock(started_at, elapsed_ms);
        let duration_ms = i64::from(step.duration_ms.unwrap_or_default());
        let end = clock(started_at, elapsed_ms + duration_ms);
        elapsed_ms += duration_ms;

        if step.status == StepStatus::Skipped {
            lines.push(LogLine {
                t: start,
                msg: format!("{}: skipped", step.label),
                kind: LogKind::Warn,
            });
            continue;
        }

        let output_kind = if step.status == StepStatus::Failed {
            LogKind::Err
        } else {
            LogKind::Info
        };

        // A step that failed before it ran anything (no GitHub App, say) has no command to show.
        if !step.command.trim().is_empty() {
            lines.push(LogLine {
                t: start,
                msg: format!("$ {}", step.command),
                kind: LogKind::Info,
            });
        }
        lines.extend(
            step.output
                .lines()
                .filter(|line| !line.trim().is_empty())
                .map(|line| LogLine {
                    t: start,
                    msg: line.to_owned(),
                    kind: output_kind,
                }),
        );

        match step.status {
            StepStatus::Ok => lines.push(LogLine {
                t: end,
                msg: format!("{} done in {:.1}s", step.label, duration_ms as f64 / 1000.0),
                kind: LogKind::Ok,
            }),
            StepStatus::Failed => lines.push(LogLine {
                t: end,
                msg: format!("{} failed", step.label),
                kind: LogKind::Err,
            }),
            _ => {}
        }
    }

    lines
}

fn clock(started_at: Timestamp, elapsed_ms: i64) -> Timestamp {
    started_at.plus(elapsed_ms.milliseconds())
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
            id: deployment.id,
            duration_ms: deployment.duration_ms(),
            previous_sha: deployment
                .previous_release
                .as_ref()
                .map(|release| release.short_sha().to_owned()),
            sha: deployment.release.short_sha().to_owned(),
            message: deployment.release.message.clone(),
            status: deployment.status,
            trigger: deployment.trigger,
            actor: deployment.actor,
            started_at: deployment.started_at,
            finished_at: deployment.finished_at,
            created_at: deployment.created_at,
        }
    }
}

impl From<DeploymentStep> for StepRow {
    fn from(step: DeploymentStep) -> Self {
        Self {
            position: step.position,
            key: step.key,
            label: step.label,
            command: step.command,
            status: step.status,
            output: step.output,
            duration_ms: step.duration_ms,
        }
    }
}
