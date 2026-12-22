use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("releases", |table| {
            // Empty for builds from a workflow that does not write it.
            table.string("built_with").length(32).nullable();
        })
        .await
}
