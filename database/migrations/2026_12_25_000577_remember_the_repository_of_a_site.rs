use laravel::db::Transaction;

/// Empty for the sites of today. The next look for builds, at most ten minutes later, fills it in.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            table.big_integer("repository_id").nullable();
        })
        .await
}
