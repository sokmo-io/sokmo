use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("servers", |table| {
            table.text("host_key").nullable();
            table.string("host_key_fingerprint").length(100).nullable();
            table.timestamp("host_key_trusted_at").nullable();
        })
        .await
}
