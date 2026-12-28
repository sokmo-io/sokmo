use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("site_builds", |table| {
            table.boolean("without_kept").default(false);
            table.jsonb("packages").nullable();
        })
        .await
}
