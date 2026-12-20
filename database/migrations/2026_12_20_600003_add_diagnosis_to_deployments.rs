use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("deployments", |table| {
            table.text("cause").nullable();
            table.jsonb("findings").nullable();
            table.boolean("restored_healthy").nullable();
        })
        .await
}
