use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    // Every backup so far is of PostgreSQL, whose version stays in postgres_version.
    tx.query(
        "ALTER TABLE backups
            ADD COLUMN database_kind text NOT NULL DEFAULT 'postgresql'
                CONSTRAINT backups_database_kind_known CHECK (database_kind IN ('postgresql', 'mysql', 'mariadb')),
            ADD COLUMN database_release text,
            ADD COLUMN unsteady_tables jsonb NOT NULL DEFAULT '[]'",
    )
    .statement()
    .await?;
    Ok(())
}
