use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("remembered_devices", |table| {
            table.id();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.string("name").length(80);
            table.string("ip_address").length(45).nullable();
            table.char("token_hash").length(64);
            table.char("previous_token_hash").length(64).nullable();
            table.boolean("token_confirmed").default(true);
            table.integer("generation").default(0);
            table.char("credentials_hash").length(64);
            table.timestamp("rotated_at");
            table.timestamp("last_used_at");
            table.timestamp("expires_at");
            table.timestamps();

            table.index("user_id");
            table.index("expires_at");
        })
        .await?;
    tx.query("ALTER TABLE remembered_devices ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7() UNIQUE")
        .statement()
        .await?;
    tx.schema()
        .alter("users", |table| {
            table.integer("session_version").default(0);
        })
        .await?;
    // The framework's own remember token is one plain value shared by every device. Sokmo never
    // offered it, so any that exists is not wanted.
    tx.query("UPDATE users SET remember_token = NULL WHERE remember_token IS NOT NULL")
        .statement()
        .await?;
    Ok(())
}
