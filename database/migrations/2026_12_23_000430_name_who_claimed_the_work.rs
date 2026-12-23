use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    for (table, column) in [
        ("deployments", "claim_id"),
        ("panel_updates", "claim_id"),
        ("sites", "removal_claim_id"),
    ] {
        tx.schema()
            .alter(table, |table| {
                table.uuid(column).nullable();
            })
            .await?;
    }
    Ok(())
}
