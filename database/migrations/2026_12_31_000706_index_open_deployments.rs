use laravel::db::{self, Connection};

/// Finds the deploys of a site that are not over, also one with a status that only a newer panel knows. Every page
/// asks for them. The condition is the one of `Deployment::active`.
pub async fn migrate(db: &Connection) -> laravel::Result<()> {
    // Resume an interrupted build.
    let valid = db::query!(
        db,
        "SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass('deployments_open_index')"
    )
    .scalar::<bool>()
    .await?;
    if valid == Some(false) {
        db.query("DROP INDEX CONCURRENTLY deployments_open_index")
            .statement()
            .await?;
    }
    if valid != Some(true) {
        db.query(
            "CREATE INDEX CONCURRENTLY deployments_open_index ON deployments (site_id)
             WHERE status NOT IN ('succeeded', 'failed', 'rolled_back')
                AND (finished_at IS NULL OR status IN ('queued', 'running'))",
        )
        .statement()
        .await?;
    }
    Ok(())
}
