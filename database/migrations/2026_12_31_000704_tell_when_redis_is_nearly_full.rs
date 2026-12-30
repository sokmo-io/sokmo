use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    // A channel that hears about a full disk must hear about a full Redis.
    tx.query(
        r#"UPDATE notification_channels SET events = events || '["redis_full"]'
           WHERE events @> '["disk_low"]'"#,
    )
    .statement()
    .await?;
    // Last, because it locks the table until the end.
    tx.schema()
        .alter("site_redis", |table| {
            // Whether the team was told that it is nearly full. Nothing until its first reading.
            table.jsonb("memory_alert").nullable();
        })
        .await?;
    Ok(())
}
