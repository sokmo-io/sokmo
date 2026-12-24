use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("provision_steps", |table| {
            // The server restarts as a part of this step. A retry then waits for it and does not ask again.
            table.boolean("restarts").default(false);
        })
        .await
}
