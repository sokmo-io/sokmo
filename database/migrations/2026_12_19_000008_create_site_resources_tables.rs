use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("site_databases", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.string("name").length(63);
            table.string("username").length(63);
            table.timestamps();

            table.index("site_id");
        })
        .await?;

    tx.schema()
        .create("daemons", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.string("kind").length(20);
            table.string("unit_name");
            table.string("status").length(20).default("inactive");
            table.timestamps();

            table.unique(["site_id", "kind"]);
        })
        .await?;

    tx.schema()
        .create("health_checks", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.integer("status_code");
            table.integer("response_ms").nullable();
            table.timestamp("checked_at");

            table.index(["site_id", "checked_at"]);
        })
        .await
}
