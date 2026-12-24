use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            // Encrypted, like `environment`: the lines that the server may still have until a change is in use.
            table.text("environment_before").nullable();
        })
        .await
}
