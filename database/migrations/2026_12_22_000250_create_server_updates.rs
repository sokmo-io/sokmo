use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("server_updates", |table| {
            table.id();
            table.foreign_id("server_id").unique().constrained().cascade_on_delete();
            // As the agent wrote it, so a newer panel can read words that this one does not know.
            table.jsonb("report");
            table.timestamp("answered_at");
            table.timestamps();
        })
        .await
}
