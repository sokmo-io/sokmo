use laravel::db::Transaction;

/// A column of its own: the release before this one reads and writes `verified_root_keys` during an update.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("servers", |table| {
            table.jsonb("claimed_root_keys").default("[]");
        })
        .await
}
