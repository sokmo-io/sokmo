//! The Diary: what an entry is about, where it leads and how it reads.

mod detail;
mod target;
mod words;

use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::Value;

pub use detail::AuditDetail;
pub use target::AuditTarget;
pub(crate) use target::is_about_a_site;

use self::words::describe;
use crate::actions::diary_reasons::hide_secrets;
use crate::models::{ActorType, AuditLog};

fn found_database(action: &str, meta: &Value) -> bool {
    action == "server.database_install" && (meta["found_version"].is_string() || meta["requested_version"].is_string())
}

/// A diary line for the overview: the audit entry, told as a sentence...
#[derive(Serialize)]
pub struct DiaryEntry {
    pub id: u64,
    pub actor_type: ActorType,
    pub actor_name: String,
    pub text: String,
    pub time: Timestamp,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
    #[serde(flatten)]
    pub target: AuditTarget,
}

impl DiaryEntry {
    /// The entries as diary lines, each with a link to what it is about.
    /// Only people who `may_manage` the team read the address of a visitor.
    pub async fn for_team(
        team_id: u64,
        mut entries: Vec<AuditLog>,
        may_manage: bool,
    ) -> laravel::Result<Vec<DiaryEntry>> {
        hide_secrets(team_id, &mut entries).await?;
        let targets = AuditTarget::resolve(team_id, &entries).await?;

        Ok(entries
            .into_iter()
            .zip(targets)
            .map(|(entry, target)| Self {
                id: entry.id,
                text: describe(&entry, may_manage),
                actor_type: entry.actor_type,
                actor_name: entry.actor_name,
                time: entry.created_at,
                // The sentence about an app says all there is to read. The rest of its data are ids.
                meta: entry
                    .meta
                    .filter(|meta| !entry.action.starts_with("oauth.") && !found_database(&entry.action, meta))
                    .map(for_a_page),
                target,
            })
            .collect())
    }
}

/// Every member sees the overview, but only owners and admins see whom an invitation is for, and the
/// addresses of visitors. The number of a server means nothing outside the panel.
fn for_a_page(mut meta: Value) -> Value {
    if let Some(meta) = meta.as_object_mut() {
        meta.remove("email");
        meta.remove("values");
        meta.remove("server_id");
        meta.remove("server_ids");
    }
    meta
}
