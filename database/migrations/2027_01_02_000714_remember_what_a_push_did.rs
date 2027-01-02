use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("site_pushes", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            // GitHub can send a message twice. The second one finds its row by it.
            table.string("delivery_id").length(100);
            table.string("ref_name");
            table.string("sha").length(64).nullable();
            table.string("decision").length(20);
            table.timestamp("received_at");
            table.timestamps();

            table.unique(["site_id", "delivery_id"]);
            table.index(["site_id", "received_at"]);
        })
        .await
}
