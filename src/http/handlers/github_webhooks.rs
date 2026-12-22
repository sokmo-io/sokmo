use http::StatusCode;
use laravel::db;
use laravel::model::{create, update};
use laravel::prelude::*;
use serde_json::{Value, json};
use sokmo_github::webhook::{Conclusion, DELIVERY_HEADER, EVENT_HEADER, SIGNATURE_HEADER, WorkflowRunEvent};
use sokmo_github::{InstallationAction, WebhookEvent, parse_event, verify_signature};

use crate::actions::builds;
use crate::actions::failed_builds::{self, FailedRun};
use crate::models::{BuildFailure, GitHubApp, GitHubDelivery, PendingBuild};

type Answer = laravel::Result<(StatusCode, Json<Value>)>;

fn answer(status: StatusCode, body: Value) -> Answer {
    Ok((status, Json(body)))
}

/// GitHub App webhook deliveries.
///
/// Every delivery must carry a valid `X-Hub-Signature-256` for one of the registered apps; each
/// `X-GitHub-Delivery` id is handled once. A successful `workflow_run` on a site's repository and
/// branch queues that site's deploy. If that fails, the recorded build is scheduled later. A run
/// that failed there is noted on the site, for the person who waits for the deploy.
pub async fn store(request: Request) -> Answer {
    let body = request.content().cloned().unwrap_or_default();
    let signature = request.header(SIGNATURE_HEADER);

    let apps = GitHubApp::query().get().await?;
    let Some(app) = apps
        .into_iter()
        .find(|app| verify_signature(app.webhook_secret.as_bytes(), &body, signature).is_ok())
    else {
        return answer(StatusCode::UNAUTHORIZED, json!({ "error": "invalid_signature" }));
    };

    let (Some(delivery), Some(event)) = (request.header(DELIVERY_HEADER), request.header(EVENT_HEADER)) else {
        return answer(StatusCode::BAD_REQUEST, json!({ "error": "missing_headers" }));
    };

    let parsed = match parse_event(event, &body) {
        Ok(parsed) => parsed,
        Err(error) => return answer(StatusCode::BAD_REQUEST, json!({ "error": error.to_string() })),
    };

    match parsed {
        WebhookEvent::WorkflowRun(event) => {
            let Some(run) = event.successful_run() else {
                let Some(run) = failed_run(&event) else {
                    return answer(StatusCode::OK, json!({ "status": "ignored" }));
                };
                if GitHubDelivery::query()
                    .filter(GitHubDelivery::delivery_id.eq(delivery_key(delivery)))
                    .exists()
                    .await?
                {
                    return answer(StatusCode::OK, json!({ "status": "duplicate" }));
                }
                // The delivery is recorded last: if the queue is away, GitHub's redelivery is not a duplicate,
                // and two jobs for one run note it once.
                let sites = failed_builds::check(app.team_id, &run).await?;
                if sites == 0 {
                    return answer(StatusCode::OK, json!({ "status": "ignored" }));
                }
                return match record(delivery, "workflow_run", None).await {
                    Err(error) if !db::is_unique_violation(&error) => Err(error),
                    _ => answer(StatusCode::ACCEPTED, json!({ "status": "noted", "sites": sites })),
                };
            };
            let Some(branch) = run.head_branch.as_deref() else {
                return answer(StatusCode::OK, json!({ "status": "ignored" }));
            };
            let Some(installation_id) = event.installation.as_ref().map(|installation| installation.id) else {
                return answer(StatusCode::OK, json!({ "status": "ignored" }));
            };
            let build = PendingBuild {
                team_id: app.team_id,
                installation_id,
                repository: event.repository.full_name.to_lowercase(),
                branch: branch.to_owned(),
                sha: run.head_sha.to_lowercase(),
                run_id: run.id,
                run_attempt: run.run_attempt.unwrap_or(1),
                message: run.head_commit.as_ref().map(|c| c.message.clone()).unwrap_or_default(),
            };
            let recorded = match record(delivery, "workflow_run", Some(build)).await {
                Err(error) if db::is_unique_violation(&error) => unfinished(delivery).await?,
                recorded => Some(recorded?),
            };
            let Some(mut recorded) = recorded else {
                return answer(StatusCode::OK, json!({ "status": "duplicate" }));
            };

            match builds::schedule(&mut recorded).await {
                Ok(sites) => answer(StatusCode::ACCEPTED, json!({ "status": "queued", "sites": sites })),
                Err(error) => {
                    tracing::error!(delivery_id = recorded.id, %error, "could not schedule a GitHub build yet");
                    answer(StatusCode::ACCEPTED, json!({ "status": "pending" }))
                }
            }
        }
        WebhookEvent::Installation(event) => {
            let mut app = app;
            let id = event.installation.id;
            let installation_id = match event.action {
                InstallationAction::Created
                | InstallationAction::Unsuspend
                | InstallationAction::NewPermissionsAccepted => Some(id),
                InstallationAction::Deleted | InstallationAction::Suspend if app.installation_id == Some(id) => None,
                _ => app.installation_id,
            };
            let saved = db::transaction(async |_| {
                record(delivery, "installation", None).await?;
                update!(app { installation_id }).await
            })
            .await;
            match saved {
                Err(error) if db::is_unique_violation(&error) => {
                    answer(StatusCode::OK, json!({ "status": "duplicate" }))
                }
                saved => {
                    saved?;
                    answer(StatusCode::OK, json!({ "status": "ok" }))
                }
            }
        }
        WebhookEvent::Ping(_) | WebhookEvent::Push(_) | WebhookEvent::Other(_) => {
            answer(StatusCode::OK, json!({ "status": "ignored" }))
        }
    }
}

/// The run, if it may have been a site's build and did not succeed.
fn failed_run(event: &WorkflowRunEvent) -> Option<FailedRun> {
    let run = event.failed_run()?;
    // GitHub can add `@<ref>` to the path.
    let path = run.path.as_deref()?.split('@').next()?;
    Some(FailedRun {
        installation_id: event.installation.as_ref()?.id,
        repository: event.repository.full_name.to_lowercase(),
        branch: run.head_branch.clone()?,
        sha: run.head_sha.to_lowercase(),
        message: run.head_commit.as_ref().map(|c| c.message.clone()).unwrap_or_default(),
        workflow: path.strip_prefix(".github/workflows/")?.to_owned(),
        run_id: run.id,
        run_attempt: run.run_attempt.unwrap_or(1),
        reason: match run.conclusion? {
            Conclusion::TimedOut => BuildFailure::TimedOut,
            Conclusion::StartupFailure => BuildFailure::NotStarted,
            _ => BuildFailure::Failed,
        },
        failed_at: run
            .updated_at
            .as_deref()
            .and_then(|at| at.parse().ok())
            .unwrap_or_else(|| laravel::now().timestamp()),
    })
}

async fn record(delivery: &str, event: &str, pending_build: Option<PendingBuild>) -> laravel::Result<GitHubDelivery> {
    create!(GitHubDelivery {
        delivery_id: delivery_key(delivery),
        event,
        pending_build,
    })
    .await
}

/// The recorded delivery, if its build still has jobs to schedule.
async fn unfinished(delivery: &str) -> laravel::Result<Option<GitHubDelivery>> {
    GitHubDelivery::first_where(
        GitHubDelivery::delivery_id.eq(delivery_key(delivery)) & GitHubDelivery::pending_build.is_not_null(),
    )
    .await
}

/// The part of the id that fits its column.
fn delivery_key(delivery: &str) -> String {
    delivery.chars().take(100).collect()
}
