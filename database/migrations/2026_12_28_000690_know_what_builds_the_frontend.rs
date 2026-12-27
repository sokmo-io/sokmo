use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            table.jsonb("frontend_found").nullable();
        })
        .await?;
    tx.schema()
        .alter("site_builds", |table| {
            table.jsonb("frontend").nullable();
        })
        .await
}
