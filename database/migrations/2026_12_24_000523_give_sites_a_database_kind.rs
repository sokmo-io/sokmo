use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    // Every site so far has PostgreSQL, or no database at all.
    tx.query(
        "ALTER TABLE sites ADD COLUMN database_kind text NOT NULL DEFAULT 'postgresql'
            CONSTRAINT sites_database_kind_known CHECK (database_kind IN ('postgresql', 'mysql', 'mariadb'))",
    )
    .statement()
    .await?;
    Ok(())
}
