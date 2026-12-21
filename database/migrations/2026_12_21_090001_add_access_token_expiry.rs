use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("access_tokens", |table| {
            table.timestamp("expires_at").nullable();
        })
        .await
}
