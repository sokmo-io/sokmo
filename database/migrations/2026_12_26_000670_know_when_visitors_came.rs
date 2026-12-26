use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("deployments", |table| {
            // The first good check after a deploy that stayed live although visitors did not reach it.
            table.timestamp("reached_at").nullable();
        })
        .await
}
