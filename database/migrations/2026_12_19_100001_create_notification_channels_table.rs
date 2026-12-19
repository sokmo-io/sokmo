use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("notification_channels", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            table.string("kind").length(20);
            table.string("name").length(60);
            table.string("target");
            table.text("secrets");
            table.jsonb("events");
            table.timestamps();

            table.index("team_id");
        })
        .await
}
