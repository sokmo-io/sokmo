use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.query(
        r#"UPDATE notification_channels SET events = events || '["certificate_ends_soon"]'
           WHERE events @> '["site_down"]'"#,
    )
    .statement()
    .await?;
    tx.schema()
        .create("certificate_alerts", |table| {
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.string("name");
            // Each new certificate starts later than the one before. Its end can be earlier.
            table.big_integer("begins");
            table.unique(["site_id", "name"]);
        })
        .await
}
