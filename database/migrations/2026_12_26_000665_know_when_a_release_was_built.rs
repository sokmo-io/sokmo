use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("releases", |table| {
            // When its run on GitHub began. Empty when GitHub did not say it, and for what a server builds.
            table.timestamp("built_at").nullable();
        })
        .await
}
