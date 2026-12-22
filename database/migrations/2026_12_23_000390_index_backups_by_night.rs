use laravel::db::{self, Connection};

/// Finds the backups of the last nights without reading the older ones.
pub async fn migrate(db: &Connection) -> laravel::Result<()> {
    // Resume an interrupted build.
    let valid = db::query!(
        db,
        "SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass('backups_team_id_created_at_id_index')"
    )
    .scalar::<bool>()
    .await?;
    if valid == Some(false) {
        db.query("DROP INDEX CONCURRENTLY backups_team_id_created_at_id_index")
            .statement()
            .await?;
    }
    if valid != Some(true) {
        db.query("CREATE INDEX CONCURRENTLY backups_team_id_created_at_id_index ON backups (team_id, created_at, id)")
            .statement()
            .await?;
    }
    Ok(())
}
