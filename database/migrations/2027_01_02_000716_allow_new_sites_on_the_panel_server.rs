use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("servers", |table| {
            table.boolean("allow_new_sites").default(true);
        })
        .await?;
    tx.query("ALTER TABLE servers ADD CONSTRAINT servers_new_sites CHECK (runs_panel OR allow_new_sites)")
        .statement()
        .await?;
    Ok(())
}
