use laravel::db::Transaction;

/// The themes that a person made or imported. A row for each, so that two devices that add one at the same moment
/// cannot lose the other's. The one that somebody has from before comes from their browser with its next page.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .create("user_themes", |table| {
            table.id();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            // Made by the browser, so that a change that is sent twice is still one.
            table.string("key").length(36);
            table.jsonb("theme");

            table.unique(["user_id", "key"]);
        })
        .await
}
