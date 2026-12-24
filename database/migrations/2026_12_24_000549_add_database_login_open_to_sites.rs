use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            // The app left the database on another server, and its login there is not closed yet.
            table.boolean("database_login_open").default(false);
        })
        .await
}
