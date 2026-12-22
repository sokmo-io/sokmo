use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("storage_connections", |table| {
            table.id();
            table.foreign_id("team_id").constrained().cascade_on_delete();
            table.string("name").length(60);
            table.string("endpoint");
            table.string("region").length(64);
            table.string("bucket").length(63);
            table.string("prefix").length(200).nullable();
            // The access key and its secret, encrypted together as JSON.
            table.text("keys");
            table.timestamp("tested_at").nullable();
            table.text("test_error").nullable();
            table.timestamps();

            table.index("team_id");
        })
        .await?;
    tx.query("ALTER TABLE storage_connections ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7()")
        .statement()
        .await?;
    tx.query("ALTER TABLE storage_connections ADD CONSTRAINT storage_connections_public_id_unique UNIQUE (public_id)")
        .statement()
        .await?;
    Ok(())
}
