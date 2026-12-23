use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .create("site_app_readings", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.foreign_id("release_id").constrained().cascade_on_delete();
            table.jsonb("facts");
            table.timestamps();

            table.unique(["site_id"]);
            table.index(["release_id"]);
        })
        .await
}
