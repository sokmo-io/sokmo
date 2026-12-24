use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("backups", |table| {
            // The first one since the schedule was turned on, or a try for it.
            table.boolean("first").default(false);
        })
        .await?;
    Ok(())
}
