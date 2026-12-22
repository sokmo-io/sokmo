use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.query(
        "CREATE INDEX notification_deliveries_unqueued_index ON notification_deliveries (id)
         WHERE status = 'retrying' AND attempts = 0",
    )
    .statement()
    .await?;
    // "Disk low" was the only server alert. Its channels get the rest of the family: a channel that
    // hears about a full disk must also hear when it is over.
    tx.query(
        r#"UPDATE notification_channels
           SET events = events || '["cpu_high", "cpu_recovered", "memory_high", "memory_recovered", "disk_recovered"]'
           WHERE events @> '["disk_low"]'"#,
    )
    .statement()
    .await?;
    tx.schema()
        .alter("servers", |table| {
            table.jsonb("metric_alerts").default("{}");
        })
        .await
}
