use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query(
        "UPDATE jobs SET queue = 'maintenance'
         WHERE reserved_at IS NULL AND queue IN ('high', 'background', 'default')
           AND CASE WHEN payload IS JSON OBJECT THEN payload::json ->> 'job' END
               IN ('servers.provision', 'servers.agent', 'servers.upkeep')",
    )
    .statement()
    .await?;
    Ok(())
}
