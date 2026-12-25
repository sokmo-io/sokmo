use laravel::db::Transaction;

/// Apart from the migration that made the check: this reads every release, and the panel works meanwhile.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.query("ALTER TABLE releases VALIDATE CONSTRAINT releases_build_matches_artifact")
        .statement()
        .await?;
    Ok(())
}
