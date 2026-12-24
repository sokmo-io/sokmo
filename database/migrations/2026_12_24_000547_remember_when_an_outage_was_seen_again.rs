use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("outages", |table| {
            // The first failed check after a time without checks.
            table.timestamp("seen_again_at").nullable();
        })
        .await
}
