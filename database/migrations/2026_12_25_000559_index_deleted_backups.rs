use laravel::db::Connection;

/// Finds the backups that people deleted without reading the Diary of two weeks.
pub async fn migrate(db: &Connection) -> laravel::Result<()> {
    // Resume an interrupted build without rebuilding a completed index.
    let valid = db
        .query("SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass('audit_logs_deleted_backups')")
        .scalar::<bool>()
        .await?;
    if valid == Some(false) {
        db.query("DROP INDEX CONCURRENTLY audit_logs_deleted_backups")
            .statement()
            .await?;
    }
    if valid != Some(true) {
        db.query(
            "CREATE INDEX CONCURRENTLY audit_logs_deleted_backups ON audit_logs (team_id, created_at)
             WHERE action = 'backup.delete'",
        )
        .statement()
        .await?;
    }
    Ok(())
}
