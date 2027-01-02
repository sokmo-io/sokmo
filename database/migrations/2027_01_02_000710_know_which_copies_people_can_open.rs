use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    // An agent before 0.24.0 left the copies that are there closed.
    tx.schema()
        .alter("backup_restores", |table| {
            table.boolean("opens_to_people").default(false);
        })
        .await
}
