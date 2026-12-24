use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            // The app was started with a new DATABASE_URL, and nobody saw yet whether it works.
            table.boolean("database_switch_open").default(false);
        })
        .await
}
