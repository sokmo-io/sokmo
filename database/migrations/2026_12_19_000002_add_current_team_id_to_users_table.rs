use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("users", |table| {
            table.foreign_id("current_team_id").references("teams").restrict_on_delete();

            table.index("current_team_id");
        })
        .await
}
