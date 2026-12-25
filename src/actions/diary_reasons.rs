//! The reasons in the Diary quote what an app printed. They are cleaned when they are written, and once
//! more when they are read: a value can become a secret later.

use std::collections::HashMap;

use laravel::crypt::{DecryptError, decrypt_string};
use laravel::db::{self, Connection, DatabaseError, Json};
use serde_json::{Value, json};

use crate::http::resources::is_about_a_site;
use crate::models::{AuditLog, Deployment, Site};
use crate::support::redact::Redactor;

const UNREADABLE: &str = "Sokmo cannot read the environment of this site any more, so it does not show the reason.";

/// Hides the secrets of the site that each entry is about.
pub async fn hide_secrets(team_id: u64, entries: &mut [AuditLog]) -> laravel::Result<()> {
    // A server or a storage connection can have the name of a site.
    let with_reason: Vec<&mut AuditLog> = entries
        .iter_mut()
        .filter(|entry| reason_of(entry).is_some() && is_about_a_site(entry))
        .collect();
    if with_reason.is_empty() {
        return Ok(());
    }
    // A site can have another domain since then.
    let deployments: Vec<u64> = with_reason.iter().filter_map(|entry| deployment_of(entry)).collect();
    let site_of: HashMap<u64, u64> = Deployment::query()
        .filter(Deployment::team_id.eq(team_id) & Deployment::id.is_in(deployments))
        .get()
        .await?
        .into_iter()
        .map(|deployment| (deployment.id, deployment.site_id))
        .collect();
    let domains: Vec<&str> = with_reason.iter().map(|entry| entry.target.as_str()).collect();
    let about = Site::domain.is_in(domains) | Site::id.is_in(site_of.values().copied().collect::<Vec<_>>());
    let ids = Site::query()
        .filter(Site::team_id.eq(team_id) & about)
        .pluck(Site::id)
        .await?;
    let mut sites: Vec<(u64, String, Option<Redactor>)> = Vec::new();
    for id in ids {
        // One at a time: a site that nobody can read any more keeps only its own reasons back.
        match Site::find(id).await {
            Ok(Some(site)) => sites.push((id, site.domain.clone(), Some(Redactor::for_site(&site)))),
            Ok(None) => {}
            Err(error) if is_unreadable(&error) => {
                let domain = Site::query().filter(Site::id.eq(id)).pluck(Site::domain).await?;
                sites.extend(domain.into_iter().map(|domain| (id, domain, None)));
            }
            Err(error) => return Err(error),
        }
    }
    for entry in with_reason {
        let id = deployment_of(entry).and_then(|deployment| site_of.get(&deployment));
        let site = match id {
            Some(id) => sites.iter().find(|site| site.0 == *id),
            None => sites.iter().find(|site| site.1 == entry.target),
        };
        if let (Some((_, _, redactor)), Some(reason)) = (site, reason_of(entry)) {
            let shown = redactor
                .as_ref()
                .map_or_else(|| UNREADABLE.to_owned(), |redactor| redactor.redact(reason));
            if let Some(meta) = &mut entry.meta {
                meta["reason"] = shown.into();
            }
        }
    }
    Ok(())
}

/// How many entries of the Diary one step of [`clean_stored`] reads. With the longest reasons too, that is little.
const STEP: i64 = 1000;

/// So many sites stay known between two steps. Entries of one time are mostly about the same ones.
const KNOWN_SITES: usize = 1000;

/// Cleans the reasons of deploys that are stored already. It goes through the Diary once, by ID, however many
/// sites there are. The deployment says which site it was. Other entries only have a name, which can belong to
/// another site now, so they stay as they are and [`hide_secrets`] cleans them for each reader. For a migration,
/// so it names its columns itself.
pub async fn clean_stored(db: &Connection) -> laravel::Result<()> {
    let mut sites: HashMap<i64, Option<Redactor>> = HashMap::new();
    let mut after = 0_i64;
    loop {
        let last = db::query!(
            db,
            "SELECT max(id) FROM (SELECT id FROM audit_logs WHERE id > {after} ORDER BY id LIMIT {STEP}) AS step"
        )
        .scalar::<Option<i64>>()
        .await?
        .flatten();
        let Some(last) = last else {
            return Ok(());
        };
        let entries: Vec<(i64, i64, String)> = db::query!(
            db,
            "SELECT entry.id, deployments.site_id, entry.reason
             FROM (
                SELECT id, team_id, meta->>'reason' AS reason,
                    CASE WHEN meta->>'deployment_id' ~ '^[0-9]+$' AND length(meta->>'deployment_id') < 19
                        THEN (meta->>'deployment_id')::bigint END AS deployment_id
                FROM audit_logs
                WHERE id > {after} AND id <= {last} AND jsonb_typeof(meta->'reason') = 'string'
             ) AS entry
             JOIN deployments ON deployments.id = entry.deployment_id AND deployments.team_id = entry.team_id"
        )
        .select_as()
        .await?;
        let mut cleaned = Vec::new();
        for (id, site_id, reason) in entries {
            if !sites.contains_key(&site_id) {
                if sites.len() >= KNOWN_SITES {
                    sites.clear();
                }
                sites.insert(site_id, stored_redactor(db, site_id).await?);
            }
            let shown = sites[&site_id].as_ref().map(|redactor| redactor.redact(&reason));
            if let Some(shown) = shown.filter(|shown| *shown != reason) {
                cleaned.push(json!({ "id": id, "reason": shown }));
            }
        }
        if !cleaned.is_empty() {
            let cleaned = Value::from(cleaned);
            db::query!(
                db,
                "UPDATE audit_logs SET meta = jsonb_set(meta, ARRAY['reason'], to_jsonb(cleaned.reason))
                 FROM jsonb_to_recordset({cleaned}::jsonb) AS cleaned(id bigint, reason text)
                 WHERE audit_logs.id = cleaned.id"
            )
            .statement()
            .await?;
        }
        after = last;
    }
}

/// What hides the values of a site, or `None` when it has none that somebody can read.
async fn stored_redactor(db: &Connection, site: i64) -> laravel::Result<Option<Redactor>> {
    let found = db::query!(
        db,
        "SELECT environment, environment_config_keys FROM sites WHERE id = {site} AND environment IS NOT NULL"
    )
    .select_one_as::<(String, Json<Vec<String>>)>()
    .await?;
    let Some((environment, config)) = found else {
        return Ok(None);
    };
    match decrypt_string(&environment) {
        Ok(environment) => Ok(Some(Redactor::for_environment_with_config(&environment, &config.0))),
        // An update does not stop for a value that nobody can read any more.
        Err(error) if error.is::<DecryptError>() => {
            tracing::warn!(site, %error, "could not clean the reasons in the Diary");
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// Whether a stored value cannot be read, such as one that was encrypted with a key that is gone.
fn is_unreadable(error: &laravel::Error) -> bool {
    matches!(
        error.downcast_ref::<DatabaseError>(),
        Some(DatabaseError::ColumnDecode { .. })
    )
}

fn reason_of(entry: &AuditLog) -> Option<&str> {
    entry.meta.as_ref()?.get("reason")?.as_str()
}

fn deployment_of(entry: &AuditLog) -> Option<u64> {
    entry.meta.as_ref()?.get("deployment_id").and_then(Value::as_u64)
}
