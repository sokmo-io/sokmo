use laravel::db::Connection;

/// A newer panel can finish a restore with a status this panel has never seen.
pub async fn migrate(db: &Connection) -> laravel::Result<()> {
    let valid = db
        .query("SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass('backup_restores_one_open_copy')")
        .scalar::<bool>()
        .await?;
    if valid == Some(false) {
        db.query("DROP INDEX CONCURRENTLY backup_restores_one_open_copy")
            .statement()
            .await?;
    }
    if valid != Some(true) {
        db.query(
            "CREATE UNIQUE INDEX CONCURRENTLY backup_restores_one_open_copy ON backup_restores (site_id)
             WHERE purpose = 'keep' AND finished_at IS NULL",
        )
        .statement()
        .await?;
    }
    db.query("DROP INDEX CONCURRENTLY IF EXISTS backup_restores_one_per_site")
        .statement()
        .await?;
    Ok(())
}
