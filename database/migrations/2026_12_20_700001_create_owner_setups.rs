use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("owner_setups", |table| {
            table.id();
            table.string("token_hash").nullable();
            table.timestamps();
        })
        .await?;
    // The only setup row is consumed permanently when the owner is created.
    tx.query(
        "INSERT INTO owner_setups (created_at, updated_at) SELECT NOW(), NOW() WHERE NOT EXISTS (SELECT 1 FROM users)",
    )
    .statement()
    .await?;
    Ok(())
}
