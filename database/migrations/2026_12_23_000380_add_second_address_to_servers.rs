use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("servers", |table| {
            table.string("second_ip_address").length(45).nullable();
            table.boolean("second_ip_answers").nullable();
            table.timestamp("second_ip_checked_at").nullable();
        })
        .await
}
