use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("servers", |table| {
            table.integer("metrics_failures").default(0);
            table.timestamp("metrics_failed_at").nullable();
            table.text("metrics_error").nullable();
            table.timestamp("next_metrics_at").nullable();
        })
        .await
}
