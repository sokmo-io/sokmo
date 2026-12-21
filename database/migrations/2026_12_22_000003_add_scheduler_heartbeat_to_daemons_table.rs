use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("daemons", |table| {
            table.timestamp("last_run_at").nullable();
            table.boolean("last_run_failed").nullable();
            table.timestamp("checked_at").nullable();
            table.timestamp("stopped_at").nullable();
            table.integer("silent_checks").default(0);
        })
        .await
}
