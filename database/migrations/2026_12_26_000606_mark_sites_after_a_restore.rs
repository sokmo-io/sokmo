use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("sites", |table| {
            // When the panel last went back to an older copy of itself.
            table.timestamp("restored_at").nullable();
            // From then on, only a person starts this setup or sends this protection.
            table.boolean("setup_held").default(false);
            table.boolean("protection_held").default(false);
        })
        .await?;
    Ok(())
}
