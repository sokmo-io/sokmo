use laravel::db::Transaction;

/// The defaults keep every existing channel as it was: all its events, at once, and nothing else.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("notification_channels", |table| {
            table.string("min_severity").length(20).default("all");
            table.string("time_zone").length(64).default("UTC");
            table.time("quiet_from").nullable();
            table.time("quiet_until").nullable();
            table.boolean("quiet_holds_down").default(false);
            table.time("digest_at").nullable();
            table.timestamp("next_digest_at").nullable();
            table.timestamp("last_digest_at").nullable();
            table.small_integer("escalate_after").nullable();
        })
        .await?;
    tx.query("CREATE INDEX notification_deliveries_held ON notification_deliveries (channel_id) WHERE status = 'held'")
        .statement()
        .await?;
    Ok(())
}
