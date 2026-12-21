use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            table.timestamp("database_revoking_at").nullable();
            table.timestamp("removing_at").nullable();
        })
        .await?;
    tx.schema()
        .alter("servers", |table| {
            table.timestamp("root_key_started_at").nullable();
        })
        .await
}
