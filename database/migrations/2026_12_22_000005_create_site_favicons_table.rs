use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("site_favicons", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.string("content_type").nullable();
            table.binary("bytes").nullable();
            table.string("version").length(16).nullable();
            table.timestamp("checked_at");
            table.timestamps();

            table.unique(["site_id"]);
        })
        .await
}
