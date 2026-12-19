use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("site_monitors", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.integer("consecutive_failures").default(0);
            table.timestamp("failing_since").nullable();
            table.timestamp("down_since").nullable();
            table.timestamps();

            table.unique("site_id");
        })
        .await
}
