use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("deployment_steps", |table| {
            table.timestamp("started_at").nullable();
            table.timestamp("finished_at").nullable();

            // The deploy page's typical step times read a site's recent steps by key.
            table.index(["key", "status"]);
        })
        .await
}
