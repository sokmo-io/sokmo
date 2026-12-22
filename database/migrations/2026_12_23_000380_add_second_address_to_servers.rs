use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("servers", |table| {
            table.ip_address("second_ip_address").nullable();
            table.boolean("second_ip_answers").nullable();
            table.timestamp("second_ip_checked_at").nullable();
        })
        .await
}
