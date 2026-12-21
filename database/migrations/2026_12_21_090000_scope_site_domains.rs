use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("sites", |table| {
            table.drop_unique(["domain"]);
            table.drop_index(["team_id", "domain"]);
            table.unique(["team_id", "domain"]);
            table.unique(["server_id", "domain"]);
        })
        .await
}
