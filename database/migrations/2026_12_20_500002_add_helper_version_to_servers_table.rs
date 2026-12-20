use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("servers", |table| {
            // The sokmo-helper version the server last reported, such as 0.3.0.
            table.string("helper_version").length(32).nullable();
            // When the panel last tried to update it, so a failing update is retried hourly, not
            // every five minutes.
            table.timestamp("helper_update_tried_at").nullable();
            // Why the last update failed; empty once the helper is current.
            table.text("helper_error").nullable();
        })
        .await
}
