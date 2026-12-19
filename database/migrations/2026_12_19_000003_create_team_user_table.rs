use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("team_user", |table| {
            table.foreign_id("team_id").constrained().cascade_on_delete();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.string("role").length(20);
            table.timestamps();

            table.unique(["team_id", "user_id"]);
            table.index("user_id");
        })
        .await
}
