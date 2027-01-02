use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // The agent still knows the installation by its site number after the site is deleted.
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.query(
        "ALTER TABLE site_moves
            DROP CONSTRAINT site_moves_site_id_foreign,
            ADD COLUMN installation jsonb,
            ADD COLUMN removed_at timestamptz",
    )
    .statement()
    .await?;
    Ok(())
}
