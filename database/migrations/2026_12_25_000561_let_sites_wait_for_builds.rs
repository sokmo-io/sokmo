use laravel::db::Transaction;

/// Since when a site wants the builds of its branch. A site of today starts with the update of the panel, so
/// that a build from before does not go live by surprise.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.query("ALTER TABLE sites ADD COLUMN builds_since timestamptz NOT NULL DEFAULT now()")
        .statement()
        .await?;
    Ok(())
}
