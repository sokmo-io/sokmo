use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::http::resources::{AuditDetail, AuditTarget};
use crate::models::{ActorType, AuditLog, Team, User};

const ENTRIES_SHOWN: u64 = 200;

#[derive(Serialize)]
struct Entry {
    id: u64,
    actor_type: ActorType,
    actor_name: String,
    action: String,
    target: String,
    result: String,
    created_at: Timestamp,
    #[serde(flatten)]
    link: AuditTarget,
    #[serde(skip_serializing_if = "Option::is_none")]
    meta: Option<AuditDetail>,
}

pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let team = Team::current(&user).await?;

    let logs = AuditLog::query()
        .filter(AuditLog::team_id.eq(team.id))
        .order_by(AuditLog::created_at.desc())
        .order_by(AuditLog::id.desc())
        .limit(ENTRIES_SHOWN)
        .get()
        .await?;
    let links = AuditTarget::resolve(team.id, &logs).await?;
    let entries: Vec<Entry> = logs
        .into_iter()
        .zip(links)
        .map(|(entry, link)| Entry {
            id: entry.id,
            meta: AuditDetail::of(&entry),
            link,
            actor_type: entry.actor_type,
            actor_name: entry.actor_name,
            action: entry.action,
            target: entry.target,
            result: entry.result,
            created_at: entry.created_at,
        })
        .collect();

    head::merge(Head::new().title("Audit log"));

    Ok(inertia::render("Audit/Index", props! { entries }))
}
