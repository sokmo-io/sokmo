use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("sites", |table| {
            table.string("setup_status").length(20).default("pending");
            table.text("setup_error").nullable();
        })
        .await
}
