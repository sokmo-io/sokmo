use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::json;

use crate::actions::{deployments::SiteBusy, site_data};
use crate::models::{AuditLog, Site, SitePolicy, User};
use crate::services::site_data::{JobId, QueueAction};

#[laravel::input]
#[validate(authorize(SitePolicy::deploy, route))]
pub struct QueueRequest {
    #[validate(required, regex(r"\A(retry|retry_all|forget|flush)\z"))]
    action: String,
    #[validate(max_length(36))]
    job_id: Option<String>,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    mut site: Site,
    Valid(input): Valid<QueueRequest>,
) -> laravel::Result<Redirect> {
    let action = match (input.action.as_str(), input.job_id.as_deref()) {
        ("retry_all", None) => QueueAction::RetryAll,
        ("flush", None) => QueueAction::Flush,
        ("retry", Some(id)) if let Some(id) = JobId::parse(id) => QueueAction::Retry(id),
        ("forget", Some(id)) if let Some(id) = JobId::parse(id) => QueueAction::Forget(id),
        _ => invalid!(job_id => "Choose a failed job with a valid ID."),
    };
    site.load(Site::server).await?;
    let result = site_data::run(&site, &action).await;
    AuditLog::user(
        &user,
        action.key(),
        &site.domain,
        if result.is_ok() { "succeeded" } else { "failed" },
        Some(json!({"job_id": action.id().unwrap_or("all")})),
    )
    .await?;
    if let Err(error) = result {
        if error.is::<site_data::FailuresElsewhere>() || error.is::<SiteBusy>() {
            let words = error.to_string();
            invalid!(queue => words);
        }
        if error.status().as_u16() == 429 {
            invalid!(queue => "Too many queue actions. Try again in a minute.");
        }
        invalid!(queue => "The queue command failed. Check the current release and queue configuration.");
    }
    inertia::flash(
        "success",
        match action {
            QueueAction::Retry(_) => "Job retried.",
            QueueAction::RetryAll => "Failed jobs retried.",
            QueueAction::Forget(_) => "Failed job deleted.",
            QueueAction::Flush => "All failed jobs deleted.",
        },
    )?;
    Ok(Redirect::back())
}
