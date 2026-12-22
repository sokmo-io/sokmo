use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("provision_steps", |table| {
            table.timestamp("started_at").nullable();
        })
        .await
}
