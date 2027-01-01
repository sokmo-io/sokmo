use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("servers", |table| {
            table.boolean("runs_panel").default(false);
        })
        .await?;
    tx.query("CREATE UNIQUE INDEX servers_one_panel ON servers (runs_panel) WHERE runs_panel")
        .statement()
        .await?;
    Ok(())
}
