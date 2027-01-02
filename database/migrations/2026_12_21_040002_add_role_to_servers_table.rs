use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("servers", |table| {
            table.string("role").length(20).default("app_database");
            table.string("private_ip_address").length(45).nullable();
        })
        .await
}
