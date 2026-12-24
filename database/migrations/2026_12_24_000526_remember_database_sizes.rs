use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    // The last known size, so that a page never waits for a server. Empty until the first answer.
    tx.schema()
        .alter("site_databases", |table| {
            table.big_integer("bytes").nullable();
            table.timestamp("measured_at").nullable();
        })
        .await
}
