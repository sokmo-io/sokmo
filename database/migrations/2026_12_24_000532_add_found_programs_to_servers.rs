use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("servers", |table| {
            // What ran there before Sokmo, and what a person has agreed to.
            table.jsonb("found").nullable();
        })
        .await
}
