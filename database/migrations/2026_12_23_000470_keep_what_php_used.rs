use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .create("site_php_usages", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.jsonb("report");
            table.timestamp("answered_at");
            table.timestamps();

            table.unique(["site_id"]);
        })
        .await
}
