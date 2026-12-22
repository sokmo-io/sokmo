use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("team_user", |table| {
            table.timestamp("first_run_hidden_at").nullable();
        })
        .await
}
