use laravel::db::{self, Connection};

/// Finds the backups that have not ended, also one with a name that only a newer panel knows. The loop asks every
/// minute, and there are few of them.
pub async fn migrate(db: &Connection) -> laravel::Result<()> {
    // Resume an interrupted build.
    let valid = db::query!(
        db,
        "SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass('backups_without_an_end')"
    )
    .scalar::<bool>()
    .await?;
    if valid == Some(false) {
        db.query("DROP INDEX CONCURRENTLY backups_without_an_end")
            .statement()
            .await?;
    }
    if valid != Some(true) {
        db.query(
            "CREATE INDEX CONCURRENTLY backups_without_an_end ON backups (server_id, site_id) WHERE finished_at IS NULL",
        )
        .statement()
        .await?;
    }
    Ok(())
}
