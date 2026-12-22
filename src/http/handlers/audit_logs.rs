use laravel::db;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::actions::team_members::role_of;
use crate::http::daily;
use crate::http::resources::{AuditDetail, AuditTarget};
use crate::models::{ActorType, AuditLog, Team, User};

#[laravel::query]
pub struct Filters {
    actor: Option<ActorType>,
    result: Option<String>,
    q: Option<String>,
}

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

/// An entry keeps the domain of its site, and people search for the name.
async fn domains_of(team_id: u64, name: &str) -> laravel::Result<Vec<String>> {
    let team = i64::try_from(team_id)?;
    db::query!(
        "SELECT domain FROM sites WHERE team_id = {team} AND name ILIKE {name}
         UNION
         SELECT site_domain_changes.from_domain FROM site_domain_changes
         JOIN sites ON sites.id = site_domain_changes.site_id
         WHERE sites.team_id = {team} AND sites.name ILIKE {name}"
    )
    .select_as()
    .await
}

pub async fn index(
    Authenticated(user): Authenticated<User>,
    Query(filters): Query<Filters>,
    request: Request,
) -> laravel::Result<Page> {
    let team = Team::current(&user).await?;
    let team_id = team.id;
    let may_manage = role_of(&user, team_id).await?.can_manage();
    let now = daily::local_now(&request);
    let mut logs = AuditLog::query().filter(AuditLog::team_id.eq(team_id));
    if let Some(actor) = filters.actor {
        logs = logs.filter(AuditLog::actor_type.eq(actor));
    }
    logs = match filters.result.as_deref() {
        Some("failed") => logs.filter(AuditLog::result.is_in(["failed", "error"])),
        Some("denied") => logs.filter(AuditLog::result.is_in(["denied", "rejected", "forbidden", "unauthorized"])),
        _ => logs,
    };
    for word in filters.q.as_deref().unwrap_or_default().split_whitespace() {
        let pattern = format!(
            "%{}%",
            word.replace('\\', r"\\").replace('%', r"\%").replace('_', r"\_")
        );
        // The same expression as the index `audit_logs_words`.
        logs = logs.filter(
            db::raw!("audit_log_words(actor_name, action, target, result, meta) ILIKE {pattern}")
                | AuditLog::target.is_in(domains_of(team_id, &pattern).await?),
        );
    }

    let page = logs
        .order_by(AuditLog::created_at.desc())
        .order_by(AuditLog::id.desc())
        .cursor_paginate(50)
        .await?
        .with_query_string();
    let next_page = page.next_page_url();
    let logs = page.into_items();
    let links = AuditTarget::resolve(team.id, &logs).await?;
    let entries: Vec<Entry> = logs
        .into_iter()
        .zip(links)
        .map(|(entry, link)| Entry {
            id: entry.id,
            meta: AuditDetail::of(&entry, may_manage),
            link,
            actor_type: entry.actor_type,
            actor_name: entry.actor_name,
            action: entry.action,
            target: entry.target,
            result: entry.result,
            created_at: entry.created_at,
        })
        .collect();

    head::merge(Head::new().title("Diary"));

    Ok(inertia::render(
        "Audit/Index",
        props! {
            entries => inertia::merge(entries),
            next_page,
            activity => inertia::lazy(async move || daily::audit_activity(team_id, &now).await),
        },
    ))
}
