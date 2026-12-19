use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("access_tokens", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.string("name");
            table.string("scope").length(10);
            table.char("token_hash").length(64).unique();
            table.timestamp("last_used_at").nullable();
            table.timestamps();

            table.index(["team_id", "created_at"]);
            table.index("user_id");
        })
        .await
}
