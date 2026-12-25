use laravel::db;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::json;

use crate::actions::diary_reasons::hide_secrets;
use crate::actions::team_members::role_of;
use crate::http::daily;
use crate::http::resources::{AuditDetail, AuditTarget};
use crate::models::{ABOUT_THE_PERSON, ActorType, AuditLog, Team, User};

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

/// What one search may ask: more than anybody types to find an entry, and each word reads the index again.
const SEARCH_CHARS: usize = 200;
const SEARCH_WORDS: usize = 10;

/// The words of a search as patterns, each once.
fn patterns(search: &str) -> Vec<String> {
    let search: String = search.chars().take(SEARCH_CHARS).collect();
    let mut words: Vec<String> = vec![];
    for word in search.split_whitespace().map(str::to_lowercase) {
        if words.len() < SEARCH_WORDS && !words.contains(&word) {
            words.push(word);
        }
    }
    let escape = |word: &String| word.replace('\\', r"\\").replace('%', r"\%").replace('_', r"\_");
    words.iter().map(|word| format!("%{}%", escape(word))).collect()
}

/// An entry keeps the domain of its site, and people search for the name. Each domain comes with the
/// pattern that its site matches.
async fn domains_of(team_id: u64, patterns: &[String]) -> laravel::Result<Vec<(String, String)>> {
    if patterns.is_empty() {
        return Ok(vec![]);
    }
    let team = i64::try_from(team_id)?;
    let patterns = json!(patterns);
    db::query!(
        "WITH found AS (
             SELECT sites.id, sites.domain, pattern FROM sites
             JOIN jsonb_array_elements_text({patterns}::jsonb) AS pattern ON sites.name ILIKE pattern
             WHERE sites.team_id = {team}
         )
         SELECT pattern, domain FROM found
         UNION
         SELECT pattern, site_domain_changes.from_domain FROM site_domain_changes
         JOIN found ON found.id = site_domain_changes.site_id"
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
    let patterns = patterns(filters.q.as_deref().unwrap_or_default());
    let domains = domains_of(team_id, &patterns).await?;
    let others = || AuditLog::actor_type.ne(ActorType::User) | AuditLog::action.is_not_in(ABOUT_THE_PERSON);
    for pattern in patterns {
        let sites = domains.iter().filter(|(of, _)| *of == pattern);
        let sites: Vec<_> = sites.map(|(_, domain)| domain.clone()).collect();
        // The first is the same expression as the index `audit_logs_words`. The second leaves out the target
        // of rows that do not show it.
        let words = db::raw!("audit_log_words(actor_name, action, target, result, meta) ILIKE {pattern}");
        let shown = db::raw!("audit_log_words(actor_name, action, '', result, meta) ILIKE {pattern}");
        logs = logs.filter((words & (others() | shown)) | AuditLog::target.is_in(sites));
    }

    let page = logs
        .order_by(AuditLog::created_at.desc())
        .order_by(AuditLog::id.desc())
        .cursor_paginate(50)
        .await?
        .with_query_string();
    let next_page = page.next_page_url();
    let mut logs = page.into_items();
    hide_secrets(team.id, &mut logs).await?;
    let links = AuditTarget::resolve(team.id, &logs).await?;
    let entries: Vec<Entry> = logs
        .into_iter()
        .zip(links)
        .map(|(entry, link)| Entry {
            id: entry.id,
            meta: AuditDetail::of(&entry, may_manage),
            target: entry.shown_target().to_owned(),
            link,
            actor_type: entry.actor_type,
            actor_name: entry.actor_name,
            action: entry.action,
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
