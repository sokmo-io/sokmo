use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema().create("connect_tokens", |table| {
        table.id();
        table.foreign_id("team_id").constrained().cascade_on_delete();
        table.foreign_id("user_id").constrained().cascade_on_delete();
        table.foreign_id("server_id").constrained().cascade_on_delete();
        table.string("token_hash").length(64);
        table.boolean("use_hostname");
        table.timestamp("expires_at");
        table.timestamp("used_at").nullable();
        table.jsonb("report").nullable();
        table.timestamps();
        table.unique("server_id");
        table.unique("token_hash");
    }).await
}
