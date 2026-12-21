use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("servers", |table| {
            table.string("role").length(20).default("app_database");
            table.ip_address("private_ip_address").nullable();
        })
        .await
}
