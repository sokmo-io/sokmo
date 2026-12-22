use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("status_page_images", |table| {
            table.id();
            table.foreign_id("status_page_id").constrained().cascade_on_delete();
            table.string("kind").length(20);
            table.binary("bytes");
            table.string("version").length(16);
            table.integer("width");
            table.integer("height");
            table.boolean("clear_on_light");
            table.boolean("clear_on_dark");
            table.timestamps();

            table.unique(["status_page_id", "kind"]);
        })
        .await
}
