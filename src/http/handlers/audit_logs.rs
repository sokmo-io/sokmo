use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::actions::team_members::role_of;
use crate::http::daily;
use crate::http::resources::{AuditDetail, AuditTarget};
use crate::models::{ActorType, AuditLog, Site, SiteDomainChange, Team, User};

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
        // An entry keeps the domain of its site, and people search for the name.
        let named = Site::query()
            .filter(Site::team_id.eq(team_id) & Site::name.contains(word))
            .select_column(Site::domain);
        let once_named = SiteDomainChange::query()
            .filter(
                SiteDomainChange::site_id.is_in(
                    Site::query()
                        .filter(Site::team_id.eq(team_id) & Site::name.contains(word))
                        .select_column(Site::id),
                ),
            )
            .select_column(SiteDomainChange::from_domain);
        logs = logs.filter(
            AuditLog::actor_name.contains(word)
                | AuditLog::target.is_in(named)
                | AuditLog::target.is_in(once_named)
                | AuditLog::action.contains(word)
                | AuditLog::target.contains(word)
                | AuditLog::result.contains(word)
                | laravel::db::col("meta->call->token_name").contains(word)
                | laravel::db::col("meta->key").contains(word)
                | laravel::db::col("meta->project").contains(word)
                | laravel::db::col("meta->names").contains(word),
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
