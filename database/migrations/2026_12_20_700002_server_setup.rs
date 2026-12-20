use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("servers", |table| {
            table.boolean("console_access").default(false);
        })
        .await?;
    tx.query("ALTER TABLE servers ALTER COLUMN status SET DEFAULT 'waiting'")
        .statement()
        .await?;
    tx.query("UPDATE servers SET status = 'waiting' WHERE status = 'provisioning' AND provision_step = 0 AND NOT EXISTS (SELECT 1 FROM provision_steps WHERE server_id = servers.id)").statement().await?;
    Ok(())
}
