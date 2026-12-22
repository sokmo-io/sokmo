use laravel::db::{self, Connection};

/// The new index, and what to run for it.
macro_rules! index {
    ($name:literal, $definition:literal) => {
        (
            $name,
            concat!("DROP INDEX CONCURRENTLY ", $name),
            concat!("CREATE INDEX CONCURRENTLY ", $name, " ON ", $definition),
        )
    };
}

/// Lets each page find its rows in a long history without reading the rest.
pub async fn migrate(db: &Connection) -> laravel::Result<()> {
    // Everything a search in the Diary looks at. An index needs it as one immutable expression.
    db::query!(
        db,
        "CREATE OR REPLACE FUNCTION audit_log_words(actor_name text, action text, target text, result text, meta jsonb)
         RETURNS text LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
            SELECT coalesce(actor_name, '') || E'\\n' || coalesce(action, '') || E'\\n' || coalesce(target, '')
                || E'\\n' || coalesce(result, '') || E'\\n' || coalesce(meta -> 'call' ->> 'token_name', '')
                || E'\\n' || coalesce(meta ->> 'key', '') || E'\\n' || coalesce(meta ->> 'project', '')
                || E'\\n' || coalesce(meta ->> 'names', '')
         $$"
    )
    .statement()
    .await?;

    for (name, drop, create) in [
        // Not a partial one: once PostgreSQL plans the question for any status, it cannot use that.
        index!(
            "deployments_team_id_status_created_at_id_index",
            "deployments (team_id, status, created_at, id)"
        ),
        index!("releases_site_id_github_run_id_index", "releases (site_id, github_run_id)"),
        index!(
            "backups_held",
            "backups (storage_connection_id) INCLUDE (status, bytes) WHERE status NOT IN ('failed', 'stopped')"
        ),
        index!(
            "github_deliveries_pending_build",
            "github_deliveries (id) WHERE pending_build IS NOT NULL"
        ),
        index!("backups_failed_per_site", "backups (site_id, id) WHERE status = 'failed'"),
        index!("audit_logs_team_id_target_index", "audit_logs (team_id, target)"),
    ] {
        build(db, name, drop, create).await?;
    }

    // Part of PostgreSQL, but a database that somebody else runs may not allow it. The search then
    // still works, only slower.
    if let Err(error) = db::query!(db, "CREATE EXTENSION IF NOT EXISTS pg_trgm").statement().await {
        tracing::warn!(%error, "pg_trgm is not available, so a search in a long Diary takes longer");
        return Ok(());
    }
    let (name, drop, create) = index!(
        "audit_logs_words",
        "audit_logs USING gin (audit_log_words(actor_name, action, target, result, meta) gin_trgm_ops)"
    );
    build(db, name, drop, create).await
}

/// Resumes an interrupted build without rebuilding completed indexes.
async fn build(db: &Connection, name: &str, drop: &'static str, create: &'static str) -> laravel::Result<()> {
    let valid = db::query!(
        db,
        "SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass({name})"
    )
    .scalar::<bool>()
    .await?;
    if valid == Some(false) {
        db.query(drop).statement().await?;
    }
    if valid != Some(true) {
        db.query(create).statement().await?;
    }
    Ok(())
}
