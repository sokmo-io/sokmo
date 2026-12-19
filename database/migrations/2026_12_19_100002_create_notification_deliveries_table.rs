use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("notification_deliveries", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            table
                .foreign_id("channel_id")
                .references("notification_channels")
                .cascade_on_delete();
            table.string("event").length(30);
            table.string("title");
            table.jsonb("message");
            table.string("status").length(20).default("pending");
            table.small_integer("attempts").default(0);
            table.integer("response_code").nullable();
            table.text("error").nullable();
            table.timestamp("sent_at").nullable();
            table.timestamps();

            table.index(["team_id", "id"]);
            table.index(["channel_id", "id"]);
        })
        .await
}
