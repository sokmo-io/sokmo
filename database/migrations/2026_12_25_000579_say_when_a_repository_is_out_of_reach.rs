use laravel::db::Transaction;

/// Empty while the GitHub App may read the repository of a site.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            table.timestamp("repository_lost_at").nullable();
        })
        .await
}
