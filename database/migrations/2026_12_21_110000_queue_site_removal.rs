use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            table.uuid("removal_id").nullable();
            table.boolean("removal_claimed").default(false);
            table.boolean("drop_database").default(false);
            table.text("removal_error").nullable();
            table.index(["removing_at"]);
        })
        .await
}
