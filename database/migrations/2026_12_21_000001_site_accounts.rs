use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("sites", |table| {
            table.string("user_name").nullable();
            table.string("database_role").nullable();
            table.uuid("shared_with").nullable();
            table.unique(["server_id", "database_role"]);
        })
        .await
}
