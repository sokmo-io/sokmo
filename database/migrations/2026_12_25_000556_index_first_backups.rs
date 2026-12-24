use laravel::db::Connection;

/// Finds the first copy of a site. No backup from before is marked, but the build reads all of them, so it
/// must not hold the table.
pub async fn migrate(db: &Connection) -> laravel::Result<()> {
    // Resume an interrupted build without rebuilding a completed index.
    let valid = db
        .query("SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass('backups_first_per_site')")
        .scalar::<bool>()
        .await?;
    if valid == Some(false) {
        db.query("DROP INDEX CONCURRENTLY backups_first_per_site")
            .statement()
            .await?;
    }
    if valid != Some(true) {
        db.query("CREATE INDEX CONCURRENTLY backups_first_per_site ON backups (site_id, id) WHERE first")
            .statement()
            .await?;
    }
    Ok(())
}
