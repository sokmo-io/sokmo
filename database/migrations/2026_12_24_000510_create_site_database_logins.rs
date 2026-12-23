use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    // There is no column for the password: only the person who made the login ever sees it.
    tx.schema()
        .create("site_database_logins", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.string("label");
            table.string("username");
            table.string("access");
            table.timestamp("ready_at").nullable();
            table.timestamps();

            table.unique(["site_id", "username"]);
        })
        .await?;
    tx.query("ALTER TABLE site_database_logins ADD COLUMN public_id uuid NOT NULL DEFAULT sokmo_uuidv7() UNIQUE")
        .statement()
        .await?;
    Ok(())
}
