use laravel::db::{self, Connection};

pub async fn migrate(db: &Connection) -> laravel::Result<()> {
    // The units in `services` that a message has named. A row without them is from a panel that does not know the
    // column, and then `told_at` counts for all its services. So no row is written here, and a worker of that
    // panel can go on until the new one runs.
    db.query(
        "DO $$ BEGIN
            SET LOCAL lock_timeout = '5s';
            ALTER TABLE server_changes ADD COLUMN IF NOT EXISTS told_services jsonb;
         END $$",
    )
    .statement()
    .await?;
    // Resume an interrupted build without rebuilding a completed index.
    let valid = db::query!(
        db,
        "SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass('server_changes_lost')"
    )
    .scalar::<bool>()
    .await?;
    if valid == Some(false) {
        db.query("DROP INDEX CONCURRENTLY server_changes_lost")
            .statement()
            .await?;
    }
    if valid != Some(true) {
        // A row that was told can have a new service, so this index has those rows too.
        db.query(
            "CREATE INDEX CONCURRENTLY server_changes_lost ON server_changes (checked_at)
             WHERE services <> '[]'::jsonb",
        )
        .statement()
        .await?;
    }
    db.query("DROP INDEX CONCURRENTLY IF EXISTS server_changes_untold")
        .statement()
        .await?;
    Ok(())
}
