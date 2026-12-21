use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema().alter("sites", |table| {
        table.string("database").length(10).default("local");
        table.foreign_id("database_server_id").nullable().references("servers").restrict_on_delete();
        table.index("database_server_id");
        table.string("database_network").length(10).nullable();
    }).await
}
