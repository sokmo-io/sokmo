use laravel::db::Transaction;

/// A deletion that a person asked for always goes on. What Sokmo marked by itself is judged again first. Until now
/// only the text of an answer that did not come told them apart, and Sokmo never marked a backup that a person made.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("backups", |table| {
            table.timestamp("deletion_asked_at").nullable();
            table.timestamp("deletion_sent_at").nullable();
        })
        .await?;
    tx.query(
        "UPDATE backups SET deletion_asked_at = updated_at
         WHERE status = 'expired' AND (trigger <> 'schedule' OR error LIKE 'Storage did not say that the file is gone%')",
    )
    .update()
    .await?;
    Ok(())
}
