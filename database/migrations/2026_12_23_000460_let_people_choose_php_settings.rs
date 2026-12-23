use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            table.jsonb("php_settings").nullable();
        })
        .await?;
    tx.schema()
        .alter("site_php_changes", |table| {
            table.jsonb("from_settings").nullable();
            table.jsonb("to_settings").nullable();
        })
        .await
}
