use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("audit_logs", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            table.string("actor_type").length(10);
            table.string("actor_name");
            table.string("action").length(40);
            table.string("target");
            table.string("result").length(20);
            table.jsonb("meta").nullable();
            table.timestamps();

            table.index(["team_id", "created_at"]);
        })
        .await
}
