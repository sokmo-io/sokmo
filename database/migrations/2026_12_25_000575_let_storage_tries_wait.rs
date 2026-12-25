use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("backups", |table| {
            // The next time to ask storage to finish a backup, saved before each try.
            table.timestamp("store_after").nullable();
        })
        .await
}
