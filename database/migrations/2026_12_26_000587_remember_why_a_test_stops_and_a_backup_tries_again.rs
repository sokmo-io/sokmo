use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("backup_restores", |table| {
            table.string("stopping").length(20).nullable();
            table.timestamp("made_way_at").nullable();
        })
        .await?;
    tx.schema()
        .alter("backups", |table| {
            table.jsonb("first_try").nullable();
        })
        .await
}
