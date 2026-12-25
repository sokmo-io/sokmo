use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("SET LOCAL lock_timeout = '5s'").statement().await?;
    tx.schema()
        .alter("server_composers", |table| {
            // A person chose the version, so builds do not replace it with a newer one.
            table.boolean("chosen").default(false);
            // The version of a change that waits, as the person confirmed it.
            table.string("wanted").length(16).nullable();
        })
        .await
}
