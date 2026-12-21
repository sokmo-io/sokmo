use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("audit_logs", |table| {
            table.drop_index(["team_id", "created_at"]);
            table.index(["team_id", "created_at", "id"]);
            table.index(["team_id", "actor_type", "created_at", "id"]);
            table.index(["team_id", "result", "created_at", "id"]);
        })
        .await
}
