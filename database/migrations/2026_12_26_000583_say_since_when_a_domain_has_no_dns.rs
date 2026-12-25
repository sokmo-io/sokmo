use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("status_pages", |table| {
            table.timestamp("domain_unanswered_at").nullable();
        })
        .await
}
