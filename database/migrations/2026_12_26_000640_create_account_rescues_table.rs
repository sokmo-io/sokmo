use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("account_rescues", |table| {
            table.id();
            table.foreign_id("user_id").unique().constrained().cascade_on_delete();
            table.string("token_hash").unique();
            table.boolean("second_factor");
            table.string("credentials_hash");
            table.timestamp("expires_at");
            table.timestamps();
        })
        .await
}
