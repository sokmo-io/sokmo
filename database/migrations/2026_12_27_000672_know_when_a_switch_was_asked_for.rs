use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("backup_restores", |table| {
            // `updated_at` moves when a worker takes the switch, and the deadline must not.
            table.timestamp("switch_asked_at").nullable();
        })
        .await?;
    // One that waits or runs now.
    tx.query(
        "UPDATE backup_restores SET switch_asked_at = updated_at
         WHERE status IN ('switching', 'returning') AND finished_at IS NULL",
    )
    .update()
        .await?;
    Ok(())
}
