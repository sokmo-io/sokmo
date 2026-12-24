use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            // Since when the setup waits for a deploy or other work on the site to end.
            table.timestamp("setup_waiting_at").nullable();
        })
        .await
}
