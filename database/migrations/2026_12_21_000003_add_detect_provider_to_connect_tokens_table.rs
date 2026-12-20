use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("connect_tokens", |table| {
            table.boolean("detect_provider").default(true);
        })
        .await
}
