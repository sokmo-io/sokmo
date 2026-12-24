use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("backup_restores", |table| {
            // The site used the restored database from then until then. Its own one has none of the migrations
            // that ran in between.
            table.timestamp("away_from").nullable();
            table.timestamp("away_until").nullable();
        })
        .await
}
