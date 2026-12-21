use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("users", |table| {
            table.uuid("passkey_handle").nullable();
            table.unique("passkey_handle");
        })
        .await?;

    tx.schema()
        .create("passkeys", |table| {
            table.id();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.index("user_id");
            table.string("name").length(80);
            table.text("credential_id");
            table.unique("credential_id");
            table.jsonb("credential");
            table.timestamp("last_used_at").nullable();
            table.timestamps();
        })
        .await
}
