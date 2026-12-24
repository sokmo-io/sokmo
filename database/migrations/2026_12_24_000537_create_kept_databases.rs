use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // Databases that stayed on a server after their site was removed or moved to another one.
    tx.schema()
        .create("kept_databases", |table| {
            table.id();
            table.foreign_id("server_id").constrained().cascade_on_delete();
            table.string("name").length(63);
            table.string("kind").length(16);
            table.string("domain");
            table.timestamps();

            table.unique(["server_id", "name", "kind"]);
        })
        .await
}
