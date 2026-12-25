use laravel::db::Connection;

/// Finds the sites whose push waits. Apart from the migration that made the column: this reads every site, and the
/// panel works meanwhile.
pub async fn migrate(db: &Connection) -> laravel::Result<()> {
    // Resume an interrupted build without rebuilding a completed index.
    let valid = db
        .query("SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass('sites_next_push')")
        .scalar::<bool>()
        .await?;
    if valid == Some(false) {
        db.query("DROP INDEX CONCURRENTLY sites_next_push").statement().await?;
    }
    if valid != Some(true) {
        db.query("CREATE INDEX CONCURRENTLY sites_next_push ON sites (id) WHERE next_push IS NOT NULL")
            .statement()
            .await?;
    }
    Ok(())
}
