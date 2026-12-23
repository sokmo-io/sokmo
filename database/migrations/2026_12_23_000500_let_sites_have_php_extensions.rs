use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            table.jsonb("php_extensions").nullable();
        })
        .await?;
    tx.schema()
        .alter("site_php_changes", |table| {
            table.jsonb("from_extensions").nullable();
            table.jsonb("to_extensions").nullable();
        })
        .await?;
    tx.schema()
        .create("server_php_reports", |table| {
            table.id();
            table.foreign_id("server_id").constrained().cascade_on_delete();
            table.jsonb("extensions");
            table.timestamp("answered_at");
            table.timestamps();

            table.unique(["server_id"]);
        })
        .await
}
