use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("server_database_reports", |table| {
            // MySQL or MariaDB that is only partly installed, as the agent said last.
            table.jsonb("unfinished").nullable();
        })
        .await
}
