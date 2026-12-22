use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    // A channel that already hears about a site or a disk on a server must hear when the server is gone.
    tx.query(
        r#"UPDATE notification_channels
           SET events = events || '["server_down", "server_recovered"]'
           WHERE events @> '["site_down"]' OR events @> '["disk_low"]'"#,
    )
    .statement()
    .await?;
    tx.schema()
        .alter("servers", |table| {
            table.timestamp("reached_at").nullable();
            table.timestamp("down_alerted_at").nullable();
            table.boolean("down_with_sites").default(false);
        })
        .await
}
