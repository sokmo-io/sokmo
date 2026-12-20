use http::StatusCode;
use laravel::db;
use laravel::model::{create, update};
use laravel::prelude::*;
use serde_json::{Value, json};
use sokmo_github::webhook::{DELIVERY_HEADER, EVENT_HEADER, SIGNATURE_HEADER};
use sokmo_github::{InstallationAction, WebhookEvent, parse_event, verify_signature};

use crate::jobs::DeployWorkflowRun;
use crate::models::{GitHubApp, GitHubDelivery, Site};

type Answer = laravel::Result<(StatusCode, Json<Value>)>;

fn answer(status: StatusCode, body: Value) -> Answer {
    Ok((status, Json(body)))
}

/// GitHub App webhook deliveries.
///
/// Every delivery must carry a valid `X-Hub-Signature-256` for one of the registered apps; each
/// `X-GitHub-Delivery` id is handled once. A successful `workflow_run` on a site's repository and
/// branch queues that site's deploy.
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
    if !first_time(delivery, event).await? {
        return answer(StatusCode::OK, json!({ "status": "duplicate" }));
    }

    let parsed = match parse_event(event, &body) {
        Ok(parsed) => parsed,
        Err(error) => return answer(StatusCode::BAD_REQUEST, json!({ "error": error.to_string() })),
    };

    match parsed {
        WebhookEvent::WorkflowRun(event) => {
            let Some(run) = event.successful_run() else {
                return answer(StatusCode::OK, json!({ "status": "ignored" }));
            };
            let Some(branch) = run.head_branch.as_deref() else {
                return answer(StatusCode::OK, json!({ "status": "ignored" }));
            };
            let Some(installation_id) = event.installation.as_ref().map(|installation| installation.id) else {
                return answer(StatusCode::OK, json!({ "status": "ignored" }));
            };
            // A redelivery of the same run attempt under a new delivery id is still the same build.
            let attempt = format!("workflow_run:{}:{}", run.id, run.run_attempt.unwrap_or(1));
            if !first_time(&attempt, "workflow_run").await? {
                return answer(StatusCode::OK, json!({ "status": "duplicate" }));
            }

            let repository = event.repository.full_name.to_lowercase();
            let sites: Vec<Site> = Site::query()
                .filter(Site::team_id.eq(app.team_id))
                .get()
                .await?
                .into_iter()
                .filter(|site| site.repository.to_lowercase() == repository && site.branch == branch)
                .collect();

            for site in &sites {
                DeployWorkflowRun {
                    site: site.clone(),
                    sha: run.head_sha.to_lowercase(),
                    run_id: run.id,
                    installation_id,
                    message: run.head_commit.as_ref().map(|c| c.message.clone()).unwrap_or_else(|| {
                        format!(
                            "{} #{} on {branch}",
                            run.name.as_deref().unwrap_or("Workflow"),
                            run.run_number
                        )
                    }),
                }
                .dispatch()
                .await?;
            }

            answer(
                StatusCode::ACCEPTED,
                json!({ "status": "queued", "sites": sites.len() }),
            )
        }
        WebhookEvent::Installation(event) => {
            let mut app = app;
            let id = event.installation.id;
            match event.action {
                InstallationAction::Created
                | InstallationAction::Unsuspend
                | InstallationAction::NewPermissionsAccepted => {
                    update!(app {
                        installation_id: Some(id)
                    })
                    .await?;
                }
                InstallationAction::Deleted | InstallationAction::Suspend if app.installation_id == Some(id) => {
                    update!(app {
                        installation_id: None::<u64>
                    })
                    .await?;
                }
                _ => {}
            }
            answer(StatusCode::OK, json!({ "status": "ok" }))
        }
        WebhookEvent::Ping(_) | WebhookEvent::Push(_) | WebhookEvent::Other(_) => {
            answer(StatusCode::OK, json!({ "status": "ignored" }))
        }
    }
}

/// Records `key`; `false` when it was recorded before.
async fn first_time(key: &str, event: &str) -> laravel::Result<bool> {
    match create!(GitHubDelivery {
        delivery_id: key.chars().take(100).collect::<String>(),
        event: event.chars().take(64).collect::<String>(),
    })
    .await
    {
        Ok(_) => Ok(true),
        Err(error) if db::is_unique_violation(&error) => Ok(false),
        Err(error) => Err(error),
    }
}
