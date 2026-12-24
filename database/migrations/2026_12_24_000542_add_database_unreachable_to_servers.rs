use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("servers", |table| {
            // The addresses that sites use and where a database program does not listen.
            table.jsonb("database_unreachable").default("[]");
        })
        .await
}
