use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // Servers set up before this change run PostgreSQL 17; new ones default to 18.
    tx.query("ALTER TABLE servers ADD COLUMN postgres_version smallint NOT NULL DEFAULT 17")
        .statement()
        .await?;
    tx.query("ALTER TABLE servers ALTER COLUMN postgres_version SET DEFAULT 18")
        .statement()
        .await?;

    Ok(())
}
